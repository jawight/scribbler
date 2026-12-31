use crate::ui_language::tr;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use eframe::egui::{self, Key, Modifiers, Ui};
use scribbler::project::{Item, Kind, Project};
use uuid::Uuid;

use super::Workspace;

const COOLDOWN: Duration = Duration::from_secs(1);
const NOTICE_DURATION: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Capture {
    prompt: Option<TitlePrompt>,
    failed: bool,
    success: Option<Instant>,
}

struct TitlePrompt {
    targets: Vec<Uuid>,
    title: String,
    focus: bool,
    cooldown: bool,
}

impl Capture {
    pub(super) fn menu(
        &mut self,
        ui: &mut Ui,
        workspace: &mut Workspace,
        targets: &[Uuid],
        titled: bool,
        cooldown: bool,
    ) {
        let now = Instant::now();
        let enabled = targets
            .iter()
            .any(|&id| workspace.can_capture_snapshot(id, now, cooldown));
        let capture =
            egui::Button::new(tr("Take Snapshot")).shortcut_text(if titled { "⌘5" } else { "" });
        if ui.add_enabled(enabled, capture).clicked() {
            self.take(ui.ctx(), workspace, targets, "", cooldown);
            ui.close();
        }
        if titled
            && ui
                .add_enabled(enabled, egui::Button::new(tr("Take Snapshot with Title…")))
                .clicked()
        {
            self.request_title(targets, cooldown);
            ui.close();
        }
    }

    fn request_title(&mut self, targets: &[Uuid], cooldown: bool) {
        self.prompt = Some(TitlePrompt {
            targets: targets.to_vec(),
            title: String::new(),
            focus: true,
            cooldown,
        });
    }

    pub(super) fn shortcut(
        &mut self,
        ctx: &egui::Context,
        workspace: &mut Workspace,
        targets: &[Uuid],
        cooldown: bool,
    ) {
        if ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Num5))
            && self.prompt.is_none()
            && !self.failed
        {
            self.take(ctx, workspace, targets, "", cooldown);
        }
    }

    pub(super) fn draw_feedback(&mut self, ctx: &egui::Context, workspace: &mut Workspace) {
        if let Some(mut prompt) = self.prompt.take() {
            let modal = egui::Modal::new(egui::Id::new("snapshot title")).show(ctx, |ui| {
                ui.heading(tr("Take Snapshot with Title"));
                ui.label(tr("Snapshot title"));
                let field = ui.text_edit_singleline(&mut prompt.title);
                if std::mem::take(&mut prompt.focus) {
                    field.request_focus();
                }
                let enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    let cancel = ui.button(tr("Cancel")).clicked();
                    let accept = ui.button(tr("Take Snapshot")).clicked() || enter;
                    (accept, cancel)
                })
                .inner
            });
            let (accept, cancel) = modal.inner;
            if accept {
                self.take(
                    ctx,
                    workspace,
                    &prompt.targets,
                    &prompt.title,
                    prompt.cooldown,
                );
            } else if !cancel && !modal.should_close() {
                self.prompt = Some(prompt);
            }
        }
        if self.failed {
            let modal = egui::Modal::new(egui::Id::new("snapshot write failure")).show(ctx, |ui| {
                ui.heading(tr("Snapshot failed."));
                ui.label(tr("The snapshot failed to write to disk."));
                ui.button("OK").clicked()
            });
            if modal.inner || modal.should_close() {
                self.failed = false;
            }
        }
        if let Some(started) = self.success {
            if let Some(remaining) = NOTICE_DURATION.checked_sub(started.elapsed()) {
                egui::Area::new(egui::Id::new("snapshot saved"))
                    .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0))
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(tr("Snapshot taken.")));
                    });
                ctx.request_repaint_after(remaining);
            } else {
                self.success = None;
            }
        }
    }

    fn take(
        &mut self,
        ctx: &egui::Context,
        workspace: &mut Workspace,
        targets: &[Uuid],
        title: &str,
        cooldown: bool,
    ) {
        match workspace.capture_snapshots(targets, title, Instant::now(), cooldown) {
            Ok(true) => {
                if workspace.preferences.snapshot_notifications {
                    self.success = Some(Instant::now());
                }
                if workspace.preferences.snapshot_sound {
                    play_shutter();
                }
                ctx.request_repaint();
                ctx.request_repaint_after(COOLDOWN);
                ctx.request_repaint_of(ctx.parent_viewport_id());
            }
            Ok(false) => {}
            Err(_) => self.failed = true,
        }
    }
}

