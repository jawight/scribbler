use std::path::Path;

use eframe::egui::{self, ViewportCommand, ViewportId};
use scribbler::preferences::TutorialCopy;

use super::{OpenProject, ProjectWindows, Workspace};
use crate::help_view::{TutorialAction, tutorial_project, validated_copy};
use crate::{PROJECT_EXTENSION, Project, with_extension};

pub(super) enum Reset {
    Confirm(TutorialCopy),
    OfferFreshCopy,
}

#[derive(Clone, Copy)]
enum ResetDecision {
    Cancel,
    Save,
    Discard,
}

impl ProjectWindows {
    pub(super) fn tutorial_action(
        &mut self,
        requester: ViewportId,
        action: TutorialAction,
        ctx: &egui::Context,
    ) {
        if self.tutorial_reset.is_some() {
            return;
        }
        let copy = self.root.preferences.tutorial_copy.clone();
        match (action, copy) {
            (TutorialAction::Open, Some(copy)) => match validated_copy(&copy) {
                Ok(Some(project)) => self.open_tutorial_copy(requester, copy, project, ctx),
                Ok(None) => self.create_tutorial_copy(requester, ctx),
                Err(error) => self.tutorial_problem(
                    format!("Could not reopen the interactive tutorial. {error}"),
                    ctx,
                ),
            },
            (TutorialAction::Open, None) => self.create_tutorial_copy(requester, ctx),
            (TutorialAction::Reset, Some(copy)) => {
                self.tutorial_reset = Some(Reset::Confirm(copy));
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            (TutorialAction::Reset, None) => {}
        }
    }

    fn create_tutorial_copy(&mut self, requester: ViewportId, ctx: &egui::Context) {
        let mut project = match tutorial_project() {
            Ok(project) => project,
            Err(error) => {
                self.tutorial_problem(
                    format!("The installed interactive tutorial is missing or unreadable. {error}"),
                    ctx,
                );
                return;
            }
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Scribbler project", &[PROJECT_EXTENSION])
            .set_file_name(format!("Interactive Tutorial.{PROJECT_EXTENSION}"))
            .save_file()
        else {
            return;
        };
        let path = with_extension(path, PROJECT_EXTENSION);
        project.title = crate::title_from_path(&path);
        if let Err(error) = project.write_new_verified(&path) {
            self.tutorial_problem(
                format!("Could not save the interactive tutorial. {error}"),
                ctx,
            );
            return;
        }
        let copy = TutorialCopy {
            path: path.canonicalize().unwrap_or(path),
            project: project.id,
        };
        self.root.preferences.tutorial_copy = Some(copy.clone());
        self.sync_tutorial_preferences();
        self.open_tutorial_copy(requester, copy, project, ctx);
    }

    fn open_tutorial_copy(
        &mut self,
        requester: ViewportId,
        copy: TutorialCopy,
        project: Project,
        ctx: &egui::Context,
    ) {
        self.open_project(
            requester,
            OpenProject {
                path: copy.path,
                template: None,
            },
            super::ProjectSource::Tutorial(project),
            ctx,
        );
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn tutorial_problem(&mut self, problem: String, ctx: &egui::Context) {
        self.root.problem = Some(problem);
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn tutorial_owner(&mut self, copy: &TutorialCopy) -> Option<(ViewportId, &mut Workspace)> {
        std::iter::once((ViewportId::ROOT, &mut self.root))
            .chain(
                self.children
                    .iter_mut()
                    .map(|(id, workspace)| (*id, workspace)),
            )
            .find(|(_, workspace)| {
                workspace.project.id == copy.project
                    && workspace
                        .path
                        .as_deref()
                        .is_some_and(|path| same_path(path, &copy.path))
            })
    }

    pub(super) fn draw_tutorial_reset(&mut self, ctx: &egui::Context) {
        let Some(reset) = self.tutorial_reset.take() else {
            return;
        };
        match reset {
            Reset::Confirm(copy) => {
                let owner = self.tutorial_owner(&copy);
                let dirty = owner
                    .as_ref()
                    .is_some_and(|(_, workspace)| workspace.dirty());
                let mut decision = None;
                let modal =
                    egui::Modal::new(egui::Id::new("reset interactive tutorial")).show(ctx, |ui| {
                        ui.heading("Reset Interactive Tutorial?");
                        ui.label(
                            "Scribbler will close the tutorial and move its editable copy to Trash.",
                        );
                        if let Some((_, workspace)) = &owner
                            && let Some(problem) = &workspace.problem
                        {
                            ui.label(problem);
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                decision = Some(ResetDecision::Cancel);
                            }
                            if dirty && ui.button("Save and Reset").clicked() {
                                decision = Some(ResetDecision::Save);
                            }
                            if ui
                                .button(if dirty {
                                    "Discard Changes and Reset"
                                } else {
                                    "Move to Trash"
                                })
                                .clicked()
                            {
                                decision = Some(ResetDecision::Discard);
                            }
                        });
                    });
                if modal.should_close() {
                    return;
                }
                if let Some(decision) = decision {
                    self.complete_tutorial_reset(
                        copy,
                        decision,
                        ctx,
                        crate::scratch_pad::trash_file,
                    );
                } else {
                    self.tutorial_reset = Some(Reset::Confirm(copy));
                }
            }
            Reset::OfferFreshCopy => {
                let mut decision = None;
                let modal =
                    egui::Modal::new(egui::Id::new("fresh interactive tutorial")).show(ctx, |ui| {
                        ui.heading("Create a fresh tutorial?");
                        ui.horizontal(|ui| {
                            if ui.button("Not Now").clicked() {
                                decision = Some(false);
                            }
                            if ui.button("Choose Location…").clicked() {
                                decision = Some(true);
                            }
                        });
                    });
                match decision {
                    Some(true) => self.create_tutorial_copy(ViewportId::ROOT, ctx),
                    None if !modal.should_close() => {
                        self.tutorial_reset = Some(Reset::OfferFreshCopy)
                    }
                    _ => {}
                }
            }
        }
    }

    fn complete_tutorial_reset(
        &mut self,
        copy: TutorialCopy,
        decision: ResetDecision,
        ctx: &egui::Context,
        trash: impl FnOnce(&Path) -> std::io::Result<()>,
    ) {
        if matches!(decision, ResetDecision::Cancel) {
            return;
        }
        // Check identity before offering to save over the recorded location.
        if let Err(error) = validated_copy(&copy) {
            self.tutorial_problem(
                format!("Could not reset the interactive tutorial. {error}"),
                ctx,
            );
            return;
        }
        if let Some((id, workspace)) = self.tutorial_owner(&copy)
            && ((matches!(decision, ResetDecision::Save) && !workspace.manual_save(false))
                || !workspace.close_project(ctx, id))
        {
            self.tutorial_reset = Some(Reset::Confirm(copy));
            return;
        }
        let mut recent = self.root.preferences.recent_projects.clone();
        recent.retain(|path| !same_path(path, &copy.path));
        let result = validated_copy(&copy).and_then(|project| {
            if project.is_some() {
                trash(&copy.path).map_err(|error| error.to_string())?;
            }
            Ok(())
        });
        if let Err(error) = result {
            self.tutorial_problem(
                format!("Could not move the interactive tutorial to Trash. {error}"),
                ctx,
            );
            return;
        }
        self.root.preferences.tutorial_copy = None;
        self.root.preferences.recent_projects = recent;
        self.sync_tutorial_preferences();
        self.tutorial_reset = Some(Reset::OfferFreshCopy);
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn sync_tutorial_preferences(&mut self) {
        self.root.persist_preferences();
        for (_, workspace) in &mut self.children {
            workspace.preferences = self.root.preferences.clone();
        }
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    left == right
        || left
            .canonicalize()
            .ok()
            .zip(right.canonicalize().ok())
            .is_some_and(|(left, right)| left == right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::preferences::Preferences;

    struct Fixture {
        directory: std::path::PathBuf,
        copy: TutorialCopy,
        host: ProjectWindows,
    }

    impl Fixture {
        fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("scribbler-tutorial-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&directory).unwrap();
            let path = directory.join("Interactive Tutorial.scbr");
            let project = tutorial_project().unwrap();
            project.write_new_verified(&path).unwrap();
            let copy = TutorialCopy {
                path,
                project: project.id,
            };
            let mut root = Workspace::blank();
            root.startup = true;
            root.preferences_path = Some(directory.join("preferences.json"));
            root.preferences.tutorial_copy = Some(copy.clone());
            root.persist_preferences();
            let host = ProjectWindows::new(root);
            Self {
                directory,
                copy,
                host,
            }
        }

        fn open(&mut self, ctx: &egui::Context) {
            self.host
                .tutorial_action(ViewportId::ROOT, TutorialAction::Open, ctx);
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn tutorial_reopens_the_same_editable_copy_across_launches() {
        let mut fixture = Fixture::new();
        let ctx = egui::Context::default();
        fixture.open(&ctx);
        assert_eq!(fixture.host.root.project.id, fixture.copy.project);
        let lesson = fixture.host.root.selected.unwrap();
        let original = fixture.host.root.project.get(lesson).unwrap();
        assert_eq!(original.title, "Start here");
        assert!(!original.text.is_empty());
        fixture.host.root.project.get_mut(lesson).unwrap().text = "My practice edits".into();
        fixture.host.root.edited();
        assert!(fixture.host.root.manual_save(false));
        let mut root = Workspace::blank();
        root.startup = true;
        root.preferences_path = fixture.host.root.preferences_path.clone();
        root.preferences = Preferences::read(root.preferences_path.as_ref().unwrap()).unwrap();
        fixture.host = ProjectWindows::new(root);
        fixture.open(&ctx);
        assert_eq!(fixture.host.root.project.id, fixture.copy.project);
        assert_eq!(
            fixture.host.root.project.get(lesson).unwrap().text,
            "My practice edits"
        );
    }

    #[test]
    fn tutorial_reset_cancel_preserves_dirty_copy_then_save_precedes_trash() {
        let mut fixture = Fixture::new();
        let ctx = egui::Context::default();
        fixture.open(&ctx);
        let lesson = fixture.host.root.selected.unwrap();
        fixture.host.root.project.get_mut(lesson).unwrap().text = "Pending edit".into();
        fixture.host.root.edited();
        fixture.host.complete_tutorial_reset(
            fixture.copy.clone(),
            ResetDecision::Cancel,
            &ctx,
            |_| panic!("cancel must not touch Trash"),
        );
        assert!(fixture.host.root.dirty());
        assert!(fixture.copy.path.exists());

        let moved = fixture.directory.join("In Trash.scbr");
        fixture.host.complete_tutorial_reset(
            fixture.copy.clone(),
            ResetDecision::Save,
            &ctx,
            |path| {
                let saved = Project::read(path).unwrap();
                assert_eq!(saved.get(lesson).unwrap().text, "Pending edit");
                std::fs::rename(path, &moved)
            },
        );
        assert!(fixture.host.root.startup);
        assert!(fixture.host.root.path.is_none());
        assert!(!fixture.copy.path.exists());
        assert!(moved.exists());
        assert!(fixture.host.root.preferences.tutorial_copy.is_none());
        assert!(matches!(
            fixture.host.tutorial_reset,
            Some(Reset::OfferFreshCopy)
        ));
    }

    #[test]
    fn tutorial_reset_refuses_replaced_project_and_reports_failed_trash() {
        let mut fixture = Fixture::new();
        let ctx = egui::Context::default();
        fixture.open(&ctx);
        let original = Project::read(&fixture.copy.path).unwrap();
        let replacement = Project::new("Unrelated Project");
        replacement.write(&fixture.copy.path).unwrap();
        fixture.host.complete_tutorial_reset(
            fixture.copy.clone(),
            ResetDecision::Discard,
            &ctx,
            |_| panic!("replacement must not reach Trash"),
        );
        assert_eq!(Project::read(&fixture.copy.path).unwrap(), replacement);
        assert_eq!(fixture.host.root.project.id, original.id);

        original.write(&fixture.copy.path).unwrap();
        fixture.host.complete_tutorial_reset(
            fixture.copy.clone(),
            ResetDecision::Discard,
            &ctx,
            |_| Err(std::io::Error::other("Permission denied")),
        );
        assert!(fixture.host.root.path.is_none());
        assert!(fixture.copy.path.exists());
        assert_eq!(
            fixture.host.root.preferences.tutorial_copy.as_ref(),
            Some(&fixture.copy)
        );
        assert!(
            fixture
                .host
                .root
                .problem
                .as_deref()
                .unwrap()
                .contains("to Trash")
        );
    }
}
