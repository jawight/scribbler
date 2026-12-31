use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::Duration,
};

use eframe::egui;
use scribbler::{
    backup::{self, BackupConfig, BackupTrigger},
    handoff_reconciliation::{Resolutions, Version},
    interchange,
    project::{FORMAT_VERSION, MapMergeReview, Project, ProjectError},
};
use uuid::Uuid;

use crate::{PROJECT_EXTENSION, Workspace, tr};

const RECOVERY_WARNING: &str = "The source Binder could not be read. Recover available documents as a flat list without the original project metadata?";

pub(super) enum ProjectImport {
    FlatRecovery(Box<interchange::FlatRecovery>),
    Choice {
        source: Box<Project>,
        warnings: Vec<String>,
        backup: bool,
    },
    Progress(MergeProgress),
    Review(Box<RelatedMapReview>),
}

pub(super) struct MergeProgress {
    destination: Arc<Project>,
    canceled: Arc<AtomicBool>,
    finished: Receiver<MergeOutcome>,
    review_input: Option<(Arc<Project>, Resolutions, bool)>,
}

type MergeOutcome = Result<(Project, Option<Uuid>, MapMergeReview), String>;

pub(super) struct RelatedMapReview {
    destination: Arc<Project>,
    source: Arc<Project>,
    choices: Resolutions,
    review: MapMergeReview,
    problem: Option<String>,
}

#[derive(Clone, Copy)]
enum RelatedChoice {
    ImportOnly,
    Merge,
}

