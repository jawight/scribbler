use crate::{Workspace, scrivenings, walk};
use eframe::egui;
use scribbler::project::{Kind, ProjectError};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) enum MergeOrigin {
    Binder,
    Group { id: Uuid, secondary: bool },
    Collection { secondary: bool },
    CollectionSidebar,
    Editor { secondary: bool },
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Separator {
    #[default]
    EmptyLine,
    SingleReturn,
    Custom,
}

#[derive(Default)]
pub(super) struct DocumentMerge {
    separator: Separator,
    custom_separator: String,
    pending: Option<Pending>,
}

struct Pending {
    selection: Vec<Uuid>,
    origin: MergeOrigin,
    separator: String,
    confirm: bool,
    suppress: bool,
}

impl Workspace {
    pub(super) fn active_merge_selection(&self) -> (Vec<Uuid>, MergeOrigin) {
        let secondary = self.active_secondary;
        if let Some(selection) = self.collection_merge_selection(secondary)
            && self.detached_binder_selection.is_empty()
        {
            return (selection, MergeOrigin::Collection { secondary });
        }
        let selection = if self.detached_binder_selection.is_empty() {
            &self.binder_selection
        } else {
            &self.detached_binder_selection
        };
        if selection.len() > 1 {
            return (self.binder_merge_order(selection), MergeOrigin::Binder);
        }
        if !self.continuous[usize::from(secondary)]
            && let Some(id) = if secondary {
                self.secondary
            } else {
                self.selected
            }
            && self
                .project
                .get(id)
                .is_some_and(|item| item.kind != Kind::Text)
        {
            let selection = self.board.merge_selection(id, secondary);
            if !selection.is_empty() {
                return (selection, MergeOrigin::Group { id, secondary });
            }
        }
        (Vec::new(), MergeOrigin::Binder)
    }

    pub(super) fn binder_merge_order(&self, selected: &[Uuid]) -> Vec<Uuid> {
        walk(&self.project.items)
            .into_iter()
            .filter_map(|item| selected.contains(&item.id).then_some(item.id))
            .collect()
    }

    pub(super) fn document_merge_button(
        &mut self,
        ui: &mut egui::Ui,
        selection: Vec<Uuid>,
        origin: MergeOrigin,
    ) {
        let enabled = self.project.can_merge_selected_documents(&selection);
        if ui
            .add_enabled(enabled, egui::Button::new("Merge"))
            .clicked()
        {
            self.request_document_merge(selection, origin);
            ui.close();
        }
    }

    pub(super) fn document_merge_menu(&mut self, ui: &mut egui::Ui) {
        let (selection, origin) = self.active_merge_selection();
        self.document_merge_button(ui, selection, origin);
        ui.menu_button("Merge Separator", |ui| {
            for (choice, title) in [
                (Separator::EmptyLine, "Empty Line"),
                (Separator::SingleReturn, "Single Return"),
                (Separator::Custom, "Custom"),
            ] {
                ui.radio_value(&mut self.document_merge.separator, choice, title);
            }
            if self.document_merge.separator == Separator::Custom {
                ui.text_edit_singleline(&mut self.document_merge.custom_separator);
            }
        });
    }

    pub(super) fn request_document_merge(&mut self, selection: Vec<Uuid>, origin: MergeOrigin) {
        if self.project.can_merge_selected_documents(&selection) {
            let separator = match self.document_merge.separator {
                Separator::EmptyLine => "\n\n".to_owned(),
                Separator::SingleReturn => "\n".to_owned(),
                Separator::Custom => format!("\n{}\n", self.document_merge.custom_separator),
            };
            self.document_merge.pending = Some(Pending {
                confirm: selection.len() >= 6 && !self.preferences.suppress_document_merge_warning,
                selection,
                origin,
                separator,
                suppress: false,
            });
        }
    }

    pub(super) fn document_merge_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut pending) = self.document_merge.pending.take() else {
            return;
        };
        if pending.confirm {
            let mut cancel = false;
            let response = egui::Modal::new(egui::Id::new("confirm document merge")).show(ctx, |ui| {
                ui.heading("Merge Documents?");
                ui.label(format!("Merge {} selected documents? Undo cannot reverse a merge. The consumed documents will move to Trash.", pending.selection.len()));
                ui.checkbox(&mut pending.suppress, "Don't show again");
                ui.horizontal(|ui| {
                    cancel = ui.button("Cancel").clicked();
                    ui.button("Merge").clicked()
                }).inner
            });
            if cancel || response.should_close() {
                return;
            }
            if !response.inner && !ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
                self.document_merge.pending = Some(pending);
                return;
            }
        }
        match self.commit_document_merge(ctx, &pending) {
            Ok(()) => {
                if pending.suppress {
                    self.preferences.suppress_document_merge_warning = true;
                    self.persist_preferences();
                }
            }
            Err(error) => self.problem = Some(format!("Could not merge documents. {error}")),
        }
    }

    fn commit_document_merge(
        &mut self,
        ctx: &egui::Context,
        merge: &Pending,
    ) -> Result<(), ProjectError> {
        let candidate = self
            .project
            .stage_selected_document_merge(&merge.selection, &merge.separator)?;
        if let Some(path) = &self.path {
            if std::fs::metadata(path)?.permissions().readonly() {
                return Err(ProjectError::Invalid("the project file is read-only"));
            }
            candidate.write_if_unchanged(path, &self.saved)?;
            self.saved = candidate.clone();
        }
        self.project = candidate;
        for &id in &merge.selection {
            self.shared_text_history.clear_document(id);
            self.rich_editor.clear_document_history(id);
            let editors = [false, true]
                .into_iter()
                .flat_map(|secondary| {
                    [
                        egui::Id::new(("body", id, secondary)),
                        scrivenings::body_id(id, secondary),
                    ]
                })
                .chain(self.reference_panels.editor_body_ids(id));
            for editor in editors {
                self.script_view.clear_editor_history(editor);
                if let Some(mut state) = egui::TextEdit::load_state(ctx, editor) {
                    state.clear_undoer();
                    state.store(ctx, editor);
                }
            }
            self.manual_save_bodies.remove(&id);
        }
        let survivor = merge.selection[0];
        if let Some(item) = self.project.get(survivor)
            && item.kind == Kind::Text
        {
            self.manual_save_bodies
                .insert(survivor, crate::ManualSaveBody::capture(item));
        }
        #[cfg(target_os = "macos")]
        self.clear_note_history(ctx);
        self.clear_binder_history();
        self.find.clear_match();
        self.find.regex_undo = Default::default();
        self.edited();
        if self.path.is_some() {
            self.edited_at = None;
        }

        match merge.origin {
            MergeOrigin::Binder => {
                self.detached_binder_selection.clear();
                self.detached_binder_anchor = None;
                self.binder_anchor = Some(survivor);
                self.open_in_pane(Some(survivor), self.active_secondary);
                self.binder_selection.clear();
            }
            MergeOrigin::Group { id, secondary } => {
                self.board.select_merge_survivor(id, secondary, survivor)
            }
            MergeOrigin::Collection { secondary } => {
                self.select_collection_merge_survivor(secondary, survivor)
            }
            MergeOrigin::CollectionSidebar => self.select_sidebar_merge_survivor(survivor),
            MergeOrigin::Editor { secondary } => self.open_in_pane(Some(survivor), secondary),
        }
        self.reference_panels.repaint(ctx);
        self.status = format!(
            "Merged {} documents. The consumed documents are in Trash.",
            merge.selection.len()
        );
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests;
