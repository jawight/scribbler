use eframe::egui::{self, Modifiers};
use uuid::Uuid;

use crate::{
    Workspace, board_view::MULTIPLE_SELECTION, open_current_editor::take_editor_open_shortcut,
    pane_view::Location, scrivenings, text_group_navigation::View,
};

pub(super) struct Request {
    project: Uuid,
    source: bool,
    split_exists: bool,
    target: Location,
}

impl Workspace {
    fn other_editor_request(&self, ctx: &egui::Context, menu: bool) -> Option<Request> {
        let split_exists = self.secondary.is_some();
        let source = self.active_secondary && split_exists;
        let copyholder = if menu {
            self.copyholders.menu_navigation_focus(ctx)
        } else {
            self.copyholders.navigation_focus(ctx)
        };
        if copyholder.is_some() || (split_exists && self.editor_lock.panes[usize::from(!source)]) {
            return None;
        }
        let selection = match self.active_group_navigation_selection(source) {
            Some(selection) => selection,
            None if self.opml_focused_editor.is_none() && self.binder_visible => {
                self.sidebar_navigation_selection()
            }
            None => return None,
        };
        // Opening the only editor's current document would only duplicate it.
        let target = self.editor_open_location(selection)?;
        if !split_exists
            && self
                .pane_location(false)
                .is_some_and(|current| current.same_items(&target))
        {
            return None;
        }
        Some(Request {
            project: self.project.id,
            source,
            split_exists,
            target,
        })
    }

    pub(super) fn open_other_editor_menu(&mut self, ui: &mut egui::Ui) {
        let request = self.other_editor_request(ui.ctx(), true);
        let label = self.editor_open_label(!self.active_secondary, "in Other Editor");
        if ui
            .add_enabled(
                request.is_some(),
                egui::Button::new(label).shortcut_text("⇧⌘O"),
            )
            .clicked()
            && let Some(request) = request
        {
            self.pending_other_editor = Some(request);
            ui.close();
        }
    }

    pub(super) fn open_other_editor_shortcut(&mut self, ctx: &egui::Context) {
        if take_editor_open_shortcut(ctx, Modifiers::SHIFT | Modifiers::COMMAND) {
            if let Some(request) = self.other_editor_request(ctx, false) {
                self.pending_other_editor = Some(request);
            } else {
                crate::beep();
            }
        }
    }

    pub(super) fn finish_open_other_editor(&mut self, ctx: &egui::Context) {
        let Some(Request {
            project,
            source,
            split_exists,
            target,
        }) = self.pending_other_editor.take()
        else {
            return;
        };
        let destination = !source;
        if project != self.project.id
            || split_exists != self.secondary.is_some()
            || (split_exists && self.editor_lock.panes[usize::from(destination)])
            || self.problem.is_some()
            || self.project.get(target.primary).is_none()
            || target
                .selection
                .iter()
                .any(|&id| self.project.get(id).is_none())
        {
            return;
        }

        self.commit_outline_before_editor_open(source);
        if split_exists {
            self.commit_outline_before_editor_open(destination);
        }

        if !split_exists {
            self.secondary_cards = self.cards;
            self.prefer_document_for_text_groups[1] = self.prefer_document_for_text_groups[0];
            if self.stacked
                && matches!(
                    self.editor_mode(false),
                    Some(View::Corkboard | View::Outline)
                )
                && let Some(original) = self.pane_location(false)
            {
                let primary = target.primary;
                self.open_above_original_group(original, target);
                self.focus_opened_editor(ctx, false, primary);
                return;
            }
        } else {
            let pane = usize::from(destination);
            if target.selection.is_empty()
                && self.editor_mode(destination) == Some(View::Scrivenings)
                && self.scrivenings_sessions[pane].scope().is_some()
                && self.formatting_editors.continuous[pane].contains(&target.primary)
            {
                self.editor_lock.scrivenings_jump[pane] = Some(target.primary);
                self.focus_opened_editor(ctx, destination, target.primary);
                ctx.memory_mut(|memory| {
                    memory.request_focus(scrivenings::body_id(target.primary, destination));
                });
                return;
            }
            if self
                .pane_location(destination)
                .is_some_and(|current| current.same_items(&target))
            {
                return;
            }
        }

        let primary = target.primary;
        if destination {
            self.open_location(Some(target), true);
        } else {
            self.with_preserved_binder_selection(|workspace| {
                workspace.open_location(Some(target), false)
            });
            self.histories[0].preserve_binder_selection = true;
        }
        self.focus_opened_editor(ctx, destination, primary);
    }