impl Workspace {
    pub(super) fn project_import_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Import Project", |ui| {
            let picker = if ui.button("Project File…").clicked() {
                Some(false)
            } else if ui.button("Scrivener Project Folder…").clicked() {
                Some(true)
            } else {
                None
            };
            if let Some(folder) = picker {
                ui.close();
                let dialog = rfd::FileDialog::new();
                let path = if folder {
                    dialog.pick_folder()
                } else {
                    dialog
                        .add_filter("Project", &[PROJECT_EXTENSION, "scriv", "scrivx"])
                        .pick_file()
                };
                self.finish_project_import(path.as_deref());
            }
        });
    }

    fn finish_project_import(&mut self, path: Option<&Path>) {
        let Some(path) = path else { return };
        if self
            .path
            .as_deref()
            .is_some_and(|active| same_file(active, path))
        {
            self.problem = Some("This project is already open as the import destination.".into());
            return;
        }
        match read_source(path) {
            Ok(import) if import.project.id == self.project.id => {
                self.project_import = Some(ProjectImport::Choice {
                    source: Box::new(import.project),
                    warnings: import.warnings,
                    backup: self.preferences.backup_before_related_import,
                });
            }
            Ok(import) => self.import_project_copy(&import.project, &import.warnings),
            Err(error) => self.offer_flat_recovery(path, error),
        }
    }

    fn offer_flat_recovery(&mut self, path: &Path, import_error: String) {
        match interchange::prepare_flat_recovery(path) {
            Ok(Some(recovery)) => {
                self.project_import = Some(ProjectImport::FlatRecovery(Box::new(recovery)));
            }
            Ok(None) => {
                self.problem = Some(format!("Could not import the project. {import_error}"))
            }
            Err(error) => self.problem = Some(format!("Could not recover the project. {error}")),
        }
    }

    fn apply_flat_recovery(&mut self, recovery: interchange::FlatRecovery) {
        let count = recovery.group.children.len();
        let noun = if count == 1 { "item" } else { "items" };
        self.status = format!("Recovered {count} {noun} into {}.", recovery.group.title);
        if !recovery.skipped.is_empty() {
            self.problem = Some(format!(
                "Recovery completed with omissions.\n{}",
                recovery.skipped.join("\n")
            ));
        }
        self.project.items.push(recovery.group);
        self.edited();
    }

    fn import_project_copy(&mut self, source: &Project, warnings: &[String]) {
        let mut source = source.clone();
        source.migrate_story_documents();
        match self.project.import_project_with_warnings(&source) {
            Ok((_, transfer_warnings)) => {
                let warnings = [warnings, &transfer_warnings].concat();
                self.edited();
                self.status = format!("Imported {}.", source.title);
                if !warnings.is_empty() {
                    self.problem = Some(format!(
                        "Imported the project with omissions.\n{}",
                        warnings.join("\n")
                    ));
                }
            }
            Err(error) => self.problem = Some(format!("Could not import the project. {error}")),
        }
    }

    fn start_related_import(
        &mut self,
        source: Project,
        choice: RelatedChoice,
        backup: bool,
        warnings: &[String],
    ) {
        self.preferences.backup_before_related_import = backup;
        self.persist_preferences();
        if backup && let Err(error) = self.backup_before_related_import() {
            self.problem = Some(format!("Could not create the destination backup. {error}"));
            return;
        }
        match choice {
            RelatedChoice::ImportOnly => self.import_project_copy(&source, warnings),
            RelatedChoice::Merge => self.stage_related_import(
                Arc::new(self.project.clone()),
                Arc::new(source),
                Resolutions::new(),
                false,
            ),
        }
    }

    fn stage_related_import(
        &mut self,
        destination: Arc<Project>,
        source: Arc<Project>,
        choices: Resolutions,
        reviewed: bool,
    ) {
        let project = Arc::clone(&destination);
        let incoming = Arc::clone(&source);
        let resolutions = choices.clone();
        let canceled = Arc::new(AtomicBool::new(false));
        let cancellation = Arc::clone(&canceled);
        let (sender, finished) = mpsc::channel();
        match std::thread::Builder::new()
            .name("project merge".into())
            .spawn(move || {
                let result = project
                    .stage_related_merge_review(&incoming, &resolutions, || {
                        cancellation.load(Ordering::Relaxed)
                    })
                    .map_err(|error| error.to_string());
                let _ = sender.send(result);
            }) {
            Ok(_) => {
                self.project_import = Some(ProjectImport::Progress(MergeProgress {
                    destination,
                    canceled,
                    finished,
                    review_input: Some((source, choices, reviewed)),
                }))
            }
            Err(error) => self.problem = Some(format!("Could not start the merge. {error}")),
        }
    }

    fn backup_before_related_import(&self) -> Result<(), String> {
        let config = self
            .preferences
            .backup
            .clone()
            .or_else(|| {
                let path = self.path.as_ref()?;
                Some(BackupConfig {
                    destination: path.with_file_name("Scribbler Backups"),
                    on_open: false,
                    on_close: false,
                    compression: backup::Compression::None,
                    retention: None,
                    dated_names: true,
                    retention_disabled: false,
                })
            })
            .ok_or("Save the destination or configure a backup folder first.")?;

        // The open project can contain edits that its file does not have yet.
        let temporary = preparation_directory().map_err(|error| error.to_string())?;
        let filename = self.path.as_deref().and_then(Path::file_name);
        let payload = temporary
            .0
            .join(filename.unwrap_or_else(|| std::ffi::OsStr::new("Untitled.scbr")));
        self.project
            .write_new_verified(&payload)
            .map_err(|error| error.to_string())?;
        if self.preferences.backup.is_some() {
            backup::backup_project_to_existing_folder(
                &config,
                BackupTrigger::Manual,
                self.project.id,
                &payload,
            )
        } else {
            backup::backup_project(&config, BackupTrigger::Manual, self.project.id, payload)
        }
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub(super) fn cancel_project_import(&mut self) {
        if let Some(ProjectImport::Progress(progress)) = self.project_import.take() {
            progress.canceled.store(true, Ordering::Relaxed);
            self.status = "Project merge interrupted.".into();
        }
    }

    pub(super) fn project_import_dialog(&mut self, ctx: &egui::Context) {
        let Some(import) = self.project_import.take() else {
            return;
        };
        match import {
            ProjectImport::FlatRecovery(recovery) => {
                let modal =
                    egui::Modal::new(egui::Id::new("flat project recovery")).show(ctx, |ui| {
                        ui.heading("Recover Project?");
                        ui.label(RECOVERY_WARNING);
                        ui.horizontal(|ui| {
                            (ui.button("Cancel").clicked(), ui.button("OK").clicked())
                        })
                        .inner
                    });
                let (cancel, confirm) = modal.inner;
                if !cancel && !modal.should_close() {
                    if confirm {
                        self.apply_flat_recovery(*recovery);
                    } else {
                        self.project_import = Some(ProjectImport::FlatRecovery(recovery));
                    }
                }
            }
            ProjectImport::Choice {
                source,
                mut backup,
                warnings,
            } => {
                let modal =
                    egui::Modal::new(egui::Id::new("related project import")).show(ctx, |ui| {
                        ui.heading("Import Related Project");
                        ui.label(&source.title);
                        if let Some(editor) = source
                            .editor_attribution
                            .as_deref()
                            .filter(|name| !name.trim().is_empty())
                        {
                            ui.label(format!("Source editor: {editor}"));
                        }
                        ui.checkbox(&mut backup, "Back up the destination project");
                        ui.horizontal(|ui| {
                            (
                                ui.button("Cancel").clicked(),
                                ui.button("Import Only").clicked(),
                                ui.button("Import and Merge").clicked(),
                            )
                        })
                        .inner
                    });
                let (cancel, copy, merge) = modal.inner;
                if !cancel && !modal.should_close() {
                    if copy || merge {
                        self.start_related_import(
                            *source,
                            if copy {
                                RelatedChoice::ImportOnly
                            } else {
                                RelatedChoice::Merge
                            },
                            backup,
                            &warnings,
                        );
                    } else {
                        self.project_import = Some(ProjectImport::Choice {
                            source,
                            backup,
                            warnings,
                        });
                    }
                }
            }
            ProjectImport::Review(mut review) => {
                let modal =
                    egui::Modal::new(egui::Id::new("related map merge review")).show(ctx, |ui| {
                        ui.heading(tr("Review Maps and Places"));
                        egui::ScrollArea::vertical()
                            .max_height(440.0)
                            .show(ui, |ui| {
                                for warning in &review.review.warnings {
                                    ui.label(warning);
                                }
                                for conflict in &review.review.conflicts {
                                    ui.push_id(&conflict.key, |ui| {
                                        ui.separator();
                                        ui.strong(&conflict.label);
                                        for (side, title, value) in [
                                            (Version::Current, "Keep Current", &conflict.current),
                                            (Version::Incoming, "Use Incoming", &conflict.incoming),
                                        ] {
                                            if ui
                                                .selectable_label(
                                                    review.choices.get(&conflict.key)
                                                        == Some(&side),
                                                    tr(title),
                                                )
                                                .clicked()
                                            {
                                                review.choices.insert(conflict.key.clone(), side);
                                            }
                                            ui.label(value);
                                        }
                                    });
                                }
                            });
                        if let Some(problem) = &review.problem {
                            ui.label(problem);
                        }
                        let ready = review
                            .review
                            .conflicts
                            .iter()
                            .all(|conflict| review.choices.contains_key(&conflict.key));
                        ui.horizontal(|ui| {
                            (
                                ui.button("Cancel").clicked(),
                                ui.add_enabled(
                                    ready
                                        && (review.problem.is_none()
                                            || !review.review.conflicts.is_empty()),
                                    egui::Button::new(tr("Apply Merge")),
                                )
                                .clicked(),
                            )
                        })
                        .inner
                    });
                let (cancel, apply) = modal.inner;
                if apply && self.project != *review.destination {
                    self.problem = Some("The destination changed during merge review.".into());
                } else if apply {
                    self.stage_related_import(
                        review.destination,
                        review.source,
                        review.choices,
                        true,
                    );
                } else if !cancel && !modal.should_close() {
                    self.project_import = Some(ProjectImport::Review(review));
                }
            }
            ProjectImport::Progress(progress) => {
                let modal =
                    egui::Modal::new(egui::Id::new("project merge progress")).show(ctx, |ui| {
                        ui.heading("Merging Project");
                        ui.spinner();
                        ui.button("Cancel").clicked()
                    });
                if modal.inner || modal.should_close() {
                    self.project_import = Some(ProjectImport::Progress(progress));
                    self.cancel_project_import();
                    return;
                }
                match progress.finished.try_recv() {
                    Ok(result) => {
                        if let (Ok((staged, _, review)), Some((source, choices, reviewed))) =
                            (&result, progress.review_input)
                            && (!review
                                .conflicts
                                .iter()
                                .all(|conflict| choices.contains_key(&conflict.key))
                                || (!reviewed && !review.warnings.is_empty())
                                || staged.validate().is_err())
                        {
                            let problem = staged.validate().err().map(|error| error.to_string());
                            let (_, _, review) = result.expect("review requires a staged merge");
                            self.project_import =
                                Some(ProjectImport::Review(Box::new(RelatedMapReview {
                                    destination: progress.destination,
                                    source,
                                    choices,
                                    review,
                                    problem,
                                })));
                        } else {
                            self.finish_related_merge(ctx, &progress.destination, result);
                        }
                    }
                    Err(TryRecvError::Empty) => {
                        self.project_import = Some(ProjectImport::Progress(progress));
                        ctx.request_repaint_after(Duration::from_millis(30));
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.problem = Some("The merge did not complete.".into());
                    }
                }
            }
        }
    }

    fn finish_related_merge(
        &mut self,
        ctx: &egui::Context,
        destination: &Project,
        outcome: MergeOutcome,
    ) {
        if self.project != *destination {
            self.problem = Some("The destination changed while the merge was in progress.".into());
            return;
        }
        let (mut staged, collection) = match outcome {
            Ok((ref staged, _, _)) if staged == destination => {
                self.status = "No project changes to merge.".into();
                return;
            }
            Ok((staged, collection, _)) => (staged, collection),
            Err(error) => {
                self.problem = Some(format!("Could not merge the project. {error}"));
                return;
            }
        };
        staged.migrate_story_documents();
        if let Err(error) = staged.validate() {
            self.problem = Some(format!("Could not merge the project. {error}"));
            return;
        }
        if let Some(path) = &self.path {
            if let Err(error) = staged.write_if_unchanged(path, &self.saved) {
                self.problem = Some(format!("Could not save the merged project. {error}"));
                return;
            }
            self.saved = staged.clone();
            self.edited_at = None;
        } else {
            self.edited();
        }
        self.project = staged;
        self.invalidate_map_images();
        self.clear_binder_history();
        self.shared_text_history = Default::default();
        self.find.regex_undo = Default::default();
        self.find.clear_match();
        ctx.data_mut(|data| data.remove_by_type::<egui::text_edit::TextEditState>());
        self.clear_note_history(ctx);
        if let Some(collection) = collection {
            self.open_in_pane(Some(collection), self.active_secondary);
        }
        self.status = "Project merge complete.".into();
    }
}

