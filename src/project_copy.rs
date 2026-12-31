use std::path::{Path, PathBuf};

use eframe::egui;
use scribbler::project::{Item, Kind, Project};
use uuid::Uuid;

use crate::{PROJECT_EXTENSION, Workspace};

pub(super) struct ProjectCopy {
    source: Vec<Uuid>,
    path: PathBuf,
    destination: Project,
    parent: Option<Uuid>,
}

impl ProjectCopy {
    fn open(source: Vec<Uuid>, path: &Path, current: Option<&Path>) -> Result<Self, String> {
        let path = path.canonicalize().map_err(|err| err.to_string())?;
        if current.and_then(|path| path.canonicalize().ok()).as_ref() == Some(&path) {
            return Err("Choose a different project.".into());
        }
        let destination = Project::read(&path).map_err(|err| err.to_string())?;
        Ok(Self {
            source,
            path,
            destination,
            parent: None,
        })
    }

    fn save(self, source: &Project, parent: Uuid) -> Result<String, String> {
        let mut destination = Project::read(&self.path).map_err(|err| err.to_string())?;
        if destination != self.destination {
            return Err("The destination changed. Reopen it in Copy to Project.".into());
        }
        destination
            .copy_from_project(source, &self.source, parent, None)
            .ok_or("A selected item or the destination is unavailable.")?;
        destination
            .write(&self.path)
            .map_err(|err| err.to_string())?;
        Ok(destination.title)
    }
}

impl Workspace {
    fn project_copy_sources(&self) -> Vec<Uuid> {
        let selected = if self.binder_selection.is_empty() {
            self.selected.as_slice()
        } else {
            &self.binder_selection
        };
        selected
            .iter()
            .copied()
            .filter(|id| {
                self.project
                    .get(*id)
                    .is_some_and(|item| matches!(item.kind, Kind::Folder | Kind::Text))
            })
            .collect()
    }

    fn finish_project_copy(&mut self, copy: ProjectCopy, parent: Uuid) {
        let path = copy.path.clone();
        match copy.save(&self.project, parent) {
            Ok(title) => {
                self.last_project_copy = Some((path, parent));
                self.status = format!("Copied to {title}.");
            }
            Err(err) => self.problem = Some(format!("Could not copy the selection. {err}")),
        }
    }

    pub(super) fn repeat_project_copy(&mut self) {
        let source = self.project_copy_sources();
        let Some((path, parent)) = self
            .last_project_copy
            .as_ref()
            .filter(|_| !source.is_empty())
        else {
            return;
        };
        let parent = *parent;
        match ProjectCopy::open(source, path, self.path.as_deref()) {
            Ok(copy) => self.finish_project_copy(copy, parent),
            Err(err) => self.problem = Some(format!("Could not open the destination. {err}")),
        }
    }

    pub(super) fn project_copy_menu(&mut self, ui: &mut egui::Ui) {
        let source = self.project_copy_sources();
        let has_source = !source.is_empty();
        if ui
            .add_enabled(has_source, egui::Button::new("Copy to Project…"))
            .clicked()
        {
            ui.close();
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Scribbler project", &[PROJECT_EXTENSION])
                .pick_file()
            {
                match ProjectCopy::open(source, &path, self.path.as_deref()) {
                    Ok(copy) => self.project_copy = Some(copy),
                    Err(err) => {
                        self.problem = Some(format!("Could not open the destination. {err}"))
                    }
                }
            }
        }
        if ui
            .add_enabled(
                has_source && self.last_project_copy.is_some(),
                egui::Button::new("Copy to Last Destination"),
            )
            .clicked()
        {
            ui.close();
            self.repeat_project_copy();
        }
    }

    pub(super) fn project_copy_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut copy) = self.project_copy.take() else {
            return;
        };
        let mut open = true;
        let mut cancel = false;
        let mut apply = false;
        egui::Window::new("Copy to Project")
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(&copy.destination.title);
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .show(ui, |ui| {
                        destination_rows(ui, &copy.destination.items, &mut copy.parent);
                    });
                ui.horizontal(|ui| {
                    apply = ui
                        .add_enabled(copy.parent.is_some(), egui::Button::new("Copy"))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if apply && let Some(parent) = copy.parent {
            self.finish_project_copy(copy, parent);
        } else if open && !cancel {
            self.project_copy = Some(copy);
        }
    }
}

fn destination_rows(ui: &mut egui::Ui, items: &[Item], selection: &mut Option<Uuid>) {
    for item in items.iter().filter(|item| item.kind != Kind::Trash) {
        ui.push_id(item.id, |ui| {
            if ui
                .selectable_label(*selection == Some(item.id), &item.title)
                .clicked()
            {
                *selection = Some(item.id);
            }
            if !item.children.is_empty() {
                ui.indent("children", |ui| {
                    destination_rows(ui, &item.children, selection)
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn copy_saves_to_chosen_parent_and_rejects_a_changed_destination() {
        let dir = std::env::temp_dir().join(format!("scribbler-project-copy-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let source_path = dir.join("source.scbr");
        let destination_path = dir.join("destination.scbr");
        let mut source = Project::new("Source");
        let mut destination = Project::new("Destination");
        let source_id = source.items[0].children[0].id;
        let parent = destination.items[1].id;
        source.write(&source_path).unwrap();
        destination.write(&destination_path).unwrap();
        let source_bytes = fs::read(&source_path).unwrap();
        source.get_mut(source_id).unwrap().text = "Current editor text".into();

        assert!(ProjectCopy::open(vec![source_id], &source_path, Some(&source_path)).is_err());
        let stale =
            ProjectCopy::open(vec![source_id], &destination_path, Some(&source_path)).unwrap();
        destination.title = "Updated destination".into();
        destination.write(&destination_path).unwrap();
        assert!(stale.save(&source, parent).is_err());
        assert_eq!(Project::read(&destination_path).unwrap(), destination);

        let mut workspace = Workspace::blank();
        workspace.path = Some(source_path.clone());
        workspace.project = source;
        workspace.selected = Some(source_id);
        workspace.repeat_project_copy();
        assert!(workspace.last_project_copy.is_none());

        let copy =
            ProjectCopy::open(vec![source_id], &destination_path, Some(&source_path)).unwrap();
        workspace.finish_project_copy(copy, parent);
        assert_eq!(
            workspace.last_project_copy.as_ref().map(|(_, id)| *id),
            Some(parent)
        );
        let other = workspace
            .project
            .add_relative(Item::new("Second item", Kind::Text), Some(source_id))
            .unwrap();
        workspace.binder_selection = vec![other, source_id];
        workspace.repeat_project_copy();
        assert!(workspace.problem.is_none());
        let reopened = Project::read(&destination_path).unwrap();
        let copies = &reopened.get(parent).unwrap().children;
        assert_eq!(copies.len(), 3);
        assert_eq!(copies[2].title, "Second item");
        assert_ne!(copies[2].id, other);
        assert_ne!(copies[0].id, copies[1].id);
        assert!(
            copies[..2]
                .iter()
                .all(|item| item.id != source_id && item.text == "Current editor text")
        );
        assert_eq!(fs::read(&source_path).unwrap(), source_bytes);
        fs::remove_dir_all(dir).unwrap();
    }
}