    fn open_above_original_group(&mut self, mut original: Location, target: Location) {
        let original_mode = self.editor_mode(false).expect("source group view");
        let group = if original.selection.len() > 1 {
            original.ordinary_selection = true;
            MULTIPLE_SELECTION
        } else {
            original.primary
        };
        let locked = self.editor_lock.panes[0];
        self.set_pane_location(Some(original), true);
        self.set_preferred_group_view(true, original_mode);
        self.editor_lock.panes[1] = locked;
        self.histories[1] = std::mem::take(&mut self.histories[0]);
        self.board.move_group_to_new_split(group);
        self.with_preserved_binder_selection(|workspace| {
            workspace.set_pane_location(Some(target), false)
        });
        self.histories[0].preserve_binder_selection = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, typewriter::tests::workspace_frame};
    use egui::{Event, Key};
    use scribbler::{organization::CollectionKind, preferences::SidebarRouting, project::Item};

    fn fixture() -> (Workspace, [Uuid; 5]) {
        let mut workspace = Workspace::blank();
        workspace.binder_visible = true;
        workspace.set_binder_routing(SidebarRouting::Neither);
        let original = workspace.selected.unwrap();
        let mut group = Item::new("Chapter", Kind::Folder);
        let first = Item::new("First", Kind::Text);
        let second = Item::new("Second", Kind::Text);
        let mut media = Item::new("Research card", Kind::Text);
        media.attachments.push(scribbler::project::Attachment {
            name: "card.png".into(),
            data_base64: "AA==".into(),
        });
        let items = [original, group.id, first.id, second.id, media.id];
        group.children.extend([first, second, media]);
        workspace.project.items[1].children.push(group);
        (workspace, items)
    }