fn same_file(first: &Path, second: &Path) -> bool {
    if first == second
        || first
            .canonicalize()
            .ok()
            .zip(second.canonicalize().ok())
            .is_some_and(|(first, second)| first == second)
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(first), Ok(second)) = (first.metadata(), second.metadata()) {
            return (first.dev(), first.ino()) == (second.dev(), second.ino());
        }
    }
    false
}

fn read_source(path: &Path) -> Result<interchange::ScrivenerImport, String> {
    if path.is_dir()
        || path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("scrivx"))
    {
        return interchange::import_scrivener_with_warnings(path)
            .map_err(|error| error.to_string());
    }
    match Project::read_with_format(path) {
        Ok((project, false)) => Ok(project),
        Ok((_, true)) => prepare_legacy_source(path),
        Err(ProjectError::UnsupportedVersion(version)) if version > FORMAT_VERSION => Err(format!(
            "Update Scribbler to import project version {version}."
        )),
        Err(error) => Err(error.to_string()),
    }
    .map(|project| interchange::ScrivenerImport {
        project,
        warnings: Vec::new(),
        binder_recovered: false,
    })
}

struct PreparationDirectory(PathBuf);

impl Drop for PreparationDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn preparation_directory() -> std::io::Result<PreparationDirectory> {
    let directory = std::env::temp_dir().join(format!("scribbler-import-{}", Uuid::new_v4()));
    fs::create_dir(&directory)?;
    Ok(PreparationDirectory(directory))
}

