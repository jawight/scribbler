use crate::ui_language::tr;
use crate::{
    Id, Kind, Workspace, egui, open_compilable_subdocuments::Selection, pane_view::Location,
    selection_content::Content,
    text_group_navigation::View,
};

struct HeaderDrag {
    viewport: egui::ViewportId,
    origin: bool,
}

fn drop_target_id(ctx: &egui::Context) -> Id {
    Id::new(("match split drop target", ctx.viewport_id()))
}

impl Workspace {
    fn split_match_location(&self, origin: bool) -> Option<Location> {
        self.secondary?;
        let mut location = self.pane_history_location(origin)?;
        if location.content.is_none()
            && location.selection.is_empty()
            && self.explicit_text_view[usize::from(origin)]
                == Some((location.primary, View::Document))
            && self.editor_mode(origin) == Some(View::Document)
        {
            location.content = Some(Content::Single(location.primary));
        }
        if let Some(content) = &mut location.content {
            let exists = |id| self.project.get(id).is_some();
            location.primary = match content {
                Content::Single(id) if exists(*id) => *id,
                Content::Combined(items)
                | Content::Compilable(Selection { items, .. })
                | Content::Flat(Selection { items, .. }) => {
                    items.retain(|id| exists(*id));
                    *items.first()?
                }
                _ => return None,
            };
            location.selection.clear();
            return Some(location);
        }
        if !self.is_collection(location.primary) {
            self.project.get(location.primary)?;
        }
        Some(location)
    }

    fn matched_location_view(location: &mut Location, view: View) {
        location.content = match location.content.take() {
            Some(Content::Compilable(mut selection)) => {
                selection.view = view;
                Some(Content::Compilable(selection))
            }
            Some(Content::Flat(mut selection)) => {
                selection.view = view;
                Some(Content::Flat(selection))
            }
            Some(Content::Combined(items)) if view != View::Scrivenings => {
                Some(Content::Flat(Selection { items, view }))
            }
            Some(Content::Single(id)) if view != View::Document => {
                Some(Content::Flat(Selection {
                    items: vec![id],
                    view,
                }))
            }
            content => content,
        };
    }

    fn open_split_match_location(&mut self, location: Location, second: bool) {
        let current = self.pane_history_location(second);
        if location.content.is_none()
            && current.as_ref().is_none_or(|current| current.content.is_none())
        {
            self.open_location(Some(location), second);
            return;
        }
        if location.content.is_some()
            && current.as_ref().is_some_and(|current| current.content == location.content)
        {
            return;
        }
        let history = &mut self.histories[usize::from(second)];
        history.preserve_binder_selection = false;
        history.record(current);
        self.set_pane_location(Some(location), second);
    }

    pub(super) fn match_split_documents(&mut self, origin: bool, copy_mode: bool) {
        let target = !origin;
        if self.editor_lock.panes[usize::from(target)] {
            return;
        }
        let Some(mut location) = self.split_match_location(origin) else {
            return;
        };
        if !origin
            && location.selection.len() > 1
            && !location.ordinary_selection
            && !self.is_collection(location.primary)
        {
            // Binder-driven panes render in project order, regardless of click order.
            location.selection = self.selection_ids();
            location.ordinary_selection = true;
        }
        let mode = if copy_mode {
            self.editor_mode(origin)
        } else {
            Some(
                self.editor_mode(target)
                    .filter(|mode| *mode != View::Document)
                    .unwrap_or_else(|| self.preferred_group_view(target)),
            )
        };
        if let Some(view) = mode {
            Self::matched_location_view(&mut location, view);
        }
        let owner = location.primary;
        let active = self.active_secondary;
        let ordered_selection = location.ordinary_selection;
        let specialized = location.content.is_some();
        if (ordered_selection || specialized) && !target {
            self.with_preserved_binder_selection(|workspace| {
                workspace.open_split_match_location(location, false);
            });
            self.histories[0].preserve_binder_selection = true;
        } else {
            self.open_split_match_location(location, target);
        }
        self.active_secondary = active;
        if specialized {
            return;
        }
        if ordered_selection {
            if let Some(view) = mode {
                self.set_preferred_group_view(target, view);
            }
            return;
        }
        if let Some(view) = mode
            && let Some(item) = self.project.get(owner)
            && (copy_mode || item.kind != Kind::Text || !item.children.is_empty())
        {
            let explicit = item.kind == Kind::Text || view == View::Document;
            if view != View::Document {
                self.set_preferred_group_view(target, view);
            }
            self.explicit_text_view[usize::from(target)] = explicit.then_some((owner, view));
        }
    }

