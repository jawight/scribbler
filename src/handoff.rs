use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
};

use eframe::egui;
use scribbler::{
    handoff_reconciliation::{self as reconciliation, Ancestor, Resolutions, Version},
    project::{Item, Project, ProjectError},
    rich_text::{ImageSource, RichText},
};

use super::{Action, PROJECT_EXTENSION, Workspace, with_extension};

impl Workspace {
    pub(super) fn handoff_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Project Handoff", |ui| {
            if ui
                .button("Export Portable Copy…")
                .on_hover_text("Save the project to a new file for another device.")
                .clicked()
            {
                ui.close();
                self.export_handoff();
            }
            if ui.button("Check for Mobile Changes…").clicked() {
                ui.close();
                self.check_pending_mobile(ui.ctx());
            }
            if ui.button("Review Incoming Project…").clicked() {
                ui.close();
                self.review_handoff();
            }
            let selected = self.handoff_selections.get(&self.project.id);
            if ui
                .add_enabled(
                    selected.is_some(),
                    egui::Button::new("Check Selected Handoff"),
                )
                .on_hover_text("Check the selected offline file now. Scribbler also checks it when the window regains focus.")
                .clicked()
                && let Some(path) = selected.map(|selection| selection.path.clone())
            {
                ui.close();
                self.check_handoff(path, Check::Manual);
            }
        });
    }

    fn export_handoff(&mut self) {
        let mut portable = match portable_project(&self.project) {
            Ok(project) => project,
            Err(error) => {
                self.problem = Some(error.to_string());
                return;
            }
        };
        let Some(destination) = destination(&portable.title, "Handoff") else {
            return;
        };
        let ancestor = match Ancestor::for_export(&self.saved) {
            Ok(ancestor) => ancestor,
            Err(error) => {
                self.problem = Some(format!(
                    "Could not record the common project revision. {error}"
                ));
                return;
            }
        };
        let source = self.path.clone();
        if let Err(error) = verify_saved(source.as_deref(), &self.saved) {
            self.problem = Some(error.to_string());
            return;
        }
        portable.handoff_ancestor = Some(ancestor.clone());
        if let Err(error) = portable.write_new_verified_if(&destination, || {
            verify_saved(source.as_deref(), &self.saved)
        }) {
            self.problem = Some(format!("Could not save the portable copy. {error}"));
            return;
        }
        self.status = if self.saved.handoff_ancestor.as_ref() == Some(&ancestor) {
            "Portable copy saved.".into()
        } else {
            "Portable copy saved. Save the current project to retain its shared revision.".into()
        };
        self.project.handoff_ancestor = Some(ancestor);
    }

    fn review_handoff(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Scribbler project", &[PROJECT_EXTENSION])
            .pick_file()
        else {
            return;
        };
        self.check_handoff(path, Check::Explicit);
    }

    pub(super) fn check_handoff_on_refocus(&mut self, ctx: &egui::Context) {
        if self.incoming_handoff.is_some()
            || !ctx.input(|input| {
                input.focused
                    && input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::WindowFocused(true)))
            })
        {
            return;
        }
        if let Some(selection) = self.handoff_selections.get(&self.project.id) {
            self.check_handoff(selection.path.clone(), Check::Refocus);
        }
    }

    fn check_handoff(&mut self, path: PathBuf, check: Check) {
        self.incoming_handoff = None;
        let result = Review::read(
            &self.project,
            self.path.as_deref(),
            &self.saved,
            path.clone(),
        );
        let review = match result {
            Ok(review) => review,
            Err(error) => {
                let message = format!("Could not review the handoff. {error}");
                if check == Check::Refocus
                    && let Some(selection) = self.handoff_selections.get_mut(&self.project.id)
                    && selection
                        .last_passive_error
                        .replace(message.clone())
                        .as_ref()
                        == Some(&message)
                {
                    return;
                }
                self.problem = Some(message);
                return;
            }
        };
        let selection = self.handoff_selections.entry(self.project.id).or_default();
        selection.path = path;
        selection.last_passive_error = None;
        let quiet = check != Check::Explicit && selection.handled.contains(&review.revision);
        match (review.relation, quiet, check) {
            (Relation::Same, _, Check::Refocus) | (_, true, Check::Refocus) => {}
            (Relation::Same, _, _) => self.status = "No project content changes.".into(),
            (_, true, _) => self.status = "This incoming revision was already reviewed.".into(),
            _ => self.incoming_handoff = Some(review),
        }
    }

    pub(super) fn handoff_dialog(&mut self, ctx: &egui::Context) {
        if self.problem.is_some() || self.pending.is_some() {
            return;
        }
        let Some(mut review) = self.incoming_handoff.take() else {
            return;
        };
        let mut open = true;
        let mut keep_current = false;
        let mut receive = false;
        let mut apply = false;
        let mut choices_changed = false;
        egui::Window::new("Review Incoming Project")
            .open(&mut open)
            .collapsible(false)
            .default_width(700.0)
            .show(ctx, |ui| {
                ui.label(format!("Incoming project — {}", review.incoming.title));
                ui.label(match review.relation {
                    Relation::Same => "No project content changes.",
                    Relation::Diverged if review.plan.is_some() => {
                        "Both copies share a saved revision. Review the changes before saving."
                    }
                    Relation::Diverged => {
                        "No verified common revision. You can save and open the incoming copy separately."
                    }
                    Relation::DifferentProject => "The incoming file belongs to a different project.",
                });
                if self.dirty() {
                    ui.label("The current project has unsaved edits.");
                }
                if let Some(plan) = &review.plan {
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        if !plan.changes.is_empty() {
                            ui.collapsing(format!("Changes ({})", plan.changes.len()), |ui| {
                                for change in &plan.changes {
                                    ui.label(change);
                                }
                            });
                        }
                        for conflict in &plan.conflicts {
                            ui.group(|ui| {
                                ui.strong(&conflict.label);
                                ui.columns(2, |columns| {
                                    for (column, side, label, preview) in [
                                        (0, Version::Current, "Use Current", &conflict.current),
                                        (1, Version::Incoming, "Use Incoming", &conflict.incoming),
                                    ] {
                                        let selected = review.choices.get(&conflict.key) == Some(&side);
                                        let ui = &mut columns[column];
                                        if ui.radio(selected, label).clicked() {
                                            review.choices.insert(conflict.key.clone(), side);
                                            choices_changed = true;
                                        }
                                        ui.collapsing("View Version", |ui| {
                                            ui.add(egui::Label::new(preview).selectable(true));
                                        });
                                    }
                                });
                            });
                        }
                        if let Some(problem) = &plan.structural_problem {
                            ui.label(problem);
                        }
                    });
                }
                ui.checkbox(&mut review.backup, "Save a recovery copy of the current project");
                ui.horizontal_wrapped(|ui| {
                    if let Some(plan) = &review.plan {
                        apply = ui.add_enabled(
                            plan.result.is_some() && !choices_changed,
                            egui::Button::new("Save and Open Reconciled Copy…"),
                        ).clicked();
                    }
                    receive = ui.button("Save and Open Incoming Copy…").clicked();
                    keep_current = ui.button("Keep Current Project").clicked();
                });
            });
        if !open
            || keep_current
            || ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            if let Some(selection) = self.handoff_selections.get_mut(&self.project.id) {
                selection.handled.insert(review.revision);
            }
            return;
        }
        if choices_changed && let Err(error) = review.update_plan() {
            self.problem = Some(format!("Could not update the review. {error}"));
            return;
        }
        if apply || receive {
            match self.publish_review(&review, apply, ctx) {
                Ok(true) => return,
                Ok(false) => {}
                Err(error) => {
                    self.problem = Some(format!("Could not complete the handoff. {error}"));
                    if review
                        .verify(&self.project, self.path.as_deref(), &self.saved)
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
        self.incoming_handoff = Some(review);
    }

    fn publish_review(
        &mut self,
        review: &Review,
        apply: bool,
        ctx: &egui::Context,
    ) -> Result<bool, ProjectError> {
        let verify = || review.verify(&self.project, self.path.as_deref(), &self.saved);
        verify()?;
        let (candidate, suffix, success) = if apply {
            let result = review
                .plan
                .as_ref()
                .and_then(|plan| plan.result.as_ref())
                .ok_or_else(|| {
                    io::Error::other("Resolve all conflicts before saving the reconciled copy.")
                })?;
            (
                portable_project(result)?,
                "Reconciled",
                "Reconciled copy saved.",
            )
        } else {
            (
                portable_project(&review.incoming)?,
                "Received",
                "Incoming copy saved.",
            )
        };
        let Some(path) = destination(&candidate.title, suffix) else {
            return Ok(false);
        };
        let recovery = if review.backup {
            let Some(backup) = destination(&self.project.title, "Before Handoff") else {
                return Ok(false);
            };
            Some(backup)
        } else {
            None
        };
        write_reviewed_copy(
            &candidate,
            &path,
            recovery.as_deref().map(|path| (&self.project, path)),
            verify,
        )?;
        if let Some(selection) = self.handoff_selections.get_mut(&self.project.id) {
            selection.handled.insert(review.revision.clone());
        }
        self.request(Action::OpenRecent(path), ctx);
        self.status = success.to_owned();
        Ok(true)
    }
}

fn write_reviewed_copy(
    result: &Project,
    path: &Path,
    recovery: Option<(&Project, &Path)>,
    verify: impl Fn() -> Result<(), ProjectError>,
) -> Result<(), ProjectError> {
    if let Some((project, backup)) = recovery {
        if backup == path {
            return Err(io::Error::other(
                "Choose different paths for the result and the recovery copy.",
            )
            .into());
        }
        project
            .write_new_verified_if(backup, &verify)
            .map_err(|error| {
                io::Error::other(format!(
                    "Could not verify and save the recovery copy. {error}"
                ))
            })?;
    }
    if let Err(error) = result.write_new_verified_if(path, verify) {
        if let Some((_, backup)) = recovery {
            return Err(io::Error::other(format!(
                "The recovery copy was saved at {}. Could not save the result. {error}",
                backup.display(),
            ))
            .into());
        }
        return Err(error);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Selection {
    path: PathBuf,
    handled: BTreeSet<String>,
    last_passive_error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Explicit,
    Manual,
    Refocus,
}

pub(super) struct Review {
    incoming_path: PathBuf,
    incoming: Project,
    current_path: Option<PathBuf>,
    current: Project,
    saved_revision: Project,
    revision: String,
    relation: Relation,
    choices: Resolutions,
    plan: Option<reconciliation::Review>,
    backup: bool,
}

impl Review {
    fn read(
        current: &Project,
        current_path: Option<&Path>,
        saved: &Project,
        incoming_path: PathBuf,
    ) -> Result<Self, ProjectError> {
        verify_saved(current_path, saved)?;
        let incoming = read_incoming(&incoming_path)?;
        let mut review = Self {
            revision: reconciliation::revision(&incoming)?,
            relation: relation(current, &incoming)?,
            incoming,
            incoming_path,
            current: current.clone(),
            current_path: current_path.map(Path::to_owned),
            saved_revision: saved.clone(),
            choices: Resolutions::new(),
            plan: None,
            backup: false,
        };
        review.update_plan()?;
        Ok(review)
    }

    fn update_plan(&mut self) -> Result<(), ProjectError> {
        if self.relation == Relation::Diverged {
            self.plan = reconciliation::reconcile(&self.current, &self.incoming, &self.choices)?;
        }
        Ok(())
    }

    fn verify(
        &self,
        current: &Project,
        current_path: Option<&Path>,
        saved: &Project,
    ) -> Result<(), ProjectError> {
        if &self.current != current
            || self.current_path.as_deref() != current_path
            || &self.saved_revision != saved
        {
            return Err(
                io::Error::other("The current project changed. Review the handoff again.").into(),
            );
        }
        verify_saved(current_path, saved)?;
        if read_incoming(&self.incoming_path)? != self.incoming {
            return Err(io::Error::other(
                "The incoming project changed. Review the handoff again.",
            )
            .into());
        }
        Ok(())
    }
}

fn read_incoming(path: &Path) -> Result<Project, ProjectError> {
    Project::read(path).map_err(|error| io::Error::other(format!(
        "Could not read the incoming file at {}. Choose a complete, readable Scribbler project and review it again. {error}",
        path.display(),
    )).into())
}

fn verify_saved(path: Option<&Path>, saved: &Project) -> Result<(), ProjectError> {
    if let Some(path) = path {
        match Project::read(path) {
            Ok(project) if &project == saved => {}
            Ok(_) => {
                return Err(io::Error::other(
                    "The current project changed on disk. Reopen it before reviewing the handoff.",
                )
                .into());
            }
            Err(error) => {
                return Err(io::Error::other(format!(
                    "Could not verify the current project on disk. {error}"
                ))
                .into());
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Relation {
    Same,
    Diverged,
    DifferentProject,
}

fn relation(current: &Project, incoming: &Project) -> Result<Relation, ProjectError> {
    if current.id != incoming.id {
        Ok(Relation::DifferentProject)
    } else if reconciliation::same_content(current, incoming)? {
        Ok(Relation::Same)
    } else {
        Ok(Relation::Diverged)
    }
}

fn portable_project(project: &Project) -> io::Result<Project> {
    fn linked_images(rich: &RichText) -> bool {
        rich.images()
            .iter()
            .any(|image| matches!(image.source, ImageSource::Linked(_)))
    }

    let mut pending: Vec<&Item> = project.items.iter().collect();
    while let Some(item) = pending.pop() {
        if item.external_media.is_some()
            || item.rich_text.as_ref().is_some_and(linked_images)
            || item
                .text_snapshots
                .iter()
                .any(|snapshot| snapshot.rich_text.as_ref().is_some_and(linked_images))
        {
            return Err(io::Error::other(format!(
                "“{}” refers to external media. Embed that media in the project before creating a portable copy.",
                item.title
            )));
        }
        pending.extend(&item.children);
    }
    let mut portable = project.clone();
    portable.external_sync_config = None;
    Ok(portable)
}

fn destination(title: &str, suffix: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("Scribbler project", &[PROJECT_EXTENSION])
        .set_file_name(format!("{title} — {suffix}.{PROJECT_EXTENSION}"))
        .save_file()
        .map(|path| with_extension(path, PROJECT_EXTENSION))
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::project::Kind;

    #[test]
    fn mobile_sync_a01_closed_project_reopens_with_content_and_hierarchy() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-handoff-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let sent = directory.join("Sent.scbr");
        let received = directory.join("Received.scbr");
        let mut original = Project::new("Portable draft");
        let draft = original.items[0].id;
        let folder = original
            .add_relative(Item::new("Act I", Kind::Folder), Some(draft))
            .unwrap();
        let mut scene = Item::new("Opening", Kind::Text);
        scene.text = "A scene with 🌅.".into();
        scene.attachments.push(scribbler::project::Attachment {
            name: "Outline.txt".into(),
            data_base64: "T3BlbmluZw==".into(),
        });
        let project_id = original.id;
        let scene_id = scene.id;
        assert!(original.insert(scene, folder, None));
        portable_project(&original)
            .unwrap()
            .write_new(&sent)
            .unwrap();
        drop(original);

        std::fs::copy(&sent, &received).unwrap();
        let received_project = Project::read(&received).unwrap();
        let act = received_project.get(folder).unwrap();
        assert_eq!(received_project.id, project_id);
        assert_eq!(act.children[0].id, scene_id);
        assert_eq!(act.children[0].text, "A scene with 🌅.");
        assert_eq!(act.children[0].attachments[0].data_base64, "T3BlbmluZw==");
        assert_eq!(
            relation(&received_project, &received_project).unwrap(),
            Relation::Same
        );

        let mut edited = received_project.clone();
        edited.get_mut(scene_id).unwrap().text = "Updated elsewhere.".into();
        assert_eq!(
            relation(&received_project, &edited).unwrap(),
            Relation::Diverged
        );
        assert!(edited.write_new(&sent).is_err());
        assert_eq!(Project::read(sent).unwrap(), received_project);
        assert_eq!(
            relation(&Project::new("Unrelated"), &edited).unwrap(),
            Relation::DifferentProject
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn portable_copy_and_backup_preserve_maps_and_shared_places() {
        use scribbler::{
            backup::{self, BackupEntry, Compression},
            maps::{Map, MapPin, MapPosition, MapTarget},
            planning::{BibleRecord, RecordKind},
        };

        let directory = TestDirectory::new();
        let source = directory.0.join("Source.scbr");
        let portable = directory.0.join("Portable.scbr");
        let backup = directory.0.join("Backup.scbr");
        let recovered = directory.0.join("Recovered.scbr");
        let mut project = Project::new("Maps");
        let document = project.items[0].children[0].id;
        let mut place = BibleRecord::new(RecordKind::Place);
        place.name = "City".into();
        let mut map = Map::new("Region", uuid::Uuid::new_v4());
        map.needs_placement_review = true;
        for x in [1000, 2000] {
            let mut pin = MapPin::new("City", MapPosition { x, y: 3000 });
            pin.place = Some(place.id);
            pin.add_link(MapTarget::Document(document));
            map.pins.push(pin);
        }
        project.story_bible.records.push(place);
        project.maps.push(map);
        project.write_new(&source).unwrap();

        portable_project(&project)
            .unwrap()
            .write_new(&portable)
            .unwrap();
        let copied = Project::read(&portable).unwrap();
        assert_eq!(copied.id, project.id);
        assert_eq!(copied.maps, project.maps);
        assert_eq!(copied.story_bible, project.story_bible);
        assert!(copied.get(document).is_some());

        backup::backup_to_path(&source, &backup, Compression::None).unwrap();
        let entry = BackupEntry {
            path: backup,
            project_id: project.id,
            source_name: None,
            created_at: std::time::SystemTime::now(),
            compression: Compression::None,
        };
        backup::recover_project(&entry, &recovered).unwrap();
        let recovered = Project::read(&recovered).unwrap();
        assert_ne!(recovered.id, project.id);
        assert_eq!(recovered.maps, project.maps);
        assert_eq!(recovered.story_bible, project.story_bible);
        assert!(recovered.get(document).is_some());
    }

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("scribbler-handoff-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn handoff_review_detects_stale_versions_and_publishes_verified_copies() {
        let directory = TestDirectory::new();
        let current_path = directory.file("Current");
        let incoming_path = directory.file("Incoming");
        let backup_path = directory.file("Recovery");
        let destination_path = directory.file("Result");
        let mut current = Project::new("Shared");
        let first = current.items[0].children[0].id;
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        let mut incoming = current.clone();
        current.get_mut(first).unwrap().text = "Pre-apply local".into();
        incoming.get_mut(first).unwrap().notes = Some("Incoming notes".into());
        current.write_new(&current_path).unwrap();
        incoming.write_new(&incoming_path).unwrap();
        let review = Review::read(
            &current,
            Some(&current_path),
            &current,
            incoming_path.clone(),
        )
        .unwrap();
        let result = review.plan.as_ref().unwrap().result.as_ref().unwrap();
        let verify = || review.verify(&current, Some(&current_path), &current);
        let original_current = std::fs::read(&current_path).unwrap();
        let original_incoming = std::fs::read(&incoming_path).unwrap();

        let mut modified = current.clone();
        modified.title = "Changed in the editor".into();
        assert!(
            review
                .verify(&modified, Some(&current_path), &current)
                .is_err()
        );
        modified.write(&current_path).unwrap();
        assert!(verify().is_err());
        std::fs::write(&current_path, &original_current).unwrap();
        let mut changed = incoming.clone();
        changed.title = "Changed on disk".into();
        changed.write(&incoming_path).unwrap();
        assert!(verify().is_err());
        std::fs::write(&incoming_path, b"{").unwrap();
        assert!(
            Review::read(
                &current,
                Some(&current_path),
                &current,
                incoming_path.clone()
            )
            .is_err()
        );
        std::fs::write(&incoming_path, &original_incoming).unwrap();

        assert!(
            write_reviewed_copy(
                result,
                &destination_path,
                Some((&current, &incoming_path)),
                verify
            )
            .is_err()
        );
        assert!(!destination_path.exists());
        let fail_before_publish = || Err(io::Error::other("Interrupted before publication").into());
        assert!(write_reviewed_copy(result, &destination_path, None, fail_before_publish).is_err());
        assert!(!destination_path.exists());

        write_reviewed_copy(
            result,
            &destination_path,
            Some((&current, &backup_path)),
            verify,
        )
        .unwrap();
        assert_eq!(Project::read(&destination_path).unwrap(), *result);
        assert_eq!(Project::read(&backup_path).unwrap(), current);
        assert_eq!(std::fs::read(&current_path).unwrap(), original_current);
        assert_eq!(std::fs::read(&incoming_path).unwrap(), original_incoming);
        assert!(write_reviewed_copy(&current, &destination_path, None, verify).is_err());
        assert_eq!(Project::read(&destination_path).unwrap(), *result);
    }

    #[test]
    fn applied_decision_reconciles_only_the_same_field_comparison_after_reopen() {
        let directory = TestDirectory::new();
        let current_path = directory.file("Current");
        let incoming_path = directory.file("Incoming");
        let first_result_path = directory.file("First result");
        let repeated_result_path = directory.file("Repeated result");
        let mut current = Project::new("Shared");
        let draft = current.items[0].id;
        let first = current.items[0].children[0].id;
        let second = Item::new("Second", Kind::Text);
        let second_id = second.id;
        assert!(current.insert(second, draft, None));
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        let mut incoming = current.clone();
        current.get_mut(first).unwrap().text = "Left".into();
        incoming.get_mut(first).unwrap().text = "Right".into();
        current.write_new(&current_path).unwrap();
        incoming.write_new(&incoming_path).unwrap();

        let mut review = Review::read(
            &current,
            Some(&current_path),
            &current,
            incoming_path.clone(),
        )
        .unwrap();
        let [conflict] = review.plan.as_ref().unwrap().conflicts.as_slice() else {
            panic!("expected the competing body edits to conflict");
        };
        review
            .choices
            .insert(conflict.key.clone(), Version::Current);
        review.update_plan().unwrap();
        let first_result = review.plan.as_ref().unwrap().result.as_ref().unwrap();
        let proof =
            serde_json::to_string(first_result.handoff_decisions.as_ref().unwrap()).unwrap();
        assert!(!proof.contains("Left"));
        assert!(!proof.contains("Right"));
        write_reviewed_copy(first_result, &first_result_path, None, || {
            review.verify(&current, Some(&current_path), &current)
        })
        .unwrap();

        let resolved = Project::read(&first_result_path).unwrap();
        assert_eq!(resolved.get(first).unwrap().text, "Left");
        assert_eq!(
            Project::read(&incoming_path)
                .unwrap()
                .get(first)
                .unwrap()
                .text,
            "Right"
        );
        incoming.get_mut(second_id).unwrap().text = "Peer edit".into();
        incoming.write(&incoming_path).unwrap();
        let mut working = resolved.clone();
        working.get_mut(first).unwrap().notes = Some("Independent current notes".into());
        let review = Review::read(
            &working,
            Some(&first_result_path),
            &resolved,
            incoming_path.clone(),
        )
        .unwrap();
        let plan = review.plan.as_ref().unwrap();
        assert!(plan.conflicts.is_empty());
        assert!(
            plan.changes
                .iter()
                .any(|change| change.starts_with("Previously resolved"))
        );
        write_reviewed_copy(
            plan.result.as_ref().unwrap(),
            &repeated_result_path,
            None,
            || review.verify(&working, Some(&first_result_path), &resolved),
        )
        .unwrap();
        let repeated = Project::read(&repeated_result_path).unwrap();
        assert_eq!(repeated.get(first).unwrap().text, "Left");
        assert_eq!(
            repeated.get(first).unwrap().notes.as_deref(),
            Some("Independent current notes")
        );
        assert_eq!(repeated.get(second_id).unwrap().text, "Peer edit");

        for (local_change, peer_change) in [(true, false), (false, true), (true, true)] {
            let mut local = repeated.clone();
            let mut peer = incoming.clone();
            if local_change {
                local.get_mut(first).unwrap().text = "Left again".into();
            }
            if peer_change {
                peer.get_mut(first).unwrap().text = "Right again".into();
            }
            let plan = reconciliation::reconcile(&local, &peer, &Resolutions::new())
                .unwrap()
                .unwrap();
            assert_eq!(plan.conflicts.len(), 1);
            assert!(plan.result.is_none());
        }

        let mut unverified = repeated.clone();
        unverified.handoff_decisions = None;
        let plan = reconciliation::reconcile(&unverified, &incoming, &Resolutions::new())
            .unwrap()
            .unwrap();
        assert_eq!(plan.conflicts.len(), 1);
        assert!(plan.result.is_none());

        let mut serialized = serde_json::to_value(&repeated).unwrap();
        serialized["handoff_decisions"] = serde_json::Value::String("Unreadable decisions".into());
        let unverified: Project = serde_json::from_value(serialized).unwrap();
        let plan = reconciliation::reconcile(&unverified, &incoming, &Resolutions::new())
            .unwrap()
            .unwrap();
        assert_eq!(plan.conflicts.len(), 1);
        assert!(plan.result.is_none());

        let mut serialized = serde_json::to_value(&repeated).unwrap();
        serialized["handoff_decisions"]["lineage"] =
            serde_json::Value::String("Different lineage".into());
        let unverified: Project = serde_json::from_value(serialized).unwrap();
        let plan = reconciliation::reconcile(&unverified, &incoming, &Resolutions::new())
            .unwrap()
            .unwrap();
        assert_eq!(plan.conflicts.len(), 1);
        assert!(plan.result.is_none());
    }

    #[test]
    fn leaf_trash_decisions_survive_reopen_without_hiding_fresh_conflicts() {
        let directory = TestDirectory::new();
        let current_path = directory.file("Original current");
        let incoming_path = directory.file("Original peer");
        let mut current = Project::new("Shared");
        let draft = current.items[0].id;
        let research = current.items[1].id;
        let trash = current.items[2].id;
        let leaf = current.items[0].children[0].id;
        let sibling = Item::new("Sibling", Kind::Text);
        let alternate = Item::new("Alternate parent", Kind::Folder);
        let other = Item::new("Independent", Kind::Text);
        let [sibling_id, alternate_id, other_id] = [sibling.id, alternate.id, other.id];
        assert!(current.insert(sibling, draft, None));
        assert!(current.insert(alternate, draft, None));
        assert!(current.insert(other, research, None));
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        let mut peer = current.clone();
        assert!(current.trash(&[leaf]));
        peer.get_mut(leaf).unwrap().text = "Peer edit to leaf".into();
        current.write_new(&current_path).unwrap();
        peer.write_new(&incoming_path).unwrap();
        let current_file = std::fs::read(&current_path).unwrap();
        let peer_file = std::fs::read(&incoming_path).unwrap();

        for choice in [Version::Current, Version::Incoming] {
            let mut review = Review::read(
                &current,
                Some(&current_path),
                &current,
                incoming_path.clone(),
            )
            .unwrap();
            let [conflict] = review.plan.as_ref().unwrap().conflicts.as_slice() else {
                panic!("expected one conflict between Trash and a leaf edit");
            };
            review.choices.insert(conflict.key.clone(), choice);
            review.update_plan().unwrap();
            let accepted = review.plan.as_ref().unwrap().result.as_ref().unwrap();
            let accepted_path = directory.file(&format!("Accepted {choice:?}"));
            write_reviewed_copy(accepted, &accepted_path, None, || {
                review.verify(&current, Some(&current_path), &current)
            })
            .unwrap();
            let accepted = Project::read(&accepted_path).unwrap();
            assert!(accepted.handoff_decisions.is_some());

            let mut later_peer = peer.clone();
            later_peer.get_mut(other_id).unwrap().text = "Independent peer edit".into();
            let later_peer_path = directory.file(&format!("Later peer {choice:?}"));
            later_peer.write_new(&later_peer_path).unwrap();
            let review =
                Review::read(&accepted, Some(&accepted_path), &accepted, later_peer_path).unwrap();
            let plan = review.plan.as_ref().unwrap();
            assert!(plan.conflicts.is_empty());
            let result_path = directory.file(&format!("Repeated result {choice:?}"));
            write_reviewed_copy(plan.result.as_ref().unwrap(), &result_path, None, || {
                review.verify(&accepted, Some(&accepted_path), &accepted)
            })
            .unwrap();
            let result = Project::read(&result_path).unwrap();
            let expected_parent = if choice == Version::Current {
                trash
            } else {
                draft
            };
            assert!(
                result
                    .get(expected_parent)
                    .unwrap()
                    .children
                    .iter()
                    .any(|item| item.id == leaf)
            );
            assert_eq!(
                result.get(leaf).unwrap().text,
                if choice == Version::Current {
                    ""
                } else {
                    "Peer edit to leaf"
                }
            );
            assert_eq!(result.get(other_id).unwrap().text, "Independent peer edit");
            assert!(result.handoff_decisions.is_some());

            let mut altered = later_peer.clone();
            altered.get_mut(leaf).unwrap().text = "Fresh peer body".into();
            let fresh = reconciliation::reconcile(&result, &altered, &Resolutions::new())
                .unwrap()
                .unwrap();
            assert_eq!(fresh.conflicts.len(), 1);
            assert!(fresh.result.is_none());
            if choice == Version::Incoming {
                continue;
            }

            let mut altered_states = Vec::new();
            let mut altered = later_peer.clone();
            altered.get_mut(leaf).unwrap().notes = Some("Fresh peer notes".into());
            altered_states.push(altered);
            let mut altered = later_peer.clone();
            assert!(altered.move_into(&[leaf], alternate_id, None));
            altered_states.push(altered);
            let mut altered = later_peer.clone();
            assert!(altered.file_items_beside(&[leaf], sibling_id, true));
            altered_states.push(altered);
            let mut altered = later_peer.clone();
            assert!(altered.insert(Item::new("Fresh child", Kind::Text), leaf, None));
            altered_states.push(altered);
            for (index, altered) in altered_states.into_iter().enumerate() {
                let altered_path = directory.file(&format!("Fresh peer {index}"));
                altered.write_new(&altered_path).unwrap();
                let fresh =
                    Review::read(&result, Some(&result_path), &result, altered_path.clone())
                        .unwrap();
                let plan = fresh.plan.unwrap();
                assert!(!plan.conflicts.is_empty() || plan.structural_problem.is_some());
                assert!(plan.result.is_none());
                assert_eq!(Project::read(altered_path).unwrap(), altered);
            }

            let mut local_fresh = result.clone();
            local_fresh.get_mut(leaf).unwrap().notes = Some("Fresh local notes".into());
            let plan = reconciliation::reconcile(&local_fresh, &later_peer, &Resolutions::new())
                .unwrap()
                .unwrap();
            assert_eq!(plan.conflicts.len(), 1);
            assert!(plan.result.is_none());

            let mut unverified = result.clone();
            unverified.handoff_decisions = None;
            let plan = reconciliation::reconcile(&unverified, &later_peer, &Resolutions::new())
                .unwrap()
                .unwrap();
            assert_eq!(plan.conflicts.len(), 1);
            assert!(plan.result.is_none());
        }
        assert_eq!(std::fs::read(current_path).unwrap(), current_file);
        assert_eq!(std::fs::read(incoming_path).unwrap(), peer_file);
    }

    #[test]
    fn permanent_leaf_decisions_allow_independent_edits_in_both_directions() {
        let directory = TestDirectory::new();
        let mut shared = Project::new("Shared");
        let draft = shared.items[0].id;
        let research = shared.items[1].id;
        let leaf = shared.items[0].children[0].id;
        let sibling = Item::new("Sibling", Kind::Text);
        let alternate = Item::new("Alternate", Kind::Folder);
        let unrelated = Item::new("Unrelated", Kind::Text);
        let [sibling_id, alternate_id, unrelated_id] = [sibling.id, alternate.id, unrelated.id];
        assert!(shared.insert(sibling, draft, None));
        assert!(shared.insert(alternate, draft, None));
        assert!(shared.insert(unrelated, research, None));
        shared.handoff_ancestor = Some(Ancestor::capture(&shared).unwrap());
        let mut deleted = shared.clone();
        assert!(deleted.trash(&[leaf]));
        assert!(deleted.purge_trash_items(&[leaf]));
        let mut edited = shared;
        edited.get_mut(leaf).unwrap().text = "Reviewed body".into();

        for incoming_deleted in [false, true] {
            let (current, incoming) = if incoming_deleted {
                (&edited, &deleted)
            } else {
                (&deleted, &edited)
            };
            let current_path = directory.file(&format!("Current {incoming_deleted}"));
            let incoming_path = directory.file(&format!("Incoming {incoming_deleted}"));
            current.write_new(&current_path).unwrap();
            incoming.write_new(&incoming_path).unwrap();
            let current_file = std::fs::read(&current_path).unwrap();
            let incoming_file = std::fs::read(&incoming_path).unwrap();
            for keep_deleted in [false, true] {
                let trial = format!("{incoming_deleted}-{keep_deleted}");
                let mut first =
                    Review::read(current, Some(&current_path), current, incoming_path.clone())
                        .unwrap();
                let [conflict] = first.plan.as_ref().unwrap().conflicts.as_slice() else {
                    panic!("expected an item presence conflict");
                };
                assert!(conflict.key.ends_with("/presence"));
                let choice = if keep_deleted == incoming_deleted {
                    Version::Incoming
                } else {
                    Version::Current
                };
                first.choices.insert(conflict.key.clone(), choice);
                first.update_plan().unwrap();
                let accepted_path = directory.file(&format!("Accepted {trial}"));
                write_reviewed_copy(
                    first.plan.as_ref().unwrap().result.as_ref().unwrap(),
                    &accepted_path,
                    None,
                    || first.verify(current, Some(&current_path), current),
                )
                .unwrap();
                let accepted = Project::read(&accepted_path).unwrap();
                assert!(accepted.handoff_decisions.is_some());

                let mut peer = incoming.clone();
                peer.get_mut(unrelated_id).unwrap().text = "Independent incoming change".into();
                let peer_path = directory.file(&format!("Next incoming {trial}"));
                peer.write_new(&peer_path).unwrap();
                let next =
                    Review::read(&accepted, Some(&accepted_path), &accepted, peer_path).unwrap();
                let result_path = directory.file(&format!("Result {trial}"));
                let plan = next.plan.as_ref().unwrap();
                assert!(plan.conflicts.is_empty());
                write_reviewed_copy(plan.result.as_ref().unwrap(), &result_path, None, || {
                    next.verify(&accepted, Some(&accepted_path), &accepted)
                })
                .unwrap();
                let result = Project::read(&result_path).unwrap();
                assert_eq!(
                    result.get(unrelated_id).unwrap().text,
                    "Independent incoming change"
                );
                if keep_deleted {
                    assert!(result.get(leaf).is_none());
                } else {
                    assert_eq!(result.get(leaf).unwrap().text, "Reviewed body");
                    assert_eq!(result.get(draft).unwrap().children[0].id, leaf);
                }

                if !incoming_deleted && keep_deleted {
                    let mut changed_field = peer.clone();
                    changed_field.get_mut(leaf).unwrap().text = "Fresh peer body".into();
                    let mut changed_parent = peer.clone();
                    assert!(changed_parent.move_into(&[leaf], alternate_id, None));
                    let mut changed_order = peer.clone();
                    assert!(changed_order.file_items_beside(&[leaf], sibling_id, true));
                    let mut has_descendant = peer.clone();
                    assert!(has_descendant.insert(
                        Item::new("Fresh child", Kind::Text),
                        leaf,
                        None
                    ));
                    for modified in [changed_field, changed_parent, changed_order, has_descendant] {
                        let fresh =
                            reconciliation::reconcile(&result, &modified, &Resolutions::new())
                                .unwrap()
                                .unwrap();
                        assert_eq!(fresh.conflicts.len(), 1);
                        assert!(fresh.result.is_none());
                    }

                    let mut revived = result.clone();
                    let mut leaf = edited.get(leaf).unwrap().clone();
                    leaf.text = "Locally revived with a different edit".into();
                    assert!(revived.insert(leaf, draft, Some(0)));
                    let fresh = reconciliation::reconcile(&revived, &peer, &Resolutions::new())
                        .unwrap()
                        .unwrap();
                    assert_eq!(fresh.conflicts.len(), 1);
                    assert!(fresh.result.is_none());

                    let mut without_proof = result.clone();
                    without_proof.handoff_decisions = None;
                    let fresh =
                        reconciliation::reconcile(&without_proof, &peer, &Resolutions::new())
                            .unwrap()
                            .unwrap();
                    assert_eq!(fresh.conflicts.len(), 1);
                    assert!(fresh.result.is_none());
                }
                if incoming_deleted && !keep_deleted {
                    let mut fresh_peer = peer.clone();
                    let mut revived = edited.get(leaf).unwrap().clone();
                    revived.text = "Peer revived it with a different edit".into();
                    assert!(fresh_peer.insert(revived, draft, Some(0)));
                    let fresh =
                        reconciliation::reconcile(&result, &fresh_peer, &Resolutions::new())
                            .unwrap()
                            .unwrap();
                    assert_eq!(fresh.conflicts.len(), 1);
                    assert!(fresh.result.is_none());

                    let mut fresh_current = result.clone();
                    fresh_current.get_mut(leaf).unwrap().notes = Some("Fresh current notes".into());
                    let fresh =
                        reconciliation::reconcile(&fresh_current, &peer, &Resolutions::new())
                            .unwrap()
                            .unwrap();
                    assert_eq!(fresh.conflicts.len(), 1);
                    assert!(fresh.result.is_none());
                }
            }
            assert_eq!(std::fs::read(current_path).unwrap(), current_file);
            assert_eq!(std::fs::read(incoming_path).unwrap(), incoming_file);
        }
    }

    #[test]
    fn pure_sibling_order_decisions_reopen_with_independent_body_edits() {
        let directory = TestDirectory::new();
        let current_path = directory.file("Current siblings");
        let incoming_path = directory.file("Incoming siblings");
        let mut current = Project::new("Shared");
        let parent = current.items[0].id;
        let other_parent = current.items[1].id;
        let a = current.items[0].children[0].id;
        let second = Item::new("B", Kind::Text);
        let third = Item::new("C", Kind::Text);
        let [b, c] = [second.id, third.id];
        assert!(current.insert(second, parent, None));
        assert!(current.insert(third, parent, None));
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        let mut incoming = current.clone();
        let reorder = |project: &mut Project, order: [_; 3]| {
            project
                .get_mut(parent)
                .unwrap()
                .children
                .sort_by_key(|child| order.iter().position(|id| *id == child.id).unwrap());
        };
        let order = |project: &Project| {
            project
                .get(parent)
                .unwrap()
                .children
                .iter()
                .map(|child| child.id)
                .collect::<Vec<_>>()
        };
        reorder(&mut current, [b, a, c]);
        reorder(&mut incoming, [a, c, b]);
        current.write_new(&current_path).unwrap();
        incoming.write_new(&incoming_path).unwrap();

        for choice in [Version::Current, Version::Incoming] {
            let mut initial = Review::read(
                &current,
                Some(&current_path),
                &current,
                incoming_path.clone(),
            )
            .unwrap();
            let [conflict] = initial.plan.as_ref().unwrap().conflicts.as_slice() else {
                panic!("expected one pure order conflict");
            };
            assert!(conflict.key.starts_with("order/"));
            initial.choices.insert(conflict.key.clone(), choice);
            initial.update_plan().unwrap();
            let accepted_path = directory.file(&format!("Accepted order {choice:?}"));
            write_reviewed_copy(
                initial.plan.as_ref().unwrap().result.as_ref().unwrap(),
                &accepted_path,
                None,
                || initial.verify(&current, Some(&current_path), &current),
            )
            .unwrap();
            let accepted = Project::read(&accepted_path).unwrap();
            assert!(accepted.handoff_decisions.is_some());
            let expected = if choice == Version::Current {
                [b, a, c]
            } else {
                [a, c, b]
            };

            let mut peer = incoming.clone();
            peer.get_mut(b).unwrap().text = "Independent sibling body edit".into();
            let peer_path = directory.file(&format!("Peer body edit {choice:?}"));
            peer.write_new(&peer_path).unwrap();
            let repeat =
                Review::read(&accepted, Some(&accepted_path), &accepted, peer_path).unwrap();
            let plan = repeat.plan.as_ref().unwrap();
            assert!(plan.conflicts.is_empty());
            let result_path = directory.file(&format!("Reordered result {choice:?}"));
            write_reviewed_copy(plan.result.as_ref().unwrap(), &result_path, None, || {
                repeat.verify(&accepted, Some(&accepted_path), &accepted)
            })
            .unwrap();
            let result = Project::read(&result_path).unwrap();
            assert_eq!(order(&result), expected);
            assert_eq!(result.get(b).unwrap().text, "Independent sibling body edit");
            assert!(result.handoff_decisions.is_some());

            let mut new_local_order = result.clone();
            reorder(&mut new_local_order, [c, b, a]);
            let mut new_peer_order = peer.clone();
            reorder(&mut new_peer_order, [c, b, a]);
            let mut added_to_peer = peer.clone();
            assert!(added_to_peer.insert(Item::new("D", Kind::Text), parent, None));
            let mut removed_from_peer = peer.clone();
            assert!(removed_from_peer.trash(&[c]));
            assert!(removed_from_peer.purge_trash_items(&[c]));
            let mut moved_in_peer = peer.clone();
            assert!(moved_in_peer.move_into(&[c], other_parent, None));
            for (local, peer) in [
                (&new_local_order, &peer),
                (&result, &new_peer_order),
                (&result, &added_to_peer),
                (&result, &removed_from_peer),
                (&result, &moved_in_peer),
            ] {
                let plan = reconciliation::reconcile(local, peer, &Resolutions::new())
                    .unwrap()
                    .unwrap();
                assert!(
                    !plan
                        .changes
                        .iter()
                        .any(|change| change.starts_with("Previously resolved"))
                );
                if let Some(result) = plan.result {
                    assert!(result.handoff_decisions.is_none());
                }
            }

            let mut fresh_local = result.clone();
            let mut fresh_peer = peer.clone();
            reorder(&mut fresh_local, [a, c, b]);
            reorder(&mut fresh_peer, [b, a, c]);
            let fresh = reconciliation::reconcile(&fresh_local, &fresh_peer, &Resolutions::new())
                .unwrap()
                .unwrap();
            assert_eq!(fresh.conflicts.len(), 1);
            assert!(fresh.result.is_none());

            let mut no_proof = result.clone();
            no_proof.handoff_decisions = None;
            let ordinary = reconciliation::reconcile(&no_proof, &peer, &Resolutions::new())
                .unwrap()
                .unwrap();
            if choice == Version::Current {
                assert_eq!(ordinary.conflicts.len(), 1);
                assert!(ordinary.result.is_none());
            } else {
                assert!(ordinary.conflicts.is_empty());
                assert!(ordinary.result.unwrap().handoff_decisions.is_none());
            }
        }
    }

    #[test]
    fn subtree_deletion_restores_or_removes_every_descendant_as_one_choice() {
        let directory = TestDirectory::new();
        let current_path = directory.file("Current subtree");
        let incoming_path = directory.file("Incoming subtree");
        let mut current = Project::new("Shared");
        let draft = current.items[0].id;
        let research = current.items[1].id;
        let local_document = current.items[0].children[0].id;
        let folder = Item::new("Folder", Kind::Folder);
        let first = Item::new("Edited", Kind::Text);
        let mut second = Item::new("Unchanged", Kind::Text);
        second.text = "Original body".into();
        let mut grandchild = Item::new("Unchanged nested document", Kind::Text);
        grandchild.text = "Nested body".into();
        let grandchild_id = grandchild.id;
        let peer_document = Item::new("Unrelated peer document", Kind::Text);
        let [folder_id, first_id, second_id, peer_id] =
            [folder.id, first.id, second.id, peer_document.id];
        assert!(current.insert(folder, draft, None));
        assert!(current.insert(first, folder_id, None));
        assert!(current.insert(second, folder_id, None));
        assert!(current.insert(grandchild, second_id, None));
        assert!(current.insert(peer_document, research, None));
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        let mut incoming = current.clone();
        assert!(current.trash(&[folder_id]));
        assert!(current.purge_trash_items(&[folder_id]));
        current.get_mut(local_document).unwrap().text = "Independent local edit".into();
        incoming.get_mut(first_id).unwrap().text = "Changed body".into();
        incoming.get_mut(peer_id).unwrap().text = "Independent peer edit".into();
        current.write_new(&current_path).unwrap();
        incoming.write_new(&incoming_path).unwrap();
        let current_file = std::fs::read(&current_path).unwrap();
        let incoming_file = std::fs::read(&incoming_path).unwrap();

        for choice in [Version::Current, Version::Incoming] {
            let mut review = Review::read(
                &current,
                Some(&current_path),
                &current,
                incoming_path.clone(),
            )
            .unwrap();
            let plan = review.plan.as_ref().unwrap();
            assert!(plan.result.is_none());
            let [conflict] = plan.conflicts.as_slice() else {
                panic!("expected exactly one subtree conflict");
            };
            assert!(conflict.key.ends_with("/subtree-presence"));
            assert!(conflict.current.contains("Permanently deleted"));
            assert!(conflict.incoming.contains("Changed body"));
            assert!(conflict.incoming.contains("Unchanged"));
            review.choices.insert(conflict.key.clone(), choice);
            review.update_plan().unwrap();
            let output = directory.file(&format!("Subtree result {choice:?}"));
            write_reviewed_copy(
                review.plan.as_ref().unwrap().result.as_ref().unwrap(),
                &output,
                None,
                || review.verify(&current, Some(&current_path), &current),
            )
            .unwrap();

            let result = Project::read(&output).unwrap();
            assert_eq!(
                result.get(local_document).unwrap().text,
                "Independent local edit"
            );
            assert_eq!(result.get(peer_id).unwrap().text, "Independent peer edit");
            if choice == Version::Current {
                assert!(
                    [folder_id, first_id, second_id, grandchild_id]
                        .iter()
                        .all(|id| result.get(*id).is_none())
                );
            } else {
                let restored_folder = result.get(folder_id).unwrap();
                assert!(
                    result
                        .get(draft)
                        .unwrap()
                        .children
                        .iter()
                        .any(|item| item.id == folder_id)
                );
                assert_eq!(
                    restored_folder
                        .children
                        .iter()
                        .map(|item| item.id)
                        .collect::<Vec<_>>(),
                    [first_id, second_id]
                );
                assert_eq!(restored_folder.children[0].text, "Changed body");
                assert_eq!(restored_folder.children[1].text, "Original body");
                assert_eq!(restored_folder.children[1].children[0].id, grandchild_id);
                assert_eq!(restored_folder.children[1].children[0].text, "Nested body");
            }
        }
        assert_eq!(std::fs::read(current_path).unwrap(), current_file);
        assert_eq!(std::fs::read(incoming_path).unwrap(), incoming_file);
    }

    #[test]
    fn crossing_or_overlapping_subtrees_keep_whole_copy_review_available() {
        let directory = TestDirectory::new();
        let mut base = Project::new("Shared");
        let draft = base.items[0].id;
        let research = base.items[1].id;
        let folder = Item::new("Affected folder", Kind::Folder);
        let nested = Item::new("Nested folder", Kind::Folder);
        let edited = Item::new("Edited descendant", Kind::Text);
        let moved = Item::new("Movable descendant", Kind::Text);
        let external = Item::new("Outside document", Kind::Text);
        let [folder_id, nested_id, edited_id, moved_id, external_id] =
            [folder.id, nested.id, edited.id, moved.id, external.id];
        assert!(base.insert(folder, draft, None));
        assert!(base.insert(nested, folder_id, None));
        assert!(base.insert(edited, folder_id, None));
        assert!(base.insert(moved, nested_id, None));
        assert!(base.insert(external, research, None));
        base.handoff_ancestor = Some(Ancestor::capture(&base).unwrap());
        let purge = |project: &mut Project, id| {
            assert!(project.trash(&[id]));
            assert!(project.purge_trash_items(&[id]));
        };

        for variation in [
            "move out",
            "move in",
            "overlap",
            "both delete the containing folder",
        ] {
            let mut current = base.clone();
            let mut incoming = base.clone();
            incoming.get_mut(edited_id).unwrap().text = "Peer edit".into();
            match variation {
                "move out" => assert!(incoming.move_into(&[moved_id], research, None)),
                "move in" => assert!(incoming.move_into(&[external_id], folder_id, None)),
                "overlap" => {
                    assert!(current.move_into(&[nested_id], research, None));
                    current.get_mut(moved_id).unwrap().text = "Current nested edit".into();
                    purge(&mut incoming, nested_id);
                }
                "both delete the containing folder" => {
                    assert!(incoming.move_into(&[nested_id], research, None));
                    incoming.get_mut(moved_id).unwrap().text = "Edited after moving out".into();
                    purge(&mut incoming, folder_id);
                }
                _ => unreachable!(),
            }
            purge(&mut current, folder_id);
            let current_path = directory.file(&format!("Current {variation}"));
            let incoming_path = directory.file(&format!("Incoming {variation}"));
            current.write_new(&current_path).unwrap();
            incoming.write_new(&incoming_path).unwrap();
            let review = Review::read(
                &current,
                Some(&current_path),
                &current,
                incoming_path.clone(),
            )
            .unwrap();
            let plan = review.plan.as_ref().unwrap();
            assert!(plan.result.is_none());
            let problem = plan.structural_problem.as_deref().unwrap();
            assert!(problem.contains(if variation == "overlap" {
                "overlap"
            } else {
                "boundary"
            }));
            assert!(problem.contains("separate copies"));

            let whole = portable_project(&review.incoming).unwrap();
            let received = directory.file(&format!("Whole copy {variation}"));
            write_reviewed_copy(&whole, &received, None, || {
                review.verify(&current, Some(&current_path), &current)
            })
            .unwrap();
            assert_eq!(Project::read(received).unwrap(), incoming);
            assert_eq!(Project::read(current_path).unwrap(), current);
            assert_eq!(Project::read(incoming_path).unwrap(), incoming);
        }
    }

    #[test]
    fn folder_trash_resolves_atomically_and_unsafe_scopes_use_whole_copies() {
        let directory = TestDirectory::new();
        let mut base = Project::new("Shared");
        let [draft, research, trash] = [base.items[0].id, base.items[1].id, base.items[2].id];
        let before_id = base.items[0].children[0].id;
        let folder = Item::new("Folder", Kind::Folder);
        let after = Item::new("After", Kind::Text);
        let nested = Item::new("Nested", Kind::Folder);
        let mut editable = Item::new("Editable", Kind::Text);
        editable.text = "Original editable body".into();
        let mut unchanged = Item::new("Unchanged", Kind::Text);
        unchanged.text = "Unchanged body".into();
        let separate = Item::new("Separate peer document", Kind::Text);
        let [
            folder_id,
            after_id,
            nested_id,
            editable_id,
            unchanged_id,
            separate_id,
        ] = [
            folder.id,
            after.id,
            nested.id,
            editable.id,
            unchanged.id,
            separate.id,
        ];
        assert!(base.insert(folder, draft, None));
        assert!(base.insert(after, draft, None));
        assert!(base.insert(nested, folder_id, None));
        assert!(base.insert(editable, nested_id, None));
        assert!(base.insert(unchanged, nested_id, None));
        assert!(base.insert(separate, research, None));
        base.handoff_ancestor = Some(Ancestor::capture(&base).unwrap());
        let mut current = base.clone();
        let mut incoming = base.clone();
        assert!(current.trash(&[folder_id]));
        current.get_mut(before_id).unwrap().text = "Independent current edit".into();
        incoming.get_mut(editable_id).unwrap().text = "Peer nested edit".into();
        incoming.get_mut(separate_id).unwrap().text = "Independent peer edit".into();

        let current_path = directory.file("Current Trash");
        let incoming_path = directory.file("Incoming active");
        current.write_new(&current_path).unwrap();
        incoming.write_new(&incoming_path).unwrap();
        let current_file = std::fs::read(&current_path).unwrap();
        let incoming_file = std::fs::read(&incoming_path).unwrap();

        for choice in [Version::Current, Version::Incoming] {
            let mut review = Review::read(
                &current,
                Some(&current_path),
                &current,
                incoming_path.clone(),
            )
            .unwrap();
            let plan = review.plan.as_ref().unwrap();
            assert!(plan.result.is_none());
            let [conflict] = plan.conflicts.as_slice() else {
                panic!("expected one composite Trash conflict");
            };
            assert!(conflict.key.ends_with("/subtree-trash"));
            assert!(conflict.current.contains("Parent: Trash"));
            assert!(conflict.incoming.contains("Peer nested edit"));
            assert!(conflict.incoming.contains("Unchanged body"));
            review.choices.insert(conflict.key.clone(), choice);
            review.update_plan().unwrap();

            let output = directory.file(&format!("Folder Trash result {choice:?}"));
            write_reviewed_copy(
                review.plan.as_ref().unwrap().result.as_ref().unwrap(),
                &output,
                None,
                || review.verify(&current, Some(&current_path), &current),
            )
            .unwrap();
            let result = Project::read(output).unwrap();
            let children = |id| {
                result
                    .get(id)
                    .unwrap()
                    .children
                    .iter()
                    .map(|item| item.id)
                    .collect::<Vec<_>>()
            };
            if choice == Version::Current {
                assert_eq!(children(trash), [folder_id]);
                assert_eq!(children(draft), [before_id, after_id]);
                assert_eq!(
                    result.get(editable_id).unwrap().text,
                    "Original editable body"
                );
            } else {
                assert_eq!(children(draft), [before_id, folder_id, after_id]);
                assert!(children(trash).is_empty());
                assert_eq!(result.get(editable_id).unwrap().text, "Peer nested edit");
            }
            assert_eq!(children(folder_id), [nested_id]);
            assert_eq!(children(nested_id), [editable_id, unchanged_id]);
            assert_eq!(result.get(unchanged_id).unwrap().text, "Unchanged body");
            assert_eq!(
                result.get(before_id).unwrap().text,
                "Independent current edit"
            );
            assert_eq!(
                result.get(separate_id).unwrap().text,
                "Independent peer edit"
            );
            assert!(result.handoff_decisions.is_some());
        }
        assert_eq!(std::fs::read(&current_path).unwrap(), current_file);
        assert_eq!(std::fs::read(&incoming_path).unwrap(), incoming_file);

        for (variation, reason) in [
            ("move out", "boundary"),
            ("move in", "boundary"),
            ("overlap", "overlap"),
            ("reparent", "another parent"),
        ] {
            let mut local = current.clone();
            let mut peer = incoming.clone();
            match variation {
                "move out" => assert!(peer.move_into(&[unchanged_id], research, None)),
                "move in" => assert!(peer.move_into(&[separate_id], nested_id, None)),
                "overlap" => {
                    local = base.clone();
                    assert!(local.trash(&[nested_id]));
                    assert!(local.trash(&[folder_id]));
                }
                "reparent" => assert!(peer.move_into(&[folder_id], research, None)),
                _ => unreachable!(),
            }
            let local_path = directory.file(&format!("Current {variation}"));
            let peer_path = directory.file(&format!("Incoming {variation}"));
            local.write_new(&local_path).unwrap();
            peer.write_new(&peer_path).unwrap();
            let review =
                Review::read(&local, Some(&local_path), &local, peer_path.clone()).unwrap();
            let plan = review.plan.as_ref().unwrap();
            assert!(plan.result.is_none());
            let problem = plan.structural_problem.as_deref().unwrap();
            assert!(problem.contains(reason), "{variation}: {problem}");
            assert!(problem.contains("separate copies"));

            let output = directory.file(&format!("Separate peer version {variation}"));
            write_reviewed_copy(
                &portable_project(&review.incoming).unwrap(),
                &output,
                None,
                || review.verify(&local, Some(&local_path), &local),
            )
            .unwrap();
            assert_eq!(Project::read(output).unwrap(), peer);
            assert_eq!(Project::read(local_path).unwrap(), local);
            assert_eq!(Project::read(peer_path).unwrap(), peer);
        }
    }

    #[test]
    fn subtree_decisions_repeat_only_for_the_exact_chosen_and_incoming_states() {
        let directory = TestDirectory::new();
        let mut base = Project::new("Shared");
        let [draft, research, trash] = [base.items[0].id, base.items[1].id, base.items[2].id];
        let before_id = base.items[0].children[0].id;
        let folder = Item::new("Folder", Kind::Folder);
        let after = Item::new("After", Kind::Text);
        let nested = Item::new("Nested", Kind::Folder);
        let editable = Item::new("Editable", Kind::Text);
        let mut unchanged = Item::new("Unchanged", Kind::Text);
        unchanged.text = "Unchanged body".into();
        let other = Item::new("Unrelated", Kind::Text);
        let [
            folder_id,
            after_id,
            nested_id,
            editable_id,
            unchanged_id,
            other_id,
        ] = [
            folder.id,
            after.id,
            nested.id,
            editable.id,
            unchanged.id,
            other.id,
        ];
        assert!(base.insert(folder, draft, None));
        assert!(base.insert(after, draft, None));
        assert!(base.insert(nested, folder_id, None));
        assert!(base.insert(editable, nested_id, None));
        assert!(base.insert(unchanged, nested_id, None));
        assert!(base.insert(other, research, None));
        base.handoff_ancestor = Some(Ancestor::capture(&base).unwrap());
        let mut active = base.clone();
        active.get_mut(editable_id).unwrap().text = "Reviewed edit".into();
        let added = Item::new("Introduced in the peer subtree", Kind::Text);
        let added_id = added.id;
        assert!(active.insert(added, nested_id, None));

        for permanent in [false, true] {
            let mut destructive = base.clone();
            assert!(destructive.trash(&[folder_id]));
            if permanent {
                assert!(destructive.purge_trash_items(&[folder_id]));
            }
            for peer_destructive in [false, true] {
                let (current, incoming) = if peer_destructive {
                    (&active, &destructive)
                } else {
                    (&destructive, &active)
                };
                let scenario = format!("{permanent}-{peer_destructive}");
                let current_path = directory.file(&format!("Current {scenario}"));
                let incoming_path = directory.file(&format!("Incoming {scenario}"));
                current.write_new(&current_path).unwrap();
                incoming.write_new(&incoming_path).unwrap();
                let current_file = std::fs::read(&current_path).unwrap();
                let incoming_file = std::fs::read(&incoming_path).unwrap();

                for choice in [Version::Current, Version::Incoming] {
                    let trial = format!("{scenario}-{choice:?}");
                    let mut review =
                        Review::read(current, Some(&current_path), current, incoming_path.clone())
                            .unwrap();
                    let initial = review.plan.as_ref().unwrap();
                    let [conflict] = initial.conflicts.as_slice() else {
                        panic!("expected one subtree conflict")
                    };
                    review.choices.insert(conflict.key.clone(), choice);
                    review.update_plan().unwrap();
                    let accepted_path = directory.file(&format!("Accepted {trial}"));
                    write_reviewed_copy(
                        review.plan.as_ref().unwrap().result.as_ref().unwrap(),
                        &accepted_path,
                        None,
                        || review.verify(current, Some(&current_path), current),
                    )
                    .unwrap();
                    let accepted = Project::read(&accepted_path).unwrap();
                    assert!(accepted.handoff_decisions.is_some());

                    let mut peer = incoming.clone();
                    peer.get_mut(other_id).unwrap().text = "Independent peer edit".into();
                    let peer_path = directory.file(&format!("Next peer {trial}"));
                    peer.write_new(&peer_path).unwrap();
                    let repeat =
                        Review::read(&accepted, Some(&accepted_path), &accepted, peer_path)
                            .unwrap();
                    let plan = repeat.plan.as_ref().unwrap();
                    assert!(plan.conflicts.is_empty(), "{trial}");
                    assert_eq!(
                        plan.changes
                            .iter()
                            .any(|change| change.starts_with("Previously resolved")),
                        choice == Version::Current
                    );
                    let output = directory.file(&format!("Repeat result {trial}"));
                    write_reviewed_copy(plan.result.as_ref().unwrap(), &output, None, || {
                        repeat.verify(&accepted, Some(&accepted_path), &accepted)
                    })
                    .unwrap();
                    let result = Project::read(output).unwrap();
                    assert_eq!(result.get(other_id).unwrap().text, "Independent peer edit");
                    assert!(result.handoff_decisions.is_some());
                    let chose_destructive = peer_destructive == (choice == Version::Incoming);
                    if permanent && chose_destructive {
                        assert!(
                            [folder_id, nested_id, editable_id, unchanged_id, added_id]
                                .iter()
                                .all(|id| result.get(*id).is_none())
                        );
                    } else {
                        let parent = if chose_destructive { trash } else { draft };
                        let siblings = &result.get(parent).unwrap().children;
                        if !chose_destructive {
                            assert_eq!(
                                siblings.iter().map(|item| item.id).collect::<Vec<_>>(),
                                [before_id, folder_id, after_id]
                            );
                        }
                        assert_eq!(siblings[usize::from(!chose_destructive)].id, folder_id);
                        let nested = &result.get(folder_id).unwrap().children[0];
                        assert_eq!(nested.id, nested_id);
                        assert_eq!(nested.children[0].id, editable_id);
                        assert_eq!(nested.children[1].id, unchanged_id);
                        assert_eq!(nested.children[1].text, "Unchanged body");
                        assert_eq!(
                            nested.children[0].text,
                            if chose_destructive {
                                ""
                            } else {
                                "Reviewed edit"
                            }
                        );
                        assert_eq!(nested.children.len(), if chose_destructive { 2 } else { 3 });
                        if !chose_destructive {
                            assert_eq!(nested.children[2].id, added_id);
                        }
                    }

                    if !peer_destructive && choice == Version::Current {
                        let mut edited_again = peer.clone();
                        edited_again.get_mut(editable_id).unwrap().notes =
                            Some("Fresh note".into());
                        let mut added_child = peer.clone();
                        assert!(added_child.insert(
                            Item::new("Fresh child", Kind::Text),
                            nested_id,
                            None
                        ));
                        let mut reordered = peer.clone();
                        assert!(reordered.file_items_beside(&[unchanged_id], editable_id, false));
                        let mut new_placement = peer.clone();
                        assert!(new_placement.file_items_beside(&[folder_id], after_id, true));
                        for altered in [edited_again, added_child, reordered, new_placement] {
                            let fresh =
                                reconciliation::reconcile(&result, &altered, &Resolutions::new())
                                    .unwrap()
                                    .unwrap();
                            assert_eq!(fresh.conflicts.len(), 1);
                            assert!(fresh.result.is_none());
                        }

                        let mut crossing = peer.clone();
                        assert!(crossing.move_into(&[added_id], research, None));
                        let fallback =
                            reconciliation::reconcile(&result, &crossing, &Resolutions::new())
                                .unwrap()
                                .unwrap();
                        assert!(fallback.structural_problem.unwrap().contains("boundary"));
                        assert!(fallback.result.is_none());

                        let mut no_proof = result.clone();
                        no_proof.handoff_decisions = None;
                        let ordinary =
                            reconciliation::reconcile(&no_proof, &peer, &Resolutions::new())
                                .unwrap()
                                .unwrap();
                        assert_eq!(ordinary.conflicts.len(), 1);
                        assert!(ordinary.result.is_none());

                        if permanent {
                            let mut orphaned_revival = result.clone();
                            let saved_child = peer.get(added_id).unwrap().clone();
                            assert!(orphaned_revival.insert(saved_child, research, None));
                            let fallback = reconciliation::reconcile(
                                &orphaned_revival,
                                &peer,
                                &Resolutions::new(),
                            )
                            .unwrap()
                            .unwrap();
                            assert!(fallback.structural_problem.unwrap().contains("boundary"));
                            assert!(fallback.result.is_none());

                            let mut revived = result.clone();
                            let mut saved_folder = peer.get(folder_id).unwrap().clone();
                            saved_folder.children[0].children[0].text =
                                "Independent revival edit".into();
                            assert!(revived.insert(saved_folder, draft, Some(1)));
                            let fresh =
                                reconciliation::reconcile(&revived, &peer, &Resolutions::new())
                                    .unwrap()
                                    .unwrap();
                            assert_eq!(fresh.conflicts.len(), 1);
                            assert!(fresh.result.is_none());
                        }
                    }
                }
                assert_eq!(std::fs::read(current_path).unwrap(), current_file);
                assert_eq!(std::fs::read(incoming_path).unwrap(), incoming_file);
            }
        }
    }

    #[test]
    fn dismissed_revision_stays_quiet_until_explicit_review_or_new_content() {
        let directory = TestDirectory::new();
        let incoming_path = directory.file("Incoming");
        let mut workspace = Workspace::blank();
        let mut incoming = workspace.project.clone();
        let same_path = directory.file("Same");
        incoming.write_new(&same_path).unwrap();
        incoming.title = "Changed".into();
        incoming.write_new(&incoming_path).unwrap();
        workspace.check_handoff(incoming_path.clone(), Check::Explicit);
        let review = workspace.incoming_handoff.take().unwrap();
        let selection = workspace
            .handoff_selections
            .get_mut(&workspace.project.id)
            .unwrap();
        selection.handled.insert(review.revision);
        workspace.check_handoff(incoming_path.clone(), Check::Manual);
        assert!(workspace.incoming_handoff.is_none());
        workspace.check_handoff(incoming_path.clone(), Check::Explicit);
        assert!(workspace.incoming_handoff.is_some());
        workspace.check_handoff(same_path.clone(), Check::Explicit);
        assert!(workspace.incoming_handoff.is_none());
        assert_eq!(workspace.status, "No project content changes.");
        incoming.title = "Changed again".into();
        incoming.write(&incoming_path).unwrap();
        workspace.check_handoff(incoming_path.clone(), Check::Manual);
        assert!(workspace.incoming_handoff.is_some());
        assert_eq!(Project::read(&incoming_path).unwrap(), incoming);
        assert_eq!(Project::read(&same_path).unwrap(), workspace.project);
    }

    fn focus_frame(workspace: &mut Workspace, ctx: &egui::Context, events: Vec<egui::Event>) {
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                workspace.check_handoff_on_refocus(ui.ctx());
            },
        );
    }

    #[test]
    fn refocus_detects_a_new_revision_without_reopening_a_dismissed_or_active_review() {
        let directory = TestDirectory::new();
        let incoming_path = directory.file("Incoming");
        let mut workspace = Workspace::blank();
        let ctx = egui::Context::default();
        let refocus = || vec![egui::Event::WindowFocused(true)];
        let mut incoming = workspace.project.clone();
        incoming.title = "First incoming revision".into();
        incoming.write_new(&incoming_path).unwrap();

        focus_frame(&mut workspace, &ctx, refocus());
        assert!(workspace.incoming_handoff.is_none());
        workspace.check_handoff(incoming_path.clone(), Check::Explicit);
        let first = workspace.incoming_handoff.take().unwrap().revision;
        workspace
            .handoff_selections
            .get_mut(&workspace.project.id)
            .unwrap()
            .handled
            .insert(first);
        workspace.status = "Other operation completed.".into();

        focus_frame(&mut workspace, &ctx, refocus());
        assert!(workspace.incoming_handoff.is_none());
        assert_eq!(workspace.status, "Other operation completed.");
        incoming.title = "Second incoming revision".into();
        incoming.write(&incoming_path).unwrap();
        focus_frame(&mut workspace, &ctx, Vec::new());
        assert!(workspace.incoming_handoff.is_none());
        focus_frame(&mut workspace, &ctx, refocus());
        assert_eq!(
            workspace.incoming_handoff.as_ref().unwrap().incoming.title,
            incoming.title
        );

        incoming.title = "Third incoming revision".into();
        incoming.write(&incoming_path).unwrap();
        focus_frame(&mut workspace, &ctx, refocus());
        assert_eq!(
            workspace.incoming_handoff.as_ref().unwrap().incoming.title,
            "Second incoming revision"
        );
        let second = workspace.incoming_handoff.take().unwrap().revision;
        workspace
            .handoff_selections
            .get_mut(&workspace.project.id)
            .unwrap()
            .handled
            .insert(second);
        focus_frame(&mut workspace, &ctx, refocus());
        assert_eq!(
            workspace.incoming_handoff.as_ref().unwrap().incoming.title,
            incoming.title
        );
    }

    #[test]
    fn refocus_reports_an_unavailable_selected_file_once_until_it_recovers() {
        let directory = TestDirectory::new();
        let incoming_path = directory.file("Incoming");
        let mut workspace = Workspace::blank();
        let ctx = egui::Context::default();
        workspace.project.write_new(&incoming_path).unwrap();
        workspace.check_handoff(incoming_path.clone(), Check::Explicit);
        std::fs::remove_file(&incoming_path).unwrap();

        let refocus = || vec![egui::Event::WindowFocused(true)];
        focus_frame(&mut workspace, &ctx, refocus());
        assert!(
            workspace
                .problem
                .take()
                .unwrap()
                .contains("Choose a complete, readable Scribbler project")
        );
        focus_frame(&mut workspace, &ctx, refocus());
        assert!(workspace.problem.is_none());
        workspace.check_handoff(incoming_path.clone(), Check::Manual);
        assert!(workspace.problem.take().is_some());

        workspace.project.write_new(&incoming_path).unwrap();
        focus_frame(&mut workspace, &ctx, refocus());
        assert!(workspace.problem.is_none());
        std::fs::remove_file(&incoming_path).unwrap();
        focus_frame(&mut workspace, &ctx, refocus());
        assert!(workspace.problem.is_some());
    }

    #[test]
    fn portable_export_reports_linked_research_media() {
        let mut project = Project::new("Linked work");
        project.items[1].external_media = Some("local.pdf".into());
        let error = portable_project(&project).unwrap_err();
        assert!(error.to_string().contains("Research"));
    }
}