fn prepare_legacy_source(source: &Path) -> Result<Project, String> {
    let directory = preparation_directory()
        .map_err(|error| format!("Could not create a temporary project copy. {error}"))?;
    let copy = directory.0.join("source.scbr");
    fs::copy(source, &copy)
        .map_err(|error| format!("Could not copy the older project. {error}"))?;
    let result = (|| {
        let project = Project::read(&copy)?;
        project.write(&copy)?;
        Project::read(&copy)
    })();
    result.map_err(|error| format!("Could not convert the older project copy. {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::{
        metadata::{Choice, FieldDefinition, FieldKind, FieldValue},
        organization::ReferenceTarget,
        project::{Attachment, Item, Kind, Snapshot},
        rich_text::RichText,
    };

    fn fixture_directory() -> PreparationDirectory {
        let path = std::env::temp_dir().join(format!("scribbler-import-test-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        PreparationDirectory(path)
    }

    #[test]
    fn project_import_a01_structured_copy() {
        let directory = fixture_directory();
        let source_path = directory.0.join("source.scbr");
        let destination_path = directory.0.join("destination.scbr");
        let mut source = Project::new("Source title");
        let mut folder = Item::new("Nested", Kind::Folder);
        let mut first = Item::new("First", Kind::Text);
        first.text = "Body text".into();
        first.synopsis = Some("Synopsis".into());
        first.set_notes("Document notes".into(), None);
        first
            .text_snapshots
            .push(Snapshot::new("Before", "Earlier text".into()));
        let section = Choice::new("Scene");
        first.metadata.section = Some(section.id);
        source.metadata.sections.push(section);
        let field = FieldDefinition::new("Point of view", FieldKind::Text);
        first
            .metadata
            .set(&field, Some(FieldValue::Text("Alex".into())));
        source.metadata.fields.push(field);
        folder
            .children
            .extend([first.clone(), Item::new("Second", Kind::Text)]);
        source.items[0].children = vec![folder];
        let mut media = Item::new("Research sample", Kind::Text);
        media.attachments.push(Attachment {
            name: "sample.pdf".into(),
            data_base64: "JVBERg==".into(),
        });
        source.items[1].children.push(media.clone());
        source.write(&source_path).unwrap();
        let source_bytes = fs::read(&source_path).unwrap();

        let mut destination = Workspace::blank();
        destination.project = Project::new("Destination");
        let control = destination.project.items.clone();
        destination.selected = Some(control[0].children[0].id);
        destination.finish_project_import(Some(&source_path));
        assert!(destination.problem.is_none());
        assert!(destination.dirty());
        assert_eq!(destination.selected, Some(control[0].children[0].id));
        destination.project.write(&destination_path).unwrap();
        let mut reopened = Project::read(&destination_path).unwrap();
        assert_eq!(reopened.items[..control.len()], control);
        assert_eq!(reopened.items.len(), control.len() + 1);
        let group = reopened.items.last().unwrap();
        assert_eq!(group.title, "Source title");
        assert_eq!(group.kind, Kind::Folder);
        let items = &group.children[0].children[0].children;
        assert_eq!(
            items
                .iter()
                .map(|item| item.title.as_str())
                .collect::<Vec<_>>(),
            ["First", "Second"]
        );
        let copied = &items[0];
        assert_ne!(copied.id, first.id);
        assert_eq!(copied.text, first.text);
        assert_eq!(copied.synopsis, first.synopsis);
        assert_eq!(copied.notes, first.notes);
        assert_eq!(copied.text_snapshots, first.text_snapshots);
        assert_eq!(
            copied.metadata.section,
            Some(reopened.metadata.sections[0].id)
        );
        assert_eq!(
            copied.metadata.custom.get(&reopened.metadata.fields[0].id),
            Some(&FieldValue::Text("Alex".into()))
        );
        assert_eq!(group.children[1].children[0].attachments, media.attachments);
        reopened.get_mut(copied.id).unwrap().text = "Edited copy".into();
        reopened.write(&destination_path).unwrap();
        assert_eq!(fs::read(&source_path).unwrap(), source_bytes);
        assert_eq!(
            Project::read(&source_path)
                .unwrap()
                .get(first.id)
                .unwrap()
                .text,
            "Body text"
        );
    }

    #[test]
    fn project_import_a01_reads_scrivener_package_and_manifest() {
        let directory = fixture_directory();
        let package = directory.0.join("Source.scriv");
        let [draft, research, trash, document] = std::array::from_fn::<_, 4, _>(|_| Uuid::new_v4());
        let data = package.join("Files/Data").join(document.to_string());
        fs::create_dir_all(&data).unwrap();
        let manifest = package.join("Source.scrivx");
        let xml = format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
            <BinderItem UUID="{draft}" Type="DraftFolder"><Title>Draft</Title><Children>
            <BinderItem UUID="{document}" Type="Text"><Title>Imported document</Title></BinderItem>
            </Children></BinderItem>
            <BinderItem UUID="{research}" Type="ResearchFolder"><Title>Research</Title></BinderItem>
            <BinderItem UUID="{trash}" Type="TrashFolder"><Title>Trash</Title></BinderItem>
            </Binder></ScrivenerProject>"#
        );
        fs::write(&manifest, &xml).unwrap();
        let synopsis = data.join("synopsis.txt");
        fs::write(&synopsis, "Package synopsis").unwrap();

        let mut workspace = Workspace::blank();
        for path in [&package, &manifest] {
            workspace.finish_project_import(Some(path));
            assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
            let group = workspace.project.items.last().unwrap();
            assert_eq!(group.title, "Source");
            let copied = &group.children[0].children[0];
            assert_ne!(copied.id, document);
            assert_eq!(copied.title, "Imported document");
            assert_eq!(copied.synopsis.as_deref(), Some("Package synopsis"));
        }
        assert_eq!(fs::read_to_string(&manifest).unwrap(), xml);
        assert_eq!(fs::read_to_string(&synopsis).unwrap(), "Package synopsis");
    }

    #[test]
    fn project_import_a02_repeated_copy_preserves_local_relationships() {
        let directory = fixture_directory();
        let source_path = directory.0.join("source.scbr");
        let mut source = Project::new("Repeated source");
        let mut workspace = Workspace::blank();
        let mut target = Item::new("Matching title", Kind::Text);
        let unrelated = workspace.project.items[0].children[0].id;
        workspace.project.items[0].children[0]
            .title
            .clone_from(&target.title);
        let color = Choice::new("Blue");
        workspace.project.metadata.labels.push(color.clone());
        let source_blue = Choice::new("Blue");
        target.metadata.label = Some(source_blue.id);
        source.metadata.labels.push(source_blue);
        target.external_media = Some(directory.0.join("linked.pdf"));
        let target_path = target.external_media.clone();
        let editor = &mut source.items[0].children[0];
        editor.text = "one two".into();
        editor.set_notes("see".into(), None);
        let mut rich = RichText::default();
        rich.set_link(&editor.text, 0..3, ReferenceTarget::Item(target.id));
        rich.set_link(&editor.text, 4..7, ReferenceTarget::Item(unrelated));
        editor.set_note_link(0..3, ReferenceTarget::Item(target.id));
        let mut snapshot = Snapshot::new("Snapshot", editor.text.clone());
        snapshot.rich_text = Some(rich.clone());
        editor.text_snapshots.push(snapshot);
        editor.rich_text = Some(rich);
        source
            .organization_state
            .get_or_insert_with(Default::default)
            .add_bookmark(Some(editor.id), "Target", ReferenceTarget::Item(target.id))
            .unwrap();
        source.items[0].children.push(target);
        source.write(&source_path).unwrap();

        let mut roles = Vec::new();
        for _ in 0..2 {
            workspace.finish_project_import(Some(&source_path));
            assert!(workspace.problem.is_none());
            let group = workspace.project.items.last().unwrap();
            assert_eq!(group.title, "Repeated source");
            let children = &group.children[0].children;
            let (editor, target) = (&children[0], &children[1]);
            let copied_target = ReferenceTarget::Item(target.id);
            let rich = editor.rich_text.as_ref().unwrap();
            assert_eq!(rich.links().len(), 1);
            assert_eq!(rich.links()[0].target, copied_target);
            assert_eq!(editor.note_links()[0].target, copied_target);
            assert_eq!(
                editor.text_snapshots[0].rich_text.as_ref().unwrap().links()[0].target,
                copied_target
            );
            assert_eq!(
                workspace
                    .project
                    .organization_state
                    .as_ref()
                    .unwrap()
                    .bookmarks_for(Some(editor.id))
                    .next()
                    .unwrap()
                    .target,
                copied_target,
            );
            assert_eq!(target.external_media, target_path);
            assert_eq!(target.metadata.label, Some(color.id));
            assert_ne!(target.id, unrelated);
            roles.push((editor.id, target.id));
        }
        assert_ne!(roles[0].0, roles[1].0);
        assert_ne!(roles[0].1, roles[1].1);
        workspace.project.get_mut(roles[1].0).unwrap().text = "Independent edit".into();
        assert_eq!(workspace.project.get(roles[0].0).unwrap().text, "one two");
    }

    #[test]
    fn project_import_a03_cancel_and_reject_invalid_sources() {
        let directory = fixture_directory();
        let mut workspace = Workspace::blank();
        workspace.project = Project::new("Destination");
        let before = workspace.project.clone();
        let saved = directory.0.join("saved.scbr");
        before.write(&saved).unwrap();
        workspace.path = Some(saved.clone());

        workspace.finish_project_import(None);
        assert!(workspace.problem.is_none());
        assert!(!workspace.dirty());
        assert_eq!(workspace.project, before);

        let unreadable = directory.0.join("Unreadable.scriv");
        fs::create_dir(&unreadable).unwrap();
        let newer = directory.0.join("newer.scbr");
        let bytes = serde_json::to_vec(&serde_json::json!({
            "version": FORMAT_VERSION + 1,
            "project": Project::new("Newer"),
        }))
        .unwrap();
        fs::write(&newer, &bytes).unwrap();
        let saved_bytes = fs::read(&saved).unwrap();

        for path in [&unreadable, &saved, &newer] {
            workspace.problem = None;
            workspace.finish_project_import(Some(path));
            assert!(workspace.problem.is_some());
            assert!(!workspace.dirty());
            assert_eq!(workspace.project, before);
            assert_eq!(Project::read(&saved).unwrap(), before);
            assert_eq!(fs::read(&saved).unwrap(), saved_bytes);
        }
        assert!(
            workspace
                .problem
                .as_deref()
                .unwrap()
                .contains("Update Scribbler")
        );
        assert_eq!(fs::read(&newer).unwrap(), bytes);
        assert_eq!(fs::read_dir(&unreadable).unwrap().count(), 0);
    }

    #[test]
    fn project_import_a04_prepares_supported_older_source() {
        let directory = fixture_directory();
        let path = directory.0.join("legacy.scbr");
        let mut source = Project::new("Legacy");
        source.items[0].children[0].text = "Older text".into();
        let bytes = serde_json::to_vec_pretty(&source).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(Project::read_with_format(&path).unwrap().1);

        let mut workspace = Workspace::blank();
        workspace.finish_project_import(Some(&path));
        assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
        let group = workspace.project.items.last().unwrap();
        assert_eq!(group.title, "Legacy");
        assert_eq!(group.children[0].children[0].text, "Older text");
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(Project::read_with_format(&path).unwrap().1);
    }
}

#[cfg(test)]
#[path = "project_import_merge_tests.rs"]
mod merge_tests;

#[cfg(test)]
mod flat_recovery_tests;

#[cfg(test)]
mod document_target_tests;
