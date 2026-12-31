use std::path::{Component, Path, PathBuf};

use eframe::egui;
use scribbler::project::SaveAsReplacement;
use uuid::Uuid;

use crate::ui_language::tr;
use crate::{PROJECT_EXTENSION, SaveMode, Workspace, is_native_project, with_extension};

pub(super) struct SaveAsDialog {
    origin: (Uuid, Option<PathBuf>),
    snapshots: bool,
    name: String,
    folder: Option<PathBuf>,
    replacement: Option<SaveAsReplacement>,
    error: Option<String>,
}

impl SaveAsDialog {
    fn destination(&self) -> Result<PathBuf, &'static str> {
        let folder = self.folder.as_ref().ok_or("Choose a destination folder.")?;
        let name = Path::new(self.name.trim());
        let mut components = name.components();
        if !matches!(components.next(), Some(Component::Normal(_)))
            || components.next().is_some()
            || name.as_os_str() != name.file_name().unwrap_or_default()
        {
            return Err("Enter a single project filename.");
        }
        let destination = with_extension(folder.join(name), PROJECT_EXTENSION);
        if !is_native_project(&destination) {
            return Err("Choose a .scbr project filename.");
        }
        Ok(destination)
    }
}

impl Workspace {
    pub(super) fn begin_save_as(&mut self) {
        self.save_as = Some(SaveAsDialog {
            origin: (self.project.id, self.path.clone()),
            snapshots: self.preferences.snapshot_on_save,
            name: format!("{}.{PROJECT_EXTENSION}", self.project.title),
            folder: self
                .path
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_owned),
            replacement: None,
            error: None,
        });
    }

    pub(super) fn save_as_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.save_as.take() else {
            return;
        };
        if dialog.origin != (self.project.id, self.path.clone()) {
            return;
        }
        if let Some(replacement) = dialog.replacement.take() {
            let path = replacement.destination().to_owned();
            let modal = egui::Modal::new(egui::Id::new("replace save as")).show(ctx, |ui| {
                ui.heading(tr("Replace Existing Project?"));
                ui.label(tr("Replace the project at {path}?").replace("{path}", &path.to_string_lossy()));
                ui.horizontal(|ui| {
                    (
                        ui.button(tr("Cancel")).clicked(),
                        ui.button(tr("Replace")).clicked(),
                    )
                })
                .inner
            });
            let (cancel, replace) = modal.inner;
            if replace {
                if self.publish_project(
                    path,
                    true,
                    SaveMode::Manual {
                        snapshots: dialog.snapshots,
                    },
                    Some(replacement),
                ) {
                    return;
                }
                dialog.error = self.problem.take();
            } else if !cancel && !modal.should_close() {
                dialog.replacement = Some(replacement);
            }
        } else {
            let modal = egui::Modal::new(egui::Id::new("save as")).show(ctx, |ui| {
                ui.heading(tr("Save As"));
                ui.text_edit_singleline(&mut dialog.name);
                if let Some(folder) = &dialog.folder {
                    ui.label(folder.display().to_string());
                }
                if ui.button(tr("Choose Folder…")).clicked() {
                    let mut picker = rfd::FileDialog::new();
                    if let Some(folder) = &dialog.folder {
                        picker = picker.set_directory(folder);
                    }
                    if let Some(folder) = picker.pick_folder() {
                        dialog.folder = Some(folder);
                    }
                }
                if let Some(error) = &dialog.error {
                    ui.label(error);
                }
                ui.horizontal(|ui| (ui.button(tr("Cancel")).clicked(), ui.button(tr("Save")).clicked()))
                    .inner
            });
            let (cancel, save) = modal.inner;
            if cancel || modal.should_close() {
                return;
            }
            if save {
                dialog.error = None;
                match dialog.destination() {
                    Ok(path) => match SaveAsReplacement::capture(&path, self.path.as_deref()) {
                        Ok(Some(replacement)) => dialog.replacement = Some(replacement),
                        Ok(None) => {
                            if self.save_project_at(path, true, dialog.snapshots) {
                                return;
                            }
                            dialog.error = self.problem.take();
                        }
                        Err(error) => dialog.error = Some(error.to_string()),
                    },
                    Err(error) => dialog.error = Some(tr(error).into()),
                }
            }
        }
        self.save_as = Some(dialog);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use scribbler::project::{Item, Kind, Project};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    #[test]
    fn save_as_dialog_cancels_and_then_replaces_the_confirmed_project() {
        let root = std::env::temp_dir().join(format!("scribbler-save-dialog-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("A.scbr");
        let destination = root.join("B.scbr");
        let mut a = Project::new("A");
        let source_item = a.items[0].children[0].id;
        a.get_mut(source_item).unwrap().text = "Original source".into();
        let only_in_source = Item::new("Only in A", Kind::Text);
        let only_in_source_id = only_in_source.id;
        a.items[0].children.push(only_in_source);
        let b = Project::new("B");
        let destination_item = b.items[0].children[0].id;
        a.write(&source).unwrap();
        b.write(&destination).unwrap();

        let mut workspace = Workspace::blank();
        workspace.load(a.clone(), source.clone());
        workspace.project.get_mut(source_item).unwrap().text = "Pending work".into();
        workspace.edited();
        workspace.begin_save_as();
        workspace.save_as.as_mut().unwrap().name = "B".into();
        workspace.edited_at = Some(Instant::now() - Duration::from_secs(300));
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    eframe::App::ui(workspace, ui, &mut frame);
                },
            )
        };
        let mut click = |workspace: &mut Workspace, label| {
            let _ = run(workspace, Vec::new());
            let output = run(workspace, Vec::new());
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label} button"));
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = run(workspace, vec![egui::Event::PointerMoved(pos)]);
            let _ = run(workspace, vec![pointer(true)]);
            let _ = run(workspace, vec![pointer(false)]);
        };
        click(&mut workspace, "Save");
        assert_eq!(
            workspace
                .save_as
                .as_ref()
                .unwrap()
                .replacement
                .as_ref()
                .unwrap()
                .destination(),
            destination
        );
        click(&mut workspace, "Cancel");
        let dialog = workspace.save_as.as_ref().unwrap();
        assert!(dialog.replacement.is_none());
        assert_eq!(dialog.name, "B");
        assert_eq!(Project::read(&source).unwrap(), a);
        assert_eq!(Project::read(&destination).unwrap(), b);

        click(&mut workspace, "Save");
        let mut changed = b.clone();
        changed.get_mut(destination_item).unwrap().text = "External edit to B".into();
        changed.write(&destination).unwrap();
        click(&mut workspace, "Replace");
        assert_eq!(workspace.path.as_ref(), Some(&source));
        assert!(workspace.dirty());
        assert!(workspace.save_as.as_ref().unwrap().error.is_some());
        assert_eq!(Project::read(&destination).unwrap(), changed);

        click(&mut workspace, "Save");
        click(&mut workspace, "Replace");
        assert_eq!(workspace.path.as_ref(), Some(&destination));
        assert!(workspace.save_as.is_none());
        assert!(!workspace.dirty());
        let copy = Project::read(&destination).unwrap();
        assert_eq!(copy.get(source_item).unwrap().text, "Pending work");
        assert!(copy.get(only_in_source_id).is_some());
        assert!(copy.get(destination_item).is_none());
        workspace.project.get_mut(source_item).unwrap().text = "Later edit".into();
        workspace.edited();
        assert!(workspace.manual_save(false));
        assert_eq!(Project::read(&source).unwrap(), a);
        assert_eq!(
            Project::read(&destination)
                .unwrap()
                .get(source_item)
                .unwrap()
                .text,
            "Later edit"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