    fn invoke(workspace: &mut Workspace, ctx: &egui::Context) {
        let modifiers = Modifiers::SHIFT | Modifiers::COMMAND;
        workspace_frame(
            ctx,
            [true, false]
                .map(|pressed| Event::Key {
                    key: Key::O,
                    physical_key: Some(Key::O),
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .to_vec(),
            |_| {
                workspace.open_other_editor_shortcut(ctx);
                assert!(ctx.input(|input| !input.events.iter().any(|event| {
                    matches!(
                        event,
                        Event::Key {
                            key: Key::O,
                            pressed: true,
                            ..
                        }
                    )
                })));
                workspace.finish_open_other_editor(ctx);
            },
        );
    }

    #[test]
    fn ooe_01_creates_both_split_orientations_and_keeps_source_group_selection() {
        for (stacked, view) in [(false, View::Corkboard), (true, View::Outline)] {
            let (mut workspace, [original, group, _, second, _]) = fixture();
            let ctx = egui::Context::default();
            workspace.stacked = stacked;
            workspace.open_in_pane(Some(group), false);
            workspace.set_preferred_group_view(false, view);
            workspace
                .board
                .select_duplicates(group, false, vec![second]);
            workspace.opml_focused_editor = Some(false);
            workspace.editor_lock.panes[0] = true;
            assert_eq!(
                workspace.editor_open_label(true, "in Other Editor"),
                "in Other Editor"
            );

            invoke(&mut workspace, &ctx);
            let source = stacked;
            let destination = !source;
            assert_eq!(workspace.pane_location(source).unwrap().primary, group);
            assert_eq!(workspace.editor_mode(source), Some(view));
            assert_eq!(workspace.board.duplicate_selection(group, source), [second]);
            assert!(workspace.editor_lock.panes[usize::from(source)]);
            assert!(!workspace.editor_lock.panes[usize::from(destination)]);
            assert_eq!(
                workspace.pane_location(destination).unwrap().primary,
                second
            );
            assert_eq!(workspace.editor_mode(destination), Some(View::Document));
            assert_eq!(workspace.active_secondary, destination);
            assert!(
                ctx.memory(|memory| memory.has_focus(scrivenings::body_id(second, destination)))
            );
            workspace.step_pane_history(source, false);
            assert_eq!(workspace.pane_location(source).unwrap().primary, original);
        }
    }

    #[test]
    fn ooe_02_routes_to_the_opposite_existing_pane_with_typing_focus_and_history() {
        for (stacked, source, label) in [
            (false, false, "in Right Editor"),
            (false, true, "in Left Editor"),
            (true, false, "in Bottom Editor"),
            (true, true, "in Top Editor"),
        ] {
            let (mut workspace, [original, _, first, second, _]) = fixture();
            let ctx = egui::Context::default();
            workspace.open_in_pane(Some(first), true);
            workspace.stacked = stacked;
            workspace.active_secondary = source;
            workspace.select_binder_row(second, Modifiers::NONE, &[first, second]);
            let source_before = workspace.pane_location(source);
            let target_before = workspace.pane_location(!source);
            assert_eq!(
                workspace.editor_open_label(!source, "in Other Editor"),
                label
            );

            invoke(&mut workspace, &ctx);
            assert_eq!(workspace.pane_location(source), source_before);
            assert_eq!(workspace.pane_location(!source).unwrap().primary, second);
            assert_eq!(workspace.sidebar_navigation_selection(), [second]);
            assert!(ctx.memory(|memory| memory.has_focus(scrivenings::body_id(second, !source))));
            assert_eq!(workspace.stacked, stacked);
            workspace.step_pane_history(!source, false);
            assert_eq!(workspace.pane_location(!source), target_before);
            assert_eq!(
                workspace.pane_location(source).unwrap().primary,
                if source { first } else { original }
            );
        }
    }

    #[test]
    fn ooe_03_keeps_order_reuses_identical_locations_and_jumps_within_scrivenings() {
        let (mut workspace, [_, group, first, second, media]) = fixture();
        let ctx = egui::Context::default();
        workspace.open_in_pane(Some(group), false);
        workspace.open_in_pane(Some(first), true);
        workspace.set_preferred_group_view(false, View::Outline);
        workspace.set_preferred_group_view(true, View::Corkboard);
        let order = vec![media, second, first];
        let collection = workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .create_collection(
                "Mixed",
                CollectionKind::Standard {
                    items: order.clone(),
                },
            );
        workspace.set_sidebar_collection(Some(collection));
        workspace.select_collection_duplicates(collection, None, vec![first, second, media]);
        workspace.active_secondary = false;
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(group));
        assert_eq!(workspace.editor_mode(true), Some(View::Corkboard));
        assert_eq!(workspace.pane_location(true).unwrap().selection, order);
        let history = workspace.histories[1].back.clone();
        workspace.active_secondary = false;
        workspace.opml_focused_editor = None;
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.histories[1].back, history);
        assert_eq!(workspace.pane_location(true).unwrap().selection, order);

        workspace.set_sidebar_collection(None);
        workspace.active_secondary = false;
        workspace.opml_focused_editor = Some(false);
        workspace
            .board
            .select_duplicates(group, false, vec![first, second]);
        invoke(&mut workspace, &ctx);
        assert_eq!(
            workspace.pane_location(true).unwrap().selection,
            [first, second]
        );
        assert_eq!(workspace.editor_mode(true), Some(View::Corkboard));

        workspace.set_preferred_group_view(true, View::Scrivenings);
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, true));
        workspace.active_secondary = false;
        workspace.opml_focused_editor = Some(false);
        workspace
            .board
            .select_duplicates(group, false, vec![second]);
        let destination = workspace.pane_location(true);
        let history = workspace.histories[1].back.clone();
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.pane_location(true), destination);
        assert_eq!(workspace.histories[1].back, history);
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, true));
        assert_eq!(workspace.scrivenings_sessions[1].current, Some(second));

        workspace.active_secondary = false;
        workspace.select_binder_row(group, Modifiers::NONE, &[group]);
        workspace.set_preferred_group_view(true, View::Outline);
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.secondary, Some(group));
        assert_eq!(workspace.editor_mode(true), Some(View::Outline));
    }

    #[test]
    fn ooe_04_ineligible_focus_empty_selection_and_locked_destination_are_noops() {
        let (mut workspace, [original, group, first, second, _]) = fixture();
        let ctx = egui::Context::default();
        workspace.open_in_pane(Some(first), true);
        workspace.active_secondary = false;
        workspace.select_binder_row(second, Modifiers::NONE, &[first, second]);
        let before = [
            workspace.pane_location(false),
            workspace.pane_location(true),
        ];
        let history = workspace.histories[1].back.clone();

        workspace.editor_lock.panes[1] = true;
        assert!(workspace.other_editor_request(&ctx, true).is_none());
        invoke(&mut workspace, &ctx);
        assert!(workspace.editor_lock.panes[1]);
        workspace.editor_lock.panes[1] = false;
        workspace.opml_focused_editor = Some(false);
        assert!(workspace.other_editor_request(&ctx, true).is_none());
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(original));
        assert_eq!(
            [
                workspace.pane_location(false),
                workspace.pane_location(true)
            ],
            before
        );
        assert_eq!(workspace.histories[1].back, history);

        workspace.open_in_pane(Some(group), false);
        workspace.opml_focused_editor = Some(false);
        assert!(workspace.other_editor_request(&ctx, true).is_none());
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.secondary, Some(first));
        assert_eq!(workspace.histories[1].back, history);
    }
}
