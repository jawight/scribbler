use super::*;
use crate::{CrossProjectBinderTarget, Workspace};
use scribbler::{
    preferences::Preferences,
    project::{Item, Kind, Project},
};
use std::{fs, path::PathBuf};

enum Surface {
    DraftWarning,
    ProjectReplace,
    Preferences,
    Dialogs,
}

struct Profile {
    directory: PathBuf,
    workspace: Workspace,
    context: egui::Context,
    output: egui::FullOutput,
    surface: Surface,
    time: f64,
}

impl Profile {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("scribbler-warnings-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let mut workspace = Workspace::blank();
        workspace.preferences_path = Some(directory.join("preferences.json"));
        let context = egui::Context::default();
        context.global_style_mut(|style| style.animation_time = 0.0);
        Self {
            directory,
            workspace,
            context,
            output: Default::default(),
            surface: Surface::DraftWarning,
            time: 0.0,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 0.05;
        self.output = self.context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1500.0, 900.0),
                )),
                events,
                time: Some(self.time),
                ..Default::default()
            },
            |ui| match self.surface {
                Surface::DraftWarning => self.workspace.draft_media_warning_dialog(ui.ctx()),
                Surface::ProjectReplace => self.workspace.project_replace_dialog(ui.ctx()),
                Surface::Preferences => self.workspace.preferences_dialog(ui.ctx()),
                Surface::Dialogs => self.workspace.dialogs(ui.ctx()),
            },
        );
    }

    fn show(&mut self, surface: Surface) {
        self.surface = surface;
        self.frame(Vec::new());
        self.frame(Vec::new());
    }

    fn position(&self, label: &str) -> Option<egui::Pos2> {
        self.output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
    }

    fn click(&mut self, label: &str) {
        let pos = self
            .position(label)
            .unwrap_or_else(|| panic!("missing {label:?}"));
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        self.frame(Vec::new());
    }

    fn reopened(&self) -> Preferences {
        Preferences::read(&self.directory.join("preferences.json")).unwrap()
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

#[test]
fn gws_01_reset_restores_draft_media_and_project_replace_warnings() {
    let mut app = Profile::new();
    let draft = app.workspace.project.items[0].id;
    let mut target = Item::new("Draft target", Kind::Text);
    target.children.push(Item::new("Child", Kind::Text));
    let target_id = target.id;
    assert!(app.workspace.project.insert(target, draft, None));
    let mut source = Project::new("Research source");
    let mut media = Item::new("Linked PDF", Kind::Text);
    media.external_media_requires_relink = true;
    let media_id = media.id;
    source.items[1].children.push(media);
    let original = app.workspace.project.clone();
    let trigger_draft = |workspace: &mut Workspace| {
        assert!(!workspace.copy_cross_project_binder_drop(
            &source,
            &[media_id],
            CrossProjectBinderTarget::Into(target_id),
        ));
        assert_eq!(workspace.project, original);
    };

    trigger_draft(&mut app.workspace);
    assert_eq!(app.workspace.draft_media_warning, Some(false));
    app.show(Surface::DraftWarning);
    app.click("Don't show again");
    app.click("OK");
    trigger_draft(&mut app.workspace);
    assert!(app.workspace.draft_media_warning.is_none());

    app.workspace.search.replacement.open = true;
    app.workspace.search.replacement.query = "needle".into();
    app.show(Surface::ProjectReplace);
    app.click("Replace…");
    assert!(app.workspace.search.replacement.confirm);
    app.frame(Vec::new());
    assert!(app.position("Replace Across Documents?").is_some());
    app.click("Skip this warning in the future");
    app.click("Cancel");
    app.click("Replace…");
    assert!(app.workspace.search.replacement.running.take().is_some());
    let before = app.reopened();
    assert!(before.project_replace.skip_warning);
    assert!(before.suppress_draft_media_warning);

    app.workspace.show_preferences = true;
    app.show(Surface::Preferences);
    app.click("Show internal error alerts");
    if app.position("Reset All Warnings").is_none() {
        let pos = app.position("Page View").unwrap();
        app.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta: egui::vec2(0.0, 700.0),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        app.frame(Vec::new());
    }
    app.click("Reset All Warnings");
    let after = app.reopened();
    assert!(!after.project_replace.skip_warning);
    assert!(!after.suppress_draft_media_warning);
    assert!(after.show_internal_error_alerts);
    assert!(!app.workspace.diagnostics.enabled_at_launch);

    trigger_draft(&mut app.workspace);
    app.show(Surface::DraftWarning);
    assert!(app.position("Don't show again").is_some());
    app.click("OK");
    app.workspace.search.replacement.open = true;
    app.show(Surface::ProjectReplace);
    app.click("Replace…");
    assert!(app.workspace.search.replacement.confirm);
    app.frame(Vec::new());
    assert!(app.position("Replace Across Documents?").is_some());
    assert_eq!(app.workspace.project, original);
}

#[test]
fn internal_alerts_apply_after_restart_and_save_failure_preserves_pending_edits() {
    let mut app = Profile::new();
    app.workspace.show_preferences = true;
    app.show(Surface::Preferences);
    app.click("Show internal error alerts");
    assert!(app.reopened().show_internal_error_alerts);
    assert!(!app.workspace.diagnostics.enabled_at_launch);
    app.workspace
        .report_project_save_failure(scribbler::project::ProjectError::Invalid("test"));
    app.show(Surface::Dialogs);
    assert!(app.position("Copy Diagnostic Details").is_none());
    app.click("OK");

    let mut reopened = Workspace::blank();
    reopened.preferences_path = app.workspace.preferences_path.clone();
    reopened.restore_preferences_and_session(true);
    app.workspace = reopened;
    assert!(app.workspace.diagnostics.enabled_at_launch);
    let path = app.directory.join("Draft.scbr");
    assert!(app.workspace.save_project_at(path.clone(), false, false));
    let before = fs::read(&path).unwrap();
    let mut duplicate = app.workspace.project.items[0].children[0].clone();
    duplicate.text = "Unsaved context".into();
    app.workspace.project.items[0].children.push(duplicate);
    app.workspace.edited();
    let candidate = app.workspace.project.clone();
    assert!(!app.workspace.save_project_at(path.clone(), false, false));
    app.show(Surface::Dialogs);
    assert!(app.position("Copy Diagnostic Details").is_some());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(app.workspace.project, candidate);
    assert!(app.workspace.dirty());
    app.click("Continue");
    assert!(app.workspace.problem.is_none());
    assert!(app.workspace.dirty());

    app.workspace.report_project_save_failure(
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, "fixture").into(),
    );
    app.show(Surface::Dialogs);
    assert!(app.position("Copy Diagnostic Details").is_none());
    assert!(app.position("OK").is_some());
}