    pub(super) fn editor_document_actions(&mut self, ui: &mut egui::Ui, origin: bool) {
        if self.secondary.is_some() {
            let focused = [false, true].into_iter().find(|&pane| {
                self.pane_location(pane).is_some_and(|location| {
                    let body = Id::new(("body", location.primary, pane));
                    ui.memory(|memory| memory.has_focus(body) || memory.had_focus_last_frame(body))
                        || self.navigation_focus.editor_focus_for_menu() == Some(body)
                })
            });
            let can_match = self.split_match_location(origin).is_some();
            let response = ui.add_enabled(
                can_match,
                egui::Button::new(tr("Match Split Documents")).sense(egui::Sense::click_and_drag()),
            );
            if response.clicked() {
                self.match_split_documents(origin, true);
                if let Some(pane) = focused
                    && let Some(location) = self.pane_location(pane)
                    && self.editor_mode(pane) == Some(View::Document)
                {
                    self.active_secondary = pane;
                    self.opml_focused_editor = Some(pane);
                    let body = Id::new(("body", location.primary, pane));
                    self.navigation_focus.restore_after_layout(body);
                }
                ui.close();
            }
            let press = ui.input(|input| {
                input.events.iter().rev().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } => Some(*pos),
                    _ => None,
                })
            });
            if response.enabled()
                && press.is_some_and(|pos| {
                    response.interact_rect.contains(pos)
                        && ui.ctx().layer_id_at(pos) == Some(response.layer_id)
                })
            {
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    HeaderDrag {
                        viewport: ui.ctx().viewport_id(),
                        origin,
                    },
                );
            }
            ui.separator();
        }
        self.snapshot_document_menu(ui, origin);
        if let Some(id) = self.document_structure_target(origin) {
            let body = crate::scrivenings::body_id(id, origin);
            let has_body_focus = Self::split_menu_has_body_focus(ui, body)
                || self.navigation_focus.editor_focus_for_menu() == Some(body)
                || self.typewriter_focus.is_some_and(|(_, focused)| focused == body);
            ui.separator();
            self.document_structure_menu(ui, id, origin, has_body_focus);
        }
    }

    pub(super) fn record_split_header_drop(
        &self,
        ui: &egui::Ui,
        header: &egui::Response,
        second: bool,
    ) {
        if self.secondary.is_none() || !ui.is_enabled() {
            return;
        }
        let release = ui.input(|input| {
            input.events.iter().rev().find_map(|event| match event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                } => Some(*pos),
                _ => None,
            })
        });
        if release.is_some_and(|pos| {
            header.interact_rect.contains(pos)
                && ui.ctx().layer_id_at(pos) == Some(header.layer_id)
        }) {
            let id = drop_target_id(ui.ctx());
            ui.data_mut(|data| data.insert_temp(id, second));
        }
    }

    pub(super) fn finish_split_header_drop(&mut self, ctx: &egui::Context) {
        // Check after both headers have rendered so either pane can be the source.
        let id = drop_target_id(ctx);
        if let Some(target) = ctx.data_mut(|data| data.remove_temp::<bool>(id))
            && let Some(drag) = egui::DragAndDrop::payload::<HeaderDrag>(ctx)
            && drag.viewport == ctx.viewport_id()
            && drag.origin != target
            && !ctx.input(|input| input.key_pressed(egui::Key::Escape))
        {
            egui::DragAndDrop::clear_payload(ctx);
            egui::Popup::close_all(ctx);
            self.match_split_documents(drag.origin, false);
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::project::Item;
    use uuid::Uuid;

    struct Split {
        workspace: Workspace,
        ctx: egui::Context,
        output: egui::FullOutput,
        right: Uuid,
        time: f64,
        width: f32,
        headers: [egui::Pos2; 2],
    }

    impl Split {
        fn new() -> Self {
            let mut workspace = Workspace::blank();
            let left = workspace.selected.unwrap();
            workspace.project.get_mut(left).unwrap().text = "Left manuscript".into();
            let mut right = Item::new("Right", Kind::Text);
            right.text = "Right manuscript".into();
            let right_id = right.id;
            workspace.project.items[0].children.push(right);
            workspace.open_in_pane(Some(right_id), true);
            let mut app = Self {
                workspace,
                ctx: egui::Context::default(),
                output: Default::default(),
                right: right_id,
                time: 0.0,
                width: 1400.0,
                headers: [egui::Pos2::ZERO; 2],
            };
            app.ctx.enable_accesskit();
            app.ctx.global_style_mut(|style| style.animation_time = 0.0);
            app.frame(Vec::new());
            app
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.03;
            self.output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(self.width, 800.0),
                    )),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    self.workspace.active_pane_history_shortcuts(ui.ctx());
                    let focus = egui::Panel::top("workspace toolbar")
                        .show_inside(ui, |ui| self.workspace.toolbar(ui))
                        .inner;
                    let stacked = self.workspace.stacked;
                    let mut editor = |ui: &mut egui::Ui, second: bool| {
                        self.headers[usize::from(second)] =
                            ui.next_widget_position() + egui::vec2(220.0, 8.0);
                        self.workspace.editor(ui, second);
                    };
                    egui::CentralPanel::default().show_inside(ui, |ui| {
                        if stacked {
                            ui.allocate_ui(egui::vec2(ui.available_width(), 300.0), |ui| editor(ui, false));
                            editor(ui, true);
                        } else {
                            ui.columns(2, |panes| {
                                editor(&mut panes[0], false);
                                editor(&mut panes[1], true);
                            });
                        }
                    });
                    self.workspace.finish_split_header_drop(ui.ctx());
                    self.workspace.finish_focus_navigation(ui.ctx());
                    if let Some(body) = focus {
                        ui.memory_mut(|memory| memory.request_focus(body));
                    }
                },
            );
        }

        fn positions(&self, label: &str) -> Vec<egui::Pos2> {
            if matches!(
                label,
                "Document Actions" | "Collections" | "Outline Source" | "Path" | "Quick Search…"
                    | "Outline Display Options" | "Filter" | "Columns" | "Sort"
            ) {
                let mut positions: Vec<_> = self
                    .output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .filter(|(_, node)| node.label() == Some(label))
                    .filter_map(|(_, node)| node.bounds())
                    .map(|bounds| {
                        egui::pos2(
                            ((bounds.x0 + bounds.x1) * 0.5) as f32,
                            ((bounds.y0 + bounds.y1) * 0.5) as f32,
                        )
                    })
                    .collect();
                if self.workspace.stacked {
                    positions.sort_by(|left, right| left.y.total_cmp(&right.y));
                } else {
                    positions.sort_by(|left, right| left.x.total_cmp(&right.x));
                }
                return positions;
            }
            self.output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .collect()
        }

        fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }
        }

        fn click(&mut self, pos: egui::Pos2) {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                Self::pointer(pos, true),
            ]);
            self.frame(vec![Self::pointer(pos, false)]);
            self.frame(Vec::new());
        }

        fn match_from_first(&mut self) {
            self.match_from(false);
        }

        fn match_from(&mut self, origin: bool) {
            self.workspace.active_secondary = origin;
            self.frame(Vec::new());
            self.open_document_actions();
            self.click(self.positions("Match Split Documents")[0]);
        }

        fn open_document_actions(&mut self) {
            self.click(self.positions("Writing Tools")[0]);
        }

        fn history(&mut self, second: bool, forward: bool) {
            self.workspace.active_secondary = second;
            self.frame(vec![egui::Event::Key {
                key: if forward { egui::Key::CloseBracket } else { egui::Key::OpenBracket },
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }]);
            self.frame(Vec::new());
        }

        fn drag_from(&mut self, origin: bool) {
            self.workspace.active_secondary = origin;
            self.frame(Vec::new());
            self.click(self.positions("Writing Tools")[0]);
            let source = self.positions("Match Split Documents")[0];
            let target = self.headers[usize::from(!origin)];
            self.frame(vec![
                egui::Event::PointerMoved(source),
                Self::pointer(source, true),
                egui::Event::PointerMoved(target),
                Self::pointer(target, false),
            ]);
            self.frame(Vec::new());
        }
    }

    #[test]
    fn document_actions_menu_opens_shared_and_manuscript_commands() {
        let mut app = Split::new();
        assert!(app.positions("Document").is_empty());
        app.workspace.active_secondary = false;
        app.frame(Vec::new());
        assert!(app.positions("Document Actions").is_empty());
        assert_eq!(app.positions("Collections").len(), 1);
        app.open_document_actions();
        assert!(app.positions("Go To").is_empty());
        for label in [
            "Match Split Documents",
            "View Snapshot on Copyholder",
            "View Snapshot in Other Editor",
            "Enter Scriptwriting Mode (⌘8)",
            "Script Element Settings…",
            "Export Text",
            "Export Word (.docx)…",
        ] {
            assert_eq!(app.positions(label).len(), 1, "{label}");
        }
        let left = app.workspace.selected.unwrap();
        app.click(app.positions("Enter Scriptwriting Mode (⌘8)")[0]);
        assert!(app.workspace.project.get(left).unwrap().script_mode());

        app.open_document_actions();
        assert_eq!(app.positions("Leave Scriptwriting Mode (⌘8)").len(), 1);
        assert_eq!(app.positions("Export Fountain…").len(), 1);
    }

    #[test]
    fn shared_navigation_controls_wrap_and_follow_the_active_editor_across_views() {
        let mut app = Split::new();
        let draft = app.workspace.project.items[0].id;
        let research = app.workspace.project.items[1].id;
        app.workspace.open_in_pane(Some(draft), false);
        app.workspace.open_in_pane(Some(research), true);
        app.workspace.active_secondary = true;

        for view in [View::Scrivenings, View::Corkboard, View::Outline] {
            app.workspace.set_preferred_group_view(true, view);
            for width in [1400.0, 420.0] {
                app.width = width;
                app.frame(Vec::new());
                app.frame(Vec::new());
                assert!(app.positions("Path").is_empty());
                let [search, collections] =
                    ["Quick Search…", "Collections"].map(|label| {
                        let positions = app.positions(label);
                        assert_eq!(positions.len(), 1, "{label} at width {width}");
                        assert!(positions[0].x < width, "{label} at width {width}");
                        positions[0]
                    });
                assert!(collections.y > search.y + 8.0 || collections.x > search.x);
                assert_eq!(
                    app.positions("Jump to Container").len(),
                    usize::from(view == View::Outline)
                );
                if view == View::Outline {
                    for label in ["Outline Source", "Outline Display Options", "Filter", "Columns", "Sort"] {
                        assert!(
                            app.positions(label).iter().any(|position| {
                                position.x > width / 2.0 && position.x < width
                            }),
                            "{label} in the right Outline at width {width}"
                        );
                    }
                }
            }
        }

        app.frame(Vec::new());
        app.click(app.positions("Outline Source")[0]);
        app.click(*app.positions("Timeline").last().unwrap());
        assert!(app.workspace.planning_view.shows_outline(true));
        assert_eq!(app.workspace.pane_location(true).unwrap().primary, research);
        app.click(app.positions("Outline Source")[0]);
        app.click(*app.positions("Manuscript").last().unwrap());
        assert!(!app.workspace.planning_view.shows_outline(true));
        assert_eq!(app.workspace.editor_mode(true), Some(View::Outline));

        app.width = 1400.0;
        app.frame(Vec::new());
        app.click(app.positions("Collections")[0]);
        app.click(app.positions("Search Results")[0]);
        assert_eq!(app.workspace.pane_location(true).unwrap().primary, crate::collection_editor::SEARCH_RESULTS);
        assert_eq!(app.workspace.selected, Some(draft));
    }

    #[test]
    fn match_split_header_copies_manuscript_and_keeps_typing_focus_through_history() {
        let mut app = Split::new();
        let left = app.workspace.selected.unwrap();
        let body = Id::new(("body", left, false));
        app.ctx.memory_mut(|memory| memory.request_focus(body));
        app.frame(Vec::new());

        app.match_from_first();
        assert_eq!(app.workspace.secondary, Some(left));
        assert!(!app.workspace.active_secondary);
        assert!(app.ctx.memory(|memory| memory.has_focus(body)));
        app.history(true, false);
        assert_eq!(app.workspace.secondary, Some(app.right));
        assert!(app.ctx.memory(|memory| memory.has_focus(body)));
        app.history(true, true);
        assert_eq!(app.workspace.secondary, Some(left));
        assert_eq!(app.workspace.selected, Some(left));
        assert!(app.ctx.memory(|memory| memory.has_focus(body)));
    }

    #[test]
    fn match_split_header_leaves_locked_receiver_and_history_unchanged() {
        let mut app = Split::new();
        app.workspace.editor_lock.panes[1] = true;
        let history_len = app.workspace.histories[1].back.len();
        app.frame(Vec::new());
        app.match_from_first();
        assert_eq!(app.workspace.secondary, Some(app.right));
        assert!(app.workspace.editor_lock.panes[1]);
        assert_eq!(app.workspace.histories[1].back.len(), history_len);
    }

    #[test]
    fn match_split_header_copies_corkboard_in_stacked_split() {
        let mut app = Split::new();
        let draft = app.workspace.project.items[0].id;
        app.workspace.open_in_pane(Some(draft), false);
        app.workspace.cards = true;
        app.workspace.secondary_cards = false;
        app.workspace.stacked = true;
        app.frame(Vec::new());
        app.match_from_first();
        assert_eq!(app.workspace.secondary, Some(draft));
        assert_eq!(app.workspace.editor_mode(false), Some(View::Corkboard));
        assert_eq!(app.workspace.editor_mode(true), Some(View::Corkboard));
    }

    #[test]
    fn match_split_header_drag_keeps_receiving_outline_mode() {
        let mut app = Split::new();
        let draft = app.workspace.project.items[0].id;
        app.workspace.open_in_pane(Some(draft), false);
        app.workspace.cards = true;
        app.workspace.secondary_cards = false;
        app.frame(Vec::new());
        app.drag_from(false);
        assert_eq!(app.workspace.secondary, Some(draft));
        assert_eq!(app.workspace.editor_mode(false), Some(View::Corkboard));
        assert_eq!(app.workspace.editor_mode(true), Some(View::Outline));

        app.workspace.open_in_pane(Some(app.right), false);
        app.workspace.cards = true;
        app.workspace.stacked = true;
        app.frame(Vec::new());
        app.drag_from(true);
        assert_eq!(app.workspace.selected, Some(draft));
        assert_eq!(app.workspace.editor_mode(false), Some(View::Corkboard));
        assert_eq!(app.workspace.editor_mode(true), Some(View::Outline));
    }

    #[test]
    fn match_split_header_copies_loaded_binder_set_in_display_order_through_history() {
        let mut app = Split::new();
        let left = app.workspace.selected.unwrap();
        let right = app.right;
        let ids = [left, right];
        app.workspace
            .set_binder_routing(scribbler::preferences::SidebarRouting::Primary);
        app.workspace
            .select_binder_row(right, egui::Modifiers::NONE, &ids);
        app.workspace
            .select_binder_row(left, egui::Modifiers::COMMAND, &ids);
        assert_eq!(app.workspace.binder_selection, [right, left]);
        app.workspace
            .set_preferred_group_view(false, View::Scrivenings);
        app.frame(Vec::new());
        assert_eq!(app.workspace.formatting_editors.continuous[0], ids);

        app.match_from_first();
        assert_eq!(app.workspace.formatting_editors.continuous[1], ids);
        assert_eq!(app.workspace.binder_selection, [right, left]);
        app.history(true, false);
        assert_eq!(app.workspace.secondary, Some(right));
        assert_eq!(app.workspace.editor_mode(true), Some(View::Document));
        app.history(true, true);
        assert_eq!(app.workspace.formatting_editors.continuous[1], ids);
        assert_eq!(app.workspace.formatting_editors.continuous[0], ids);
    }

    #[test]
    fn match_split_header_drag_preserves_destination_mode_for_ordered_loaded_set() {
        let mut app = Split::new();
        let left = app.workspace.selected.unwrap();
        let ids = vec![app.right, left];
        let source = app.workspace.editor_open_location(ids.clone()).unwrap();
        app.workspace.open_location(Some(source.clone()), true);
        app.workspace
            .set_preferred_group_view(true, View::Corkboard);
        app.workspace.set_preferred_group_view(false, View::Outline);
        app.frame(Vec::new());

        app.workspace.editor_lock.panes[0] = true;
        app.frame(Vec::new());
        app.drag_from(true);
        assert_eq!(app.workspace.selected, Some(left));
        assert!(app.workspace.editor_lock.panes[0]);

        app.workspace.editor_lock.panes[0] = false;
        app.frame(Vec::new());
        app.drag_from(true);
        assert_eq!(app.workspace.pane_location(false), Some(source.clone()));
        assert_eq!(app.workspace.pane_location(true), Some(source));
        assert_eq!(app.workspace.editor_mode(false), Some(View::Outline));
        assert_eq!(app.workspace.editor_mode(true), Some(View::Corkboard));
        assert_eq!(app.workspace.sidebar_navigation_selection(), [left]);
    }

    #[test]
    fn match_split_header_preserves_forced_folder_body_through_history() {
        let mut app = Split::new();
        let draft = app.workspace.project.items[0].id;
        app.workspace.open_in_pane(Some(draft), false);
        app.workspace
            .set_preferred_group_view(false, View::Corkboard);
        app.workspace.selection_content[0] = Some(Content::Single(draft));
        app.frame(Vec::new());

        app.match_from_first();
        assert_eq!(app.workspace.editor_mode(true), Some(View::Document));
        assert_eq!(app.workspace.selection_content[1], Some(Content::Single(draft)));
        app.history(true, false);
        assert_eq!(app.workspace.secondary, Some(app.right));
        app.history(true, true);
        assert_eq!(app.workspace.editor_mode(true), Some(View::Document));
        assert_eq!(app.workspace.editor_mode(false), Some(View::Document));
    }

    #[test]
    fn match_split_header_restores_container_text_chosen_in_view_controls() {
        let mut app = Split::new();
        let draft = app.workspace.project.items[0].id;
        app.workspace.open_in_pane(Some(draft), false);
        app.workspace.set_preferred_group_view(false, View::Corkboard);
        app.frame(Vec::new());
        app.workspace.choose_editor_view(false, View::Document);

        app.match_from_first();
        assert_eq!(app.workspace.editor_mode(true), Some(View::Document));
        app.history(true, false);
        assert_eq!(app.workspace.secondary, Some(app.right));
        app.history(true, true);
        assert_eq!(app.workspace.editor_mode(true), Some(View::Document));
        assert_eq!(app.workspace.editor_mode(false), Some(View::Document));
    }

    #[test]
    fn match_split_header_drag_keeps_container_text_membership_in_receiving_outline() {
        let mut app = Split::new();
        let draft = app.workspace.project.items[0].id;
        app.workspace.open_in_pane(Some(draft), false);
        app.workspace.set_preferred_group_view(false, View::Corkboard);
        app.workspace.set_preferred_group_view(true, View::Outline);
        app.frame(Vec::new());
        app.workspace.choose_editor_view(false, View::Document);

        app.drag_from(false);
        assert_eq!(app.workspace.editor_mode(false), Some(View::Document));
        assert_eq!(app.workspace.editor_mode(true), Some(View::Outline));
        assert_eq!(app.workspace.outline_scope(true), Some(vec![draft]));
    }

    #[test]
    fn match_split_header_copies_combined_bodies_without_binder_selection() {
        let mut app = Split::new();
        let left = app.workspace.selected.unwrap();
        let items = vec![app.right, left];
        app.workspace.selection_content[1] = Some(Content::Combined(items.clone()));
        app.frame(Vec::new());

        app.match_from(true);
        assert_eq!(app.workspace.editor_mode(false), Some(View::Scrivenings));
        assert_eq!(app.workspace.formatting_editors.continuous[0], items);
        assert_eq!(app.workspace.sidebar_navigation_selection(), [left]);
        app.history(false, false);
        assert_eq!(app.workspace.selected, Some(left));
        assert_eq!(app.workspace.editor_mode(false), Some(View::Document));
        app.history(false, true);
        assert_eq!(app.workspace.formatting_editors.continuous[0], items);
        assert_eq!(app.workspace.sidebar_navigation_selection(), [left]);
    }

    #[test]
    fn match_split_header_drag_renders_combined_items_in_receiving_mode() {
        let mut app = Split::new();
        let left = app.workspace.selected.unwrap();
        let items = vec![app.right, left];
        app.workspace.selection_content[1] = Some(Content::Combined(items.clone()));
        app.workspace.set_preferred_group_view(false, View::Outline);
        app.frame(Vec::new());

        app.drag_from(true);
        assert_eq!(app.workspace.editor_mode(false), Some(View::Outline));
        assert_eq!(app.workspace.outline_scope(false), Some(items));
        assert_eq!(app.workspace.editor_mode(true), Some(View::Scrivenings));
        assert_eq!(app.workspace.sidebar_navigation_selection(), [left]);
    }

    #[test]
    fn match_split_header_restores_compilable_overlays_with_same_base_through_history() {
        let mut app = Split::new();
        let left = app.workspace.selected.unwrap();
        let source = Selection {
            items: vec![app.right, left],
            view: View::Scrivenings,
        };
        let previous = Selection {
            items: vec![app.right],
            view: View::Outline,
        };
        app.workspace.selection_content[0] = Some(Content::Compilable(source.clone()));
        app.workspace.selection_content[1] = Some(Content::Compilable(previous.clone()));
        app.frame(Vec::new());

        app.match_from_first();
        assert_eq!(app.workspace.secondary, Some(app.right));
        assert_eq!(app.workspace.formatting_editors.continuous[1], source.items);
        let history_len = app.workspace.histories[1].back.len();
        app.match_from_first();
        assert_eq!(app.workspace.histories[1].back.len(), history_len);
        app.history(true, false);
        assert_eq!(app.workspace.flat_selection(true), Some(&previous));
        app.history(true, true);
        assert_eq!(app.workspace.flat_selection(true), Some(&source));
        assert_eq!(app.workspace.flat_selection(false), Some(&source));
    }

    #[test]
    fn match_split_header_uses_loaded_item_when_sidebar_selection_is_detached() {
        let mut app = Split::new();
        let left = app.workspace.selected.unwrap();
        let ids = [left, app.right];
        app.workspace
            .set_binder_routing(scribbler::preferences::SidebarRouting::Neither);
        app.workspace
            .select_binder_row(left, egui::Modifiers::NONE, &ids);
        app.workspace
            .select_binder_row(app.right, egui::Modifiers::SHIFT, &ids);
        assert_eq!(app.workspace.sidebar_navigation_selection(), ids);
        app.frame(Vec::new());

        app.match_from_first();
        assert_eq!(app.workspace.secondary, Some(left));
        assert_eq!(app.workspace.editor_mode(true), Some(View::Document));
        assert_eq!(app.workspace.sidebar_navigation_selection(), ids);
    }
}
