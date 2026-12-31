use crate::{Workspace, confirm_file_replacement, ui_language::tr};
use eframe::egui;
use scribbler::compile::{CommentExportOptions, write_comments_and_annotations};
use std::{io, path::Path, path::PathBuf};
use uuid::Uuid;

pub(super) const LABEL: &str = "Comments & Annotations…";

pub(super) struct Prompt {
    selected: Vec<Uuid>,
    selected_only: bool,
    options: CommentExportOptions,
}

impl Workspace {
    fn comment_export_selection(&self, ctx: &egui::Context) -> Vec<Uuid> {
        if let Some(copyholder) = self.copyholders.menu_navigation_focus(ctx) {
            return self
                .copyholders
                .navigation_item(copyholder)
                .into_iter()
                .collect();
        }
        let second = self.active_secondary && self.secondary.is_some();
        if self.opml_focused_editor == Some(second) || !self.binder_visible {
            return self.group_navigation_selection(second).unwrap_or_else(|| {
                self.scrivenings_sessions[usize::from(second)]
                    .current
                    .or_else(|| self.pane_location(second).map(|location| location.primary))
                    .into_iter()
                    .collect()
            });
        }
        self.sidebar_navigation_selection()
    }

    pub(super) fn start_comment_export(&mut self, ctx: &egui::Context) {
        self.comment_export = Some(Prompt {
            selected: self.comment_export_selection(ctx),
            selected_only: self.preferences.comment_export_selected_only,
            options: CommentExportOptions {
                include_titles: self.preferences.comment_export_include_titles,
                include_source_links: false,
            },
        });
    }

    pub(super) fn comment_export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut prompt) = self.comment_export.take() else {
            return;
        };
        let mut export = false;
        let mut cancel = false;
        let dialog =
            egui::Modal::new(egui::Id::new("export comments and annotations")).show(ctx, |ui| {
                ui.heading("Export Comments & Annotations");
                ui.checkbox(&mut prompt.selected_only, "Selected documents only");
                ui.checkbox(&mut prompt.options.include_titles, "Include titles");
                ui.checkbox(
                    &mut prompt.options.include_source_links,
                    "Insert links back to source documents",
                );
                ui.horizontal(|ui| {
                    cancel = ui.button(tr("Cancel")).clicked();
                    export = ui.button(tr("Save…")).clicked();
                });
            });
        if cancel || dialog.should_close() {
            return;
        }
        if export {
            let chosen = rfd::FileDialog::new()
                .set_title("Export Comments & Annotations")
                .set_file_name("Untitled.rtf")
                .add_filter("Rich Text Format", &["rtf"])
                .save_file();
            if chosen.is_none() {
                return;
            }
            match export_destination(chosen, confirm_file_replacement) {
                Ok(Some(destination)) => {
                    self.save_comment_export(&prompt, &destination);
                    return;
                }
                Ok(None) => {}
                Err(error) => {
                    self.problem = Some(format!(
                        "Could not export comments and annotations. {error}"
                    ));
                    return;
                }
            }
        }
        self.comment_export = Some(prompt);
    }

    fn save_comment_export(&mut self, prompt: &Prompt, destination: &Path) {
        if self.preferences.comment_export_selected_only != prompt.selected_only
            || self.preferences.comment_export_include_titles != prompt.options.include_titles
        {
            self.preferences.comment_export_selected_only = prompt.selected_only;
            self.preferences.comment_export_include_titles = prompt.options.include_titles;
            self.persist_preferences();
        }
        let selection = prompt.selected_only.then_some(prompt.selected.as_slice());
        match write_comments_and_annotations(
            &self.project,
            selection,
            prompt.options,
            self.path.as_deref(),
            destination,
        ) {
            Ok(true) => {}
            Ok(false) => {
                self.problem = Some(
                    if prompt.selected_only {
                        "No comments or annotations were found in the selected documents to export."
                    } else {
                        "No comments or annotations were found in the project to export."
                    }
                    .into(),
                );
            }
            Err(error) => {
                self.problem = Some(format!(
                    "Could not export comments and annotations. {error}"
                ));
            }
        }
    }
}

fn export_destination(
    chosen: Option<PathBuf>,
    confirm: impl FnOnce(&Path) -> bool,
) -> io::Result<Option<PathBuf>> {
    let Some(path) = chosen else {
        return Ok(None);
    };
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rtf"))
    {
        return Ok(Some(path));
    }
    let destination = path.with_extension("rtf");
    match std::fs::symlink_metadata(&destination) {
        Ok(_) if !confirm(&destination) => Ok(None),
        Ok(_) => Ok(Some(destination)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Some(destination)),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_group_navigation::View;
    use scribbler::project::{Item, Kind};

    #[test]
    fn eca_02_prompt_resolves_binder_editor_and_group_focus() {
        let mut workspace = Workspace::blank();
        let binder = workspace.selected.unwrap();
        let mut folder = Item::new("Folder", Kind::Folder);
        let first = Item::new("First", Kind::Text);
        let second = Item::new("Second", Kind::Text);
        let (folder_id, first_id, second_id) = (folder.id, first.id, second.id);
        folder.children.extend([first, second]);
        workspace.project.items[1].children.push(folder);
        let ctx = egui::Context::default();

        workspace.start_comment_export(&ctx);
        let prompt = workspace.comment_export.take().unwrap();
        assert_eq!(prompt.selected, [binder]);
        assert!(!prompt.selected_only);
        assert_eq!(prompt.options, CommentExportOptions::default());

        workspace.open_in_pane(Some(folder_id), false);
        for view in [View::Corkboard, View::Outline] {
            workspace.set_preferred_group_view(false, view);
            workspace
                .board
                .select_duplicates(folder_id, false, vec![second_id]);
            workspace.opml_focused_editor = Some(false);
            workspace.start_comment_export(&ctx);
            assert_eq!(
                workspace.comment_export.take().unwrap().selected,
                [second_id]
            );
        }

        workspace.open_in_pane(Some(first_id), false);
        workspace.opml_focused_editor = Some(false);
        workspace.start_comment_export(&ctx);
        assert_eq!(
            workspace.comment_export.take().unwrap().selected,
            [first_id]
        );
    }
}
