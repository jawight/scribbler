use crate::Workspace;
use eframe::egui;
use scribbler::project::DocumentDuplication;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) enum Origin {
    Binder,
    Group { id: Uuid, secondary: bool },
    Collection { id: Uuid, secondary: Option<bool> },
}

pub(super) struct Pending {
    plan: DocumentDuplication,
    origin: Origin,
    anchor: Uuid,
    ready_at: Instant,
}

impl Workspace {
    pub(super) fn document_duplicate_menu(&mut self, ui: &mut egui::Ui) {
        let secondary = self.active_secondary;
        let mut origin = Origin::Binder;
        let selection =
            if let Some((id, selection)) = self.collection_duplicate_selection(secondary) {
                origin = Origin::Collection {
                    id,
                    secondary: Some(secondary),
                };
                selection
            } else if let Some((id, selection)) = self.sidebar_duplicate_selection() {
                origin = Origin::Collection {
                    id,
                    secondary: None,
                };
                selection
            } else if let Some(id) = if secondary {
                self.secondary
            } else if self.binder_selection.len() > 1 {
                Some(crate::board_view::MULTIPLE_SELECTION)
            } else {
                self.selected
            } && !self.continuous[usize::from(secondary)]
                && !self.board.duplicate_selection(id, secondary).is_empty()
            {
                origin = Origin::Group { id, secondary };
                self.board.duplicate_selection(id, secondary)
            } else {
                self.binder_duplicate_selection(None)
            };
        if let Some(full) = crate::duplicate_menu(ui, self.project.can_duplicate_items(&selection))
        {
            self.request_document_duplication(selection, full, origin);
        }
    }

    pub(super) fn duplicate_board_selection(
        &mut self,
        id: Uuid,
        secondary: bool,
        focused: Uuid,
        full: bool,
    ) {
        let ordered = self.board.duplicate_selection(id, secondary);
        let selection = if ordered.contains(&focused) {
            ordered
        } else {
            vec![focused]
        };
        self.request_document_duplication(selection, full, Origin::Group { id, secondary });
    }

    pub(super) fn binder_duplicate_selection(&self, focused: Option<Uuid>) -> Vec<Uuid> {
        let selection = focused.map_or_else(
            || {
                if let Some(id) = self.binder_reveal_selection {
                    vec![id]
                } else if !self.detached_binder_selection.is_empty() {
                    self.detached_binder_selection.clone()
                } else if self.binder_selection.is_empty() {
                    self.selected.into_iter().collect()
                } else {
                    self.binder_selection.clone()
                }
            },
            |id| self.binder_action_selection(&id),
        );
        if self.project.duplicate_selection_contains_trash(&selection) {
            return selection;
        }
        let (items, overlay) = self
            .binder_hoist
            .as_ref()
            .and_then(|(root, overlay)| {
                self.project
                    .get(*root)
                    .map(|root| (root.children.as_slice(), Some(overlay)))
            })
            .unwrap_or((&self.project.items, None));
        let mut visible = Vec::new();
        crate::visible_binder_items(items, overlay, &mut visible);
        visible.retain(|id| selection.contains(id));
        visible
    }

    pub(super) fn request_document_duplication(
        &mut self,
        selection: Vec<Uuid>,
        full: bool,
        origin: Origin,
    ) {
        if self.project.duplicate_selection_contains_trash(&selection) {
            crate::beep();
            return;
        }
        let Some(plan) = self.project.prepare_duplication(&selection, full) else {
            return;
        };
        let mut pending = Pending {
            plan,
            origin,
            anchor: *selection.last().unwrap(),
            ready_at: Instant::now() + Duration::from_millis(200),
        };
        if pending.plan.total() >= 11 {
            self.document_duplicate = Some(pending);
            return;
        }
        while !pending.plan.complete() {
            if let Err(error) = pending.plan.copy_next(&self.project) {
                self.problem = Some(format!("Could not duplicate documents. {error}"));
                return;
            }
        }
        self.finish_document_duplication(pending);
    }

    pub(super) fn document_duplicate_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut pending) = self.document_duplicate.take() else {
            return;
        };
        let total = pending.plan.total();
        let copied = pending.plan.copied();
        let response =
            egui::Modal::new(egui::Id::new("duplicate documents progress")).show(ctx, |ui| {
                ui.heading("Duplicating Documents");
                ui.add(
                    egui::ProgressBar::new(copied as f32 / total as f32)
                        .text(format!("{copied} of {total}")),
                );
                ui.button("Cancel").clicked()
            });
        if response.inner || response.should_close() {
            self.status = "Duplication canceled.".into();
            return;
        }
        if Instant::now() < pending.ready_at {
            ctx.request_repaint_after(pending.ready_at.saturating_duration_since(Instant::now()));
        } else if pending.plan.complete() {
            self.finish_document_duplication(pending);
            return;
        } else {
            if let Err(error) = pending.plan.copy_next(&self.project) {
                self.problem = Some(format!("Could not duplicate documents. {error}"));
                return;
            }
            ctx.request_repaint();
        }
        self.document_duplicate = Some(pending);
    }

    fn finish_document_duplication(&mut self, pending: Pending) {
        let Some(copies) = self.project.finish_duplication(pending.plan) else {
            self.problem = Some("Could not duplicate documents.".into());
            return;
        };
        self.clear_binder_history();
        self.edited();
        match pending.origin {
            Origin::Binder => {
                if let Some(&first) = copies.first() {
                    self.reveal_binder_row(first, false);
                    self.binder_anchor = Some(first);
                    if copies.len() > 1 {
                        self.binder_selection = copies;
                    }
                }
            }
            Origin::Group { id, secondary } => {
                self.board.select_duplicates(id, secondary, copies);
            }
            Origin::Collection { id, secondary } => {
                if let Some(organization) = &mut self.project.organization_state {
                    let _ = organization.insert_collection_copies(id, pending.anchor, &copies);
                }
                self.select_collection_duplicates(id, secondary, copies);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
