use std::collections::HashSet;

use eframe::egui::{self, Event, Key, Modifiers};
use uuid::Uuid;

use crate::{Workspace, pane_view::Location, scrivenings, text_group_navigation::View};

pub(super) struct Request {
    project: Uuid,
    second: bool,
    target: Location,
}

impl Workspace {
    fn current_editor_destination(&self) -> (bool, &'static str) {
        let second = self.active_secondary && self.secondary.is_some();
        (second, self.editor_open_label(second, "in Editor"))
    }

    pub(super) fn editor_open_label(&self, second: bool, single: &'static str) -> &'static str {
        match (self.secondary.is_some(), self.stacked, second) {
            (false, _, _) => single,
            (true, false, false) => "in Left Editor",
            (true, false, true) => "in Right Editor",
            (true, true, false) => "in Top Editor",
            (true, true, true) => "in Bottom Editor",
        }
    }

    fn current_editor_request(&self) -> Option<Request> {
        let (second, _) = self.current_editor_destination();
        let selection = self
            .active_group_navigation_selection(second)
            .unwrap_or_else(|| self.sidebar_navigation_selection());
        self.editor_open_location(selection).map(|target| Request {
            project: self.project.id,
            second,
            target,
        })
    }

    pub(super) fn editor_open_location(&self, mut selection: Vec<Uuid>) -> Option<Location> {
        let mut seen = HashSet::new();
        selection.retain(|&id| self.project.get(id).is_some() && seen.insert(id));
        let primary = *selection.first()?;
        let ordinary_selection = selection.len() > 1;
        if !ordinary_selection {
            selection.clear();
        }
        Some(Location {
            primary,
            selection,
            ordinary_selection,
            content: None,
        })
    }

    fn queue_open_current_editor(&mut self, request: Request, ctx: &egui::Context) {
        self.pending_current_editor = Some(request);
        ctx.request_repaint();
    }

    pub(super) fn open_current_editor_menu(&mut self, ui: &mut egui::Ui) {
        let request = self.current_editor_request();
        let (_, label) = self.current_editor_destination();
        if ui
            .add_enabled(
                request.is_some(),
                egui::Button::new(label).shortcut_text("⌥⌘O"),
            )
            .clicked()
            && let Some(request) = request
        {
            self.queue_open_current_editor(request, ui.ctx());
            ui.close();
        }
    }

    pub(super) fn open_current_editor_shortcut(&mut self, ctx: &egui::Context) {
        if take_editor_open_shortcut(ctx, Modifiers::ALT | Modifiers::COMMAND)
            && let Some(request) = self.current_editor_request()
        {
            self.queue_open_current_editor(request, ctx);
        }
    }

    pub(super) fn finish_open_current_editor(&mut self, ctx: &egui::Context) {
        let Some(Request {
            project,
            second,
            target,
        }) = self.pending_current_editor.take()
        else {
            return;
        };
        if self.project.id != project
            || (second && self.secondary.is_none())
            || self.problem.is_some()
            || self.project.get(target.primary).is_none()
            || target
                .selection
                .iter()
                .any(|&id| self.project.get(id).is_none())
        {
            return;
        }

        self.commit_outline_before_editor_open(second);
        let pane = usize::from(second);
        self.editor_lock.panes[pane] = false;
        self.editor_lock.scrivenings_jump[pane] = None;
        let primary = target.primary;
        self.open_location(Some(target), second);
        self.focus_opened_editor(ctx, second, primary);
    }

    pub(super) fn commit_outline_before_editor_open(&mut self, second: bool) {
        // The editor has rendered this frame, so its active text input has been processed.
        let edit = self.board.finish_outline_edit(&mut self.project, second);
        if edit.changed {
            self.edited();
        }
        if edit.custom_metadata_changed {
            self.refresh_project_search(true);
        }
    }

    pub(super) fn focus_opened_editor(&mut self, ctx: &egui::Context, second: bool, primary: Uuid) {
        self.active_secondary = second;
        self.opml_focused_editor = Some(second);
        ctx.memory_mut(|memory| {
            if let Some(previous) = memory.focused() {
                memory.surrender_focus(previous);
            }
            if self.editor_mode(second) == Some(View::Document)
                && self
                    .project
                    .get(primary)
                    .is_some_and(scrivenings::has_manuscript)
            {
                memory.request_focus(scrivenings::body_id(primary, second));
            }
        });
        ctx.request_repaint();
    }
}

pub(super) fn take_editor_open_shortcut(ctx: &egui::Context, shortcut: Modifiers) -> bool {
    ctx.input_mut(|input| {
        let mut pressed = false;
        for event in input.events.extract_if(.., |event| {
            matches!(
                event,
                Event::Key { key, physical_key, pressed: true, modifiers, .. }
                    if (*key == Key::O || *physical_key == Some(Key::O))
                        && modifiers.matches_exact(shortcut)
            )
        }) {
            pressed |= matches!(event, Event::Key { repeat: false, .. });
        }
        pressed
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, collection_editor::SEARCH_RESULTS, typewriter::tests::workspace_frame};
    use scribbler::{
        organization::CollectionKind, preferences::SidebarRouting, project::Item,
        project_search::SearchField,
    };

    fn fixture() -> (Workspace, [Uuid; 5]) {
        let mut workspace = Workspace::blank();
        let initial = workspace.selected.unwrap();
        let mut group = Item::new("Folder", Kind::Folder);
        group.text = "Folder body".into();
        let mut first = Item::new("Result first", Kind::Text);
        first.text = "First body".into();
        let mut second = Item::new("Result second", Kind::Text);
        second.text = "Second body".into();
        let mut media = Item::new("Reference", Kind::Text);
        media.attachments.push(scribbler::project::Attachment {
            name: "Reference.png".into(),
            data_base64: "AA==".into(),
        });
        let ids = [initial, group.id, first.id, second.id, media.id];
        group.children.extend([first, second, media]);
        workspace.project.items[1].children.push(group);
        workspace.set_binder_routing(SidebarRouting::Neither);
        (workspace, ids)
    }

    fn invoke(workspace: &mut Workspace, ctx: &egui::Context) {
        let modifiers = Modifiers::ALT | Modifiers::COMMAND;
        let _ = ctx.run_ui(
            egui::RawInput {
                modifiers,
                events: [true, false]
                    .map(|pressed| Event::Key {
                        key: Key::O,
                        physical_key: Some(Key::O),
                        pressed,
                        repeat: false,
                        modifiers,
                    })
                    .to_vec(),
                ..Default::default()
            },
            |_| {
                workspace.open_current_editor_shortcut(ctx);
                workspace.finish_open_current_editor(ctx);
            },
        );
    }

    #[test]
    fn oce_01_open_keeps_group_view_while_go_to_selection_forces_the_body() {
        let (mut workspace, [_, group, _, _, _]) = fixture();
        let ctx = egui::Context::default();
        workspace.set_preferred_group_view(false, View::Corkboard);
        workspace.select_binder_row(group, Modifiers::NONE, &[group]);
        assert_eq!(workspace.current_editor_destination().1, "in Editor");
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.pane_location(false).unwrap().primary, group);
        assert_eq!(workspace.editor_mode(false), Some(View::Corkboard));

        let modifiers = Modifiers::COMMAND;
        let _ = ctx.run_ui(
            egui::RawInput {
                modifiers,
                events: vec![Event::Key {
                    key: Key::Num4,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |_| workspace.selection_content_shortcut(&ctx),
        );
        assert_eq!(workspace.editor_mode(false), Some(View::Document));
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.editor_mode(false), Some(View::Corkboard));
    }

    #[test]
    fn oce_02_split_labels_and_active_target_ignore_sidebar_routing() {
        let (mut workspace, [initial, _, first, second, _]) = fixture();
        let ctx = egui::Context::default();
        workspace.open_in_pane(Some(initial), true);
        for (stacked, active, label, selection) in [
            (false, false, "in Left Editor", first),
            (false, true, "in Right Editor", second),
            (true, false, "in Top Editor", second),
            (true, true, "in Bottom Editor", first),
        ] {
            workspace.stacked = stacked;
            workspace.active_secondary = active;
            workspace.editor_lock.panes[usize::from(active)] = true;
            workspace.select_binder_row(selection, Modifiers::NONE, &[first, second]);
            let other = workspace.pane_location(!active);
            assert_eq!(workspace.current_editor_destination().1, label);
            invoke(&mut workspace, &ctx);
            assert_eq!(workspace.pane_location(active).unwrap().primary, selection);
            assert_eq!(workspace.pane_location(!active), other);
            assert!(!workspace.editor_lock.panes[usize::from(active)]);
            assert_eq!(workspace.collections.routing, SidebarRouting::Neither);
            assert_eq!(workspace.active_secondary, active);
        }
    }

    #[test]
    fn opening_a_new_body_keeps_accessibility_focus_in_the_rendered_tree() {
        let (mut workspace, [_, _, first, _, _]) = fixture();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        workspace.select_binder_row(first, Modifiers::NONE, &[first]);
        let request = workspace.current_editor_request().unwrap();
        workspace.queue_open_current_editor(request, &ctx);

        let transition = ctx.run_ui(egui::RawInput::default(), |ui| {
            workspace.editor_content(ui, false);
            workspace.finish_open_current_editor(&ctx);
        });
        let update = transition.platform_output.accesskit_update.unwrap();
        assert!(update.nodes.iter().any(|(id, _)| *id == update.focus));

        let rendered = ctx.run_ui(egui::RawInput::default(), |ui| {
            workspace.editor_content(ui, false);
        });
        let update = rendered.platform_output.accesskit_update.unwrap();
        assert_eq!(
            update.focus,
            scrivenings::body_id(first, false).accesskit_id()
        );
        assert!(update.nodes.iter().any(|(id, _)| *id == update.focus));
    }

    #[test]
    fn oce_03_collection_search_and_group_rows_open_in_the_locked_active_editor() {
        let (mut workspace, [_, group, first, second, _]) = fixture();
        let ctx = egui::Context::default();
        let collection = workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .create_collection(
                "Selected",
                CollectionKind::Standard {
                    items: vec![first, second],
                },
            );
        workspace.open_in_pane(Some(collection), false);
        workspace.select_collection_duplicates(collection, Some(false), vec![second]);
        workspace.opml_focused_editor = Some(false);
        workspace.editor_lock.panes[0] = true;
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(second));
        assert!(!workspace.editor_lock.panes[0]);

        workspace.set_sidebar_collection(Some(SEARCH_RESULTS));
        workspace.search.query = "Result".into();
        workspace.search.options.field = SearchField::Title;
        workspace.refresh_project_search(true);
        workspace.select_collection_duplicates(SEARCH_RESULTS, None, vec![first]);
        workspace.opml_focused_editor = None;
        workspace.editor_lock.panes[0] = true;
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(first));
        assert!(!workspace.editor_lock.panes[0]);

        for view in [View::Corkboard, View::Outline] {
            workspace.open_in_pane(Some(group), false);
            workspace.set_preferred_group_view(false, view);
            workspace
                .board
                .select_duplicates(group, false, vec![second]);
            workspace.opml_focused_editor = Some(false);
            workspace.editor_lock.panes[0] = true;
            invoke(&mut workspace, &ctx);
            assert_eq!(workspace.selected, Some(second));
            assert!(!workspace.editor_lock.panes[0]);
        }
    }

    #[test]
    fn oce_04_mixed_order_is_preserved_in_split_history_and_empty_selection_keeps_lock() {
        let (mut workspace, [initial, _, first, second, media]) = fixture();
        let ctx = egui::Context::default();
        let order = vec![media, second, first];
        let collection = workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .create_collection(
                "Ordered",
                CollectionKind::Standard {
                    items: order.clone(),
                },
            );
        workspace.open_in_pane(Some(initial), true);
        workspace.set_preferred_group_view(true, View::Outline);
        workspace.set_sidebar_collection(Some(collection));
        workspace.editor_lock.panes[1] = true;
        assert!(workspace.current_editor_request().is_none());
        invoke(&mut workspace, &ctx);
        assert!(workspace.editor_lock.panes[1]);

        workspace.select_collection_duplicates(collection, None, order.clone());
        let primary = workspace.pane_location(false);
        invoke(&mut workspace, &ctx);
        assert_eq!(workspace.pane_location(true).unwrap().selection, order);
        assert_eq!(workspace.editor_mode(true), Some(View::Outline));
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, true));

        workspace.step_pane_history(true, false);
        assert_eq!(workspace.secondary, Some(initial));
        workspace.step_pane_history(true, true);
        assert_eq!(workspace.pane_location(true).unwrap().selection, order);
        assert_eq!(workspace.editor_mode(true), Some(View::Outline));
        assert_eq!(workspace.pane_location(false), primary);
    }
}