pub(super) fn text_item(item: &Item) -> bool {
    matches!(item.kind, Kind::Text | Kind::Folder) && !item.has_linked_media()
}

fn title_for(project: &Project, item: &Item, title: &str) -> String {
    if !title.is_empty() {
        return title.to_owned();
    }
    if project.metadata.status_field_name == "Status"
        && let Some(status) = project
            .metadata
            .status_name(item)
            .filter(|name| !name.is_empty())
    {
        return format!("Untitled ({status})");
    }
    "Untitled Snapshot".to_owned()
}

#[derive(Default)]
pub(super) struct Cooldowns(HashMap<Uuid, Instant>);

impl Workspace {
    pub(super) fn document_snapshot_targets(&self) -> Vec<Uuid> {
        if self.focus.is_none() && self.binder_visible && self.opml_focused_editor.is_none() {
            return self.binder_snapshot_selection();
        }
        let secondary = self.opml_focused_editor.unwrap_or(self.active_secondary);
        let pane = usize::from(secondary);
        let selected = if secondary {
            self.secondary
        } else {
            self.selected
        };
        let current = self.continuous[pane]
            .then_some(self.scrivenings_sessions[pane].current)
            .flatten();
        current.or(selected).into_iter().collect()
    }

    pub(super) fn binder_snapshot_selection(&self) -> Vec<Uuid> {
        if let Some(id) = self.binder_reveal_selection {
            vec![id]
        } else if !self.detached_binder_selection.is_empty() {
            self.detached_binder_selection.clone()
        } else if !self.binder_selection.is_empty() {
            self.binder_selection.clone()
        } else {
            self.selected.into_iter().collect()
        }
    }

    fn can_capture_snapshot(&self, id: Uuid, now: Instant, cooldown: bool) -> bool {
        self.project
            .get(id)
            .is_some_and(|item| text_item(item) && !item.text.is_empty())
            && (!cooldown
                || self
                    .snapshot_cooldowns
                    .0
                    .get(&id)
                    .is_none_or(|last| now.duration_since(*last) >= COOLDOWN))
    }

    fn capture_snapshots(
        &mut self,
        targets: &[Uuid],
        title: &str,
        now: Instant,
        cooldown: bool,
    ) -> Result<bool, scribbler::project::ProjectError> {
        let mut seen = std::collections::HashSet::new();
        let versions: Vec<_> = targets
            .iter()
            .copied()
            .filter(|&id| seen.insert(id) && self.can_capture_snapshot(id, now, cooldown))
            .filter_map(|id| {
                let item = self.project.get(id)?;
                Some((id, item.snapshot(title_for(&self.project, item, title))))
            })
            .collect();
        if versions.is_empty() {
            return Ok(false);
        }
        if let Some(path) = &self.path {
            // Publish histories together. Keep live edits on their usual save
            // schedule when every target already exists in the saved project.
            let mut candidate = if versions.iter().all(|(id, _)| self.saved.get(*id).is_some()) {
                self.saved.clone()
            } else {
                self.project.clone()
            };
            for (id, snapshot) in &versions {
                candidate
                    .get_mut(*id)
                    .unwrap()
                    .text_snapshots
                    .push(snapshot.clone());
            }
            candidate.write_if_unchanged(path, &self.saved)?;
            self.saved = candidate;
        } else {
            self.edited();
        }
        self.snapshot_cooldowns
            .0
            .retain(|_, last| now.duration_since(*last) < COOLDOWN);
        for (id, snapshot) in versions {
            self.project
                .get_mut(id)
                .unwrap()
                .text_snapshots
                .push(snapshot);
            self.snapshot_cooldowns.0.insert(id, now);
        }
        self.snapshots_manager.refresh_open(&self.project);
        Ok(true)
    }
}

fn play_shutter() {
    #[cfg(target_os = "macos")]
    std::thread::spawn(|| {
        let _ = std::process::Command::new("/usr/bin/afplay")
            .arg("/System/Library/Components/CoreAudio.component/Contents/SharedSupport/SystemSounds/system/Shutter.aif")
            .status();
    });
}

#[cfg(test)]
mod document_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::rich_text::{AnnotationKind, FormatChange, RichText};

    pub(super) struct TestDirectory(pub(super) std::path::PathBuf);

    impl TestDirectory {
        pub(super) fn new() -> Self {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!(".snapshot-test-{}", Uuid::new_v4()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixture() -> (Workspace, Uuid, Uuid) {
        let mut workspace = Workspace::blank();
        let mut a = Item::new("A", Kind::Text);
        let mut b = Item::new("B", Kind::Text);
        a.text = "Other document".into();
        b.text = "Saved body".into();
        let (a_id, b_id) = (a.id, b.id);
        workspace.project.items[0].children.extend([a, b]);
        workspace.selected = Some(a_id);
        workspace.preferences.snapshot_on_save = false;
        workspace.preferences.snapshot_sound = false;
        workspace.preferences.snapshot_notifications = false;
        (workspace, a_id, b_id)
    }

    #[test]
    fn qrs_t01_live_body_persists_in_history_independently_of_manual_save() {
        let (mut workspace, a, b) = fixture();
        let dir = TestDirectory::new();
        let path = dir.0.join("Snapshot.scribbler");
        assert!(workspace.save_project_at(path.clone(), false, false));
        assert!(workspace.reference_panels.open(&workspace.project, &[b]));
        let inspector_before = workspace.inspector;
        let when_captured = "First paragraph\n\nSecond paragraph";
        workspace.project.get_mut(b).unwrap().text = when_captured.into();
        workspace.edited();

        let ctx = egui::Context::default();
        let mut capture = Capture::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            capture.take(ui.ctx(), &mut workspace, &[b], "", true)
        });
        assert!(!capture.failed);
        assert_eq!(workspace.selected, Some(a));
        assert_eq!(workspace.inspector, inspector_before);
        assert!(workspace.dirty());
        let on_disk = Project::read(&path).unwrap();
        assert_eq!(on_disk.get(b).unwrap().text, "Saved body");
        assert_eq!(
            on_disk.get(b).unwrap().text_snapshots[0].text,
            when_captured
        );

        workspace.project.get_mut(b).unwrap().text = "Later revision".into();
        workspace.edited();
        assert!(workspace.save_project_at(path.clone(), false, false));
        let reopened = Project::read(path).unwrap();
        let b = reopened.get(b).unwrap();
        assert_eq!(b.text, "Later revision");
        assert_eq!(b.text_snapshots.len(), 1);
        assert_eq!(b.text_snapshots[0].text, when_captured);
        assert!(b.text_snapshots[0].captured_at_unix.is_some());
        assert!(reopened.get(a).unwrap().text_snapshots.is_empty());
    }

    #[test]
    fn qrs_t02_shortcut_and_title_sheet_use_invocation_target() {
        let (mut workspace, a, b) = fixture();
        let ctx = egui::Context::default();
        let mut capture = Capture::default();
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let input = |events, modifiers| egui::RawInput {
            events,
            modifiers,
            ..Default::default()
        };
        let _ = ctx.run_ui(
            input(vec![key(Key::Num5, Modifiers::COMMAND)], Modifiers::COMMAND),
            |ui| {
                capture.shortcut(ui.ctx(), &mut workspace, &[b], true);
            },
        );
        assert_eq!(
            workspace.project.get(b).unwrap().text_snapshots[0].title,
            "Untitled Snapshot"
        );

        workspace.snapshot_cooldowns = Default::default();
        capture.prompt = Some(TitlePrompt {
            targets: vec![b],
            title: "  working title  ".into(),
            focus: true,
            cooldown: true,
        });
        let _ = ctx.run_ui(Default::default(), |ui| {
            capture.draw_feedback(ui.ctx(), &mut workspace)
        });
        let _ = ctx.run_ui(
            input(vec![key(Key::Enter, Modifiers::NONE)], Modifiers::NONE),
            |ui| {
                capture.draw_feedback(ui.ctx(), &mut workspace);
            },
        );
        assert_eq!(
            workspace.project.get(b).unwrap().text_snapshots[1].title,
            "  working title  "
        );
        assert!(capture.prompt.is_none());

        workspace.snapshot_cooldowns = Default::default();
        capture.prompt = Some(TitlePrompt {
            targets: vec![b],
            title: "Cancelled".into(),
            focus: true,
            cooldown: true,
        });
        let _ = ctx.run_ui(Default::default(), |ui| {
            capture.draw_feedback(ui.ctx(), &mut workspace)
        });
        let _ = ctx.run_ui(
            input(vec![key(Key::Escape, Modifiers::NONE)], Modifiers::NONE),
            |ui| {
                capture.draw_feedback(ui.ctx(), &mut workspace);
            },
        );
        assert!(capture.prompt.is_none());
        assert_eq!(workspace.project.get(b).unwrap().text_snapshots.len(), 2);
        assert!(workspace.project.get(a).unwrap().text_snapshots.is_empty());

        let time = Instant::now();
        workspace.project.get_mut(b).unwrap().status = Some("First Draft".into());
        assert!(
            workspace
                .capture_snapshots(&[b], "", time + COOLDOWN, true)
                .unwrap()
        );
        workspace.project.metadata.status_field_name = "Stage".into();
        assert!(
            workspace
                .capture_snapshots(&[b], "", time + COOLDOWN * 2, true)
                .unwrap()
        );
        let history = &workspace.project.get(b).unwrap().text_snapshots;
        assert_eq!(history[2].title, "Untitled (First Draft)");
        assert_eq!(history[3].title, "Untitled Snapshot");
    }

    #[test]
    fn qrs_t03_eligibility_and_cooldown_apply_to_individual_items() {
        let (mut workspace, a, b) = fixture();
        workspace.project.get_mut(a).unwrap().text.clear();
        let item = workspace.project.get_mut(b).unwrap();
        item.text = " ".into();
        let mut folder = Item::new("Folder", Kind::Folder);
        let mut child = Item::new("Child", Kind::Text);
        let mut media = Item::new("Media", Kind::Text);
        child.text = "Child body".into();
        folder.text = "Folder body".into();
        media.external_media = Some("reference.pdf".into());
        media.text = "Media caption".into();
        let [folder_id, child_id, media_id] = [folder.id, child.id, media.id];
        folder.children.push(child);
        workspace.project.items[0].children.extend([folder, media]);
        let time = Instant::now();
        assert!(!workspace.can_capture_snapshot(a, time, true));
        assert!(workspace.can_capture_snapshot(b, time, true));
        assert!(!workspace.can_capture_snapshot(media_id, time, true));
        assert!(
            workspace
                .reference_panels
                .open(&workspace.project, &[folder_id])
        );
        assert!(
            workspace
                .capture_snapshots(&[folder_id], "", time, true)
                .unwrap()
        );
        assert!(
            !workspace
                .capture_snapshots(&[folder_id], "", time, true)
                .unwrap()
        );
        assert!(workspace.capture_snapshots(&[b], "", time, true).unwrap());
        assert!(
            workspace
                .capture_snapshots(&[folder_id], "", time + COOLDOWN, true)
                .unwrap()
        );
        assert_eq!(
            workspace
                .project
                .get(folder_id)
                .unwrap()
                .text_snapshots
                .len(),
            2
        );
        assert!(
            workspace
                .project
                .get(child_id)
                .unwrap()
                .text_snapshots
                .is_empty()
        );
    }

    #[test]
    fn qrs_t04_snapshot_clones_rich_body_annotations_and_honors_notice_preference() {
        let (mut workspace, _, b) = fixture();
        let item = workspace.project.get_mut(b).unwrap();
        item.text = "Searchable body text".into();
        item.notes = Some("Separate notes".into());
        item.synopsis = Some("Separate synopsis".into());
        let mut rich = RichText::default();
        assert!(rich.apply(&item.text, 0..10, FormatChange::Bold(true)));
        assert!(
            rich.add_annotation(&item.text, 0..10, AnnotationKind::Comment, "Linked comment")
                .is_some()
        );
        assert!(
            rich.add_annotation(
                &item.text,
                11..15,
                AnnotationKind::Footnote,
                "Linked footnote"
            )
            .is_some()
        );
        item.rich_text = Some(rich.clone());
        workspace.preferences.snapshot_notifications = true;
        let ctx = egui::Context::default();
        let mut capture = Capture::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            capture.take(ui.ctx(), &mut workspace, &[b], "", true);
            capture.draw_feedback(ui.ctx(), &mut workspace);
        });
        assert!(capture.success.is_some());
        workspace.snapshot_cooldowns = Default::default();
        workspace.preferences.snapshot_notifications = false;
        let mut silent_capture = Capture::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            silent_capture.take(ui.ctx(), &mut workspace, &[b], "", true)
        });
        assert!(silent_capture.success.is_none());
        for snapshot in &workspace.project.get(b).unwrap().text_snapshots {
            assert_eq!(snapshot.text, "Searchable body text");
            assert_eq!(snapshot.rich_text.as_ref(), Some(&rich));
        }
    }

    #[test]
    fn qrs_t05_write_failure_keeps_manuscript_and_can_retry() {
        let (mut workspace, _, b) = fixture();
        let dir = TestDirectory::new();
        let parent = dir.0.join("project");
        let moved = dir.0.join("moved");
        std::fs::create_dir(&parent).unwrap();
        let path = parent.join("Snapshot.scribbler");
        let item = workspace.project.get_mut(b).unwrap();
        item.text_snapshots.push(item.snapshot("Known entry"));
        assert!(workspace.save_project_at(path.clone(), false, false));
        std::fs::rename(&parent, &moved).unwrap();
        workspace.project.get_mut(b).unwrap().text = "Unsaved manuscript".into();
        workspace.edited();
        workspace.preferences.snapshot_notifications = true;

        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut capture = Capture::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            capture.take(ui.ctx(), &mut workspace, &[b], "", true);
            capture.draw_feedback(ui.ctx(), &mut workspace);
        });
        assert!(capture.failed);
        let output = ctx.run_ui(Default::default(), |ui| {
            capture.draw_feedback(ui.ctx(), &mut workspace);
        });
        let visible = |expected| {
            output.shapes.iter().any(|shape| {
                matches!(
                    &shape.shape, egui::Shape::Text(text) if text.galley.text() == expected
                )
            })
        };
        assert!(visible("Snapshot failed."));
        assert!(visible("The snapshot failed to write to disk."));
        assert!(capture.failed);
        assert!(capture.success.is_none());
        let item = workspace.project.get(b).unwrap();
        assert_eq!(item.text, "Unsaved manuscript");
        assert_eq!(item.text_snapshots.len(), 1);
        assert_eq!(std::fs::read_dir(&moved).unwrap().count(), 1);
        std::fs::rename(moved, parent).unwrap();
        let restored = Project::read(&path).unwrap();
        assert_eq!(restored.get(b).unwrap().text_snapshots.len(), 1);

        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| capture.draw_feedback(ui.ctx(), &mut workspace),
        );
        assert!(!capture.failed);
        let _ = ctx.run_ui(Default::default(), |ui| {
            capture.take(ui.ctx(), &mut workspace, &[b], "", true)
        });
        let reopened = Project::read(path).unwrap();
        let history = &reopened.get(b).unwrap().text_snapshots;
        assert_eq!(history.len(), 2);
        assert_eq!(history[1].text, "Unsaved manuscript");
    }
}
