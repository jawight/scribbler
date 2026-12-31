use crate::{Workspace, board_view, scrivenings, text_group_navigation::View};
use eframe::egui::{self, Color32, Key, Modifiers};
use scribbler::project::Kind;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct EditorLock {
    pub panes: [bool; 2],
    pub binder_target: Option<bool>,
    pub open_non_group_in_other: bool,
    pub group_selection_routes: [GroupSelectionRoute; 2],
    pub scrivenings_jump: [Option<Uuid>; 2],
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum GroupSelectionRoute {
    #[default]
    None,
    OtherEditor,
    Copyholder,
}

pub(super) fn group_selection_footer_id(ui: &egui::Ui, second: bool) -> egui::Id {
    ui.make_persistent_id(("group selection destination", second))
}

pub(super) fn lock_shade(dark: bool) -> Color32 {
    Color32::from_gray(if dark { 60 } else { 214 })
}

impl Workspace {
    pub(super) fn toggle_content_lock_shortcut(&mut self, ctx: &egui::Context) {
        let command = if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD
        } else {
            Modifiers::COMMAND
        };
        if super::reference_panels::take_shortcut(ctx, Modifiers::ALT | command, Key::L) {
            self.toggle_content_lock(self.active_secondary);
        }
    }

    fn toggle_content_lock(&mut self, second: bool) {
        if self.pane_location(second).is_some() {
            let locked = &mut self.editor_lock.panes[usize::from(second)];
            *locked = !*locked;
        }
    }

    pub(super) fn editor_lock_menu(&mut self, ui: &mut egui::Ui, second: bool) {
        let locked = self.editor_lock.panes[usize::from(second)];
        if ui
            .add_enabled(
                self.pane_location(second).is_some(),
                egui::Button::selectable(locked, "Lock in Place   ⌥⌘L"),
            )
            .clicked()
        {
            self.toggle_content_lock(second);
            ui.close();
        }
        self.group_view_lock_menu(ui, second);
        self.group_selection_routing_menu(ui, second);
        if self.secondary.is_some() {
            let label = if self.inspector_pane.is_some() {
                "Unlock Inspector from Editor"
            } else {
                "Lock Inspector to Editor"
            };
            if ui.button(label).clicked() {
                self.toggle_inspector_binding(second);
                ui.close();
            }
        }
    }

    pub(super) fn toggle_inspector_binding(&mut self, second: bool) {
        if self.secondary.is_some() {
            self.inspector_pinned = None;
            self.inspector_pane = self.inspector_pane.is_none().then_some(second);
        }
    }

    pub(super) fn clear_navigation_options(&mut self) {
        self.editor_lock = Default::default();
        self.link_selection = false;
        self.reset_sidebar_routing();
        for history in &mut self.histories {
            history.preserve_binder_selection = false;
        }
        self.inspector_pane = None;
        self.inspector_pinned = None;
        self.store_binder_routing();
    }

    fn group_selection_routing_menu(&mut self, ui: &mut egui::Ui, second: bool) {
        ui.menu_button("Group Selection Opens In", |ui| {
            let route = &mut self.editor_lock.group_selection_routes[usize::from(second)];
            for (choice, label, available) in [
                (GroupSelectionRoute::None, "None", true),
                (
                    GroupSelectionRoute::OtherEditor,
                    "Other Editor",
                    self.secondary.is_some(),
                ),
                (
                    GroupSelectionRoute::Copyholder,
                    "Copyholder",
                    self.copyholders.is_open(second),
                ),
            ] {
                if ui
                    .add_enabled(available, egui::Button::selectable(*route == choice, label))
                    .clicked()
                {
                    *route = choice;
                    ui.close();
                }
            }
        });
    }

    pub(super) fn group_selection_footer(&mut self, ui: &mut egui::Ui, second: bool) {
        let footer = group_selection_footer_id(ui, second);
        egui::Panel::bottom(footer).show_inside(ui, |ui| {
            let peer = self.secondary.is_some();
            let copyholder = self.copyholders.is_open(second);
            let route = &mut self.editor_lock.group_selection_routes[usize::from(second)];
            let label = match *route {
                GroupSelectionRoute::None => "Route Selection: Off",
                GroupSelectionRoute::OtherEditor => "Route Selection: Other Editor",
                GroupSelectionRoute::Copyholder => "Route Selection: Copyholder",
            };
            let response = ui.add_enabled(peer || copyholder, egui::Button::new(label));
            if response.clicked() {
                response.request_focus();
                *route = match *route {
                    GroupSelectionRoute::None if peer => GroupSelectionRoute::OtherEditor,
                    GroupSelectionRoute::None | GroupSelectionRoute::OtherEditor if copyholder => {
                        GroupSelectionRoute::Copyholder
                    }
                    _ => GroupSelectionRoute::None,
                };
                ui.ctx().request_repaint();
            }
            let focused = response.has_focus();
            ui.data_mut(|data| data.insert_temp(footer, focused));
        });
    }

    pub(super) fn route_group_selection(&mut self, id: Uuid, origin: bool) -> bool {
        match self.editor_lock.group_selection_routes[usize::from(origin)] {
            GroupSelectionRoute::None => return false,
            GroupSelectionRoute::OtherEditor if self.secondary.is_some() => {
                let active = self.active_secondary;
                if origin {
                    self.with_preserved_binder_selection(|workspace| {
                        if workspace
                            .open_automatic_editor_item(id, false, Some(true))
                            .is_some()
                        {
                            workspace.histories[0].preserve_binder_selection = true;
                        }
                    });
                } else {
                    self.open_automatic_editor_item(id, true, Some(false));
                }
                self.active_secondary = active;
            }
            GroupSelectionRoute::Copyholder
                if self.copyholders.is_open(origin)
                    && self
                        .project
                        .get(id)
                        .is_some_and(|item| item.kind == Kind::Text) =>
            {
                self.copyholders
                    .load(origin, id, self.secondary.is_some(), self.stacked);
            }
            GroupSelectionRoute::OtherEditor | GroupSelectionRoute::Copyholder => return false,
        }
        true
    }

    pub(super) fn route_remembered_group_selection(&mut self, group: Uuid, origin: bool) {
        let Some(item) = self.project.get(group) else {
            return;
        };
        use crate::text_group_navigation::View;
        if !matches!(
            self.single_item_view(item, origin),
            View::Corkboard | View::Outline
        ) {
            return;
        }
        if let Some(selected) = self.board.remembered_selection(group, origin)
            && scribbler::project_search::ancestor_path(&self.project, selected)
                .is_some_and(|ancestors| ancestors.contains(&group))
        {
            self.route_group_selection(selected, origin);
        }
    }

    pub(super) fn automatic_editor_target(
        &self,
        target: bool,
        origin: Option<bool>,
        allow_fallback: bool,
    ) -> Option<bool> {
        if !self.editor_lock.panes[usize::from(target)] {
            return Some(target);
        }
        (allow_fallback
            && self.secondary.is_some()
            && !self.editor_lock.panes[usize::from(!target)]
            && origin != Some(!target))
        .then_some(!target)
    }

    pub(super) fn open_automatic_editor_item(
        &mut self,
        id: Uuid,
        target: bool,
        origin: Option<bool>,
    ) -> Option<bool> {
        let destination = self.automatic_editor_target(target, origin, true)?;
        let active = self.active_secondary;
        self.open_in_pane(Some(id), destination);
        if destination != target {
            self.active_secondary = active;
        }
        Some(destination)
    }

    pub(super) fn reveal_inside_locked_editor(&mut self, id: Uuid, second: bool) -> bool {
        let pane = usize::from(second);
        if !self.editor_lock.panes[pane] {
            return false;
        }
        let Some(group) = self
            .pane_location(second)
            .filter(|location| location.selection.is_empty())
            .and_then(|location| self.project.get(location.primary))
            .filter(|group| self.item_can_lock_group_view(group))
        else {
            return false;
        };
        let view = self.single_item_view(group, second);
        if view == View::Scrivenings {
            let sections =
                scrivenings::sections(group, self.preferences.scrivenings.include_group_text);
            if sections.iter().any(|section| section.id == id) {
                self.editor_lock.scrivenings_jump[pane] = Some(id);
                return true;
            }
        } else if view == View::Corkboard && board_view::BoardView::contains_card(
            &self.board,
            &self.project,
            group,
            second,
            id,
        ) {
            self.board.reveal_card(second, id);
            return true;
        }
        false
    }

    pub(super) fn open_editor_header_drop(&mut self, id: Uuid, second: bool) {
        if self.project.get(id).is_some() {
            self.open_in_pane(Some(id), second);
        }
    }

    pub(super) fn open_manual_bookmark(&mut self, id: Uuid, second: bool) -> bool {
        if self.editor_lock.panes[usize::from(second)] {
            return false;
        }
        self.open_in_pane(Some(id), second);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BinderDrag, TreeAction, collection_editor::SidebarRouting};
    use scribbler::{organization::ReferenceTarget, preferences::WorkspaceLayout, project::Item};

    fn workspace() -> (Workspace, Uuid, Uuid, Uuid, Uuid) {
        let mut workspace = Workspace::blank();
        let initial = workspace.selected.unwrap();
        let mut group = Item::new("Group", Kind::Folder);
        let child = Item::new("Group member", Kind::Text);
        let unrelated = Item::new("Unrelated", Kind::Text);
        let (group_id, child_id, unrelated_id) = (group.id, child.id, unrelated.id);
        group.children.push(child);
        workspace.project.items[0]
            .children
            .extend([group, unrelated]);
        (workspace, initial, group_id, child_id, unrelated_id)
    }

    fn text_position(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
    }

    fn pointer(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn click(
        pos: egui::Pos2,
        button: egui::PointerButton,
        mut run: impl FnMut(Vec<egui::Event>) -> egui::FullOutput,
    ) -> egui::FullOutput {
        run(vec![
            egui::Event::PointerMoved(pos),
            pointer(pos, button, true),
        ]);
        run(vec![pointer(pos, button, false)])
    }

    #[test]
    fn editor_lock_in_place_a01_single_editor_and_indicators() {
        let (mut workspace, initial, _, _, unrelated) = workspace();
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut modifiers = Modifiers::ALT | Modifiers::COMMAND;
        modifiers.mac_cmd = cfg!(target_os = "macos");
        let _ = ctx.run_ui(
            egui::RawInput {
                // The key and modifier releases can arrive in the same frame.
                modifiers: Modifiers::NONE,
                events: vec![egui::Event::Key {
                    key: Key::L,
                    physical_key: Some(Key::L),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |_| workspace.toggle_content_lock_shortcut(&ctx),
        );
        assert_eq!(workspace.editor_lock.panes, [true, false]);
        let run = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.pane_navigation(ui, false);
                },
            )
        };
        let mut icon = None;
        for dark in [false, true] {
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            let output = run(&mut workspace, vec![]);
            assert!(output.shapes.iter().any(|shape|
                matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == lock_shade(dark))));
            icon = text_position(&output, "🔒");
            assert!(icon.is_some());
        }
        assert!(lock_shade(false).r() < egui::Visuals::light().panel_fill.r());
        assert!(lock_shade(true).r() > egui::Visuals::dark().panel_fill.r());

        workspace.select_binder_row(unrelated, Modifiers::NONE, &[]);
        assert_eq!(workspace.selected, Some(initial));
        assert_eq!(workspace.detached_binder_anchor, Some(unrelated));
        let icon = icon.unwrap();
        click(icon, egui::PointerButton::Primary, |events| {
            run(&mut workspace, events)
        });
        assert!(workspace.editor_lock.panes[0]);
        click(icon, egui::PointerButton::Secondary, |events| {
            run(&mut workspace, events)
        });
        let menu = run(&mut workspace, vec![]);
        let toggle = text_position(&menu, "Lock in Place   ⌥⌘L").expect("header context menu");
        click(toggle, egui::PointerButton::Primary, |events| {
            run(&mut workspace, events)
        });
        assert!(!workspace.editor_lock.panes[0]);
        workspace.select_binder_row(unrelated, Modifiers::NONE, &[]);
        assert_eq!(workspace.selected, Some(unrelated));
    }

    #[test]
    fn gvl_header_menu_updates_group_mode_without_changing_lock_in_place() {
        let (mut workspace, _, group, _, _) = workspace();
        workspace.open_in_pane(Some(group), false);
        workspace.editor_lock.panes[0] = true;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let run = |workspace: &mut Workspace, events| {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                workspace.pane_navigation(ui, false);
            })
        };
        let icon = text_position(&run(&mut workspace, vec![]), "🔒").unwrap();
        click(icon, egui::PointerButton::Secondary, |events| run(&mut workspace, events));
        let menu = run(&mut workspace, vec![]);
        let toggle = text_position(&menu, "Lock Group View Mode").unwrap();
        click(toggle, egui::PointerButton::Primary, |events| run(&mut workspace, events));
        assert_eq!(workspace.project.get(group).unwrap().locked_group_view, Some(View::Corkboard));
        assert!(workspace.editor_lock.panes[0]);
    }

    #[test]
    fn binder_routing_matrix_preserves_active_editor_and_inactive_content() {
        use SidebarRouting::*;
        for stacked in [false, true] {
            for (route, targets) in [
                (Active, [[true, false], [false, true]]),
                (Opposite, [[false, true], [true, false]]),
                (Primary, [[true, false]; 2]),
                (Other, [[false, true]; 2]),
                (Both, [[true, true]; 2]),
                (Neither, [[false, false]; 2]),
            ] {
                for (second, targets) in [false, true].into_iter().zip(targets) {
                    let (mut workspace, initial, group, _, unrelated) = workspace();
                    workspace.open_in_pane(Some(group), true);
                    workspace.active_secondary = second;
                    workspace.stacked = stacked;
                    workspace.collections.routing = route;
                    assert_eq!(
                        [false, true].map(|pane| workspace.binder_target_indicator(pane)),
                        targets
                    );
                    workspace.select_binder_row(
                        unrelated,
                        Modifiers::NONE,
                        &[initial, group, unrelated],
                    );
                    assert_eq!(workspace.active_secondary, second);
                    assert_eq!(
                        workspace.selected,
                        Some(if targets[0] { unrelated } else { initial })
                    );
                    assert_eq!(
                        workspace.secondary,
                        Some(if targets[1] { unrelated } else { group })
                    );
                    if targets[0] {
                        assert_eq!(workspace.binder_anchor, Some(unrelated));
                    } else {
                        assert_eq!(workspace.detached_binder_anchor, Some(unrelated));
                    }
                    if route == Neither {
                        workspace.apply_tree_action(TreeAction::OpenFirst(unrelated));
                        assert_eq!(workspace.selected, Some(unrelated));
                        assert_eq!(workspace.secondary, Some(group));
                    }
                }
            }
        }
    }

    #[test]
    fn binder_routing_both_preserves_each_editors_group_view() {
        use crate::text_group_navigation::View;
        let (mut workspace, _, group, child, _) = workspace();
        workspace.open_in_pane(Some(child), true);
        workspace.cards = false;
        workspace.continuous[1] = true;
        workspace.apply_tree_action(TreeAction::BinderRouting(SidebarRouting::Both));
        workspace.select_binder_row(group, Modifiers::NONE, &[]);
        assert_eq!(workspace.selected, Some(group));
        assert_eq!(workspace.secondary, Some(group));
        let group = workspace.project.get(group).unwrap();
        assert_eq!(workspace.single_item_view(group, false), View::Outline);
        assert_eq!(workspace.single_item_view(group, true), View::Scrivenings);
    }

    #[test]
    fn binder_routing_diverts_only_leaves_and_history_keeps_its_pane() {
        for (route, destination) in [
            (SidebarRouting::Primary, true),
            (SidebarRouting::Other, false),
            (SidebarRouting::Both, true),
        ] {
            let (mut workspace, initial, group, child, unrelated) = workspace();
            let empty = Item::new("Empty folder", Kind::Folder);
            let empty_id = empty.id;
            workspace.project.items[0].children.push(empty);
            workspace.open_in_pane(Some(child), true);
            workspace.collections.routing = route;
            workspace.editor_lock.open_non_group_in_other = true;
            assert_eq!(workspace.binder_diversion_target(), Some(destination));
            workspace.select_binder_row(group, Modifiers::NONE, &[]);
            let group_result = match route {
                SidebarRouting::Primary => (Some(group), Some(child)),
                SidebarRouting::Other => (Some(initial), Some(group)),
                _ => (Some(group), Some(group)),
            };
            assert_eq!((workspace.selected, workspace.secondary), group_result);
            workspace.select_binder_row(empty_id, Modifiers::NONE, &[]);
            workspace.select_binder_row(unrelated, Modifiers::NONE, &[]);
            assert_eq!(
                workspace.pane_location(destination).unwrap().primary,
                unrelated
            );
            let untouched = workspace.pane_location(!destination);
            workspace.step_pane_history(destination, false);
            assert_ne!(
                workspace.pane_location(destination).unwrap().primary,
                unrelated
            );
            assert_eq!(workspace.pane_location(!destination), untouched);

            let second_before_link = workspace.secondary;
            assert!(workspace.open_editor_link(
                &egui::Context::default(),
                ReferenceTarget::Item(unrelated),
                false,
            ));
            assert_eq!(workspace.selected, Some(unrelated));
            assert_eq!(workspace.secondary, second_before_link);
        }
    }

    #[test]
    fn binder_routing_round_trips_for_a_project_and_resets_on_reopen() {
        let (mut workspace, _, group, _, _) = workspace();
        let directory = std::env::temp_dir().join(format!("scribbler-routing-{}", Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("Routing.scbr");
        let preferences_path = directory.join("preferences.json");
        workspace.preferences_path = Some(preferences_path.clone());
        workspace.open_in_pane(Some(group), true);
        workspace.set_binder_routing(SidebarRouting::Opposite);
        assert!(workspace.save_project_at(path.clone(), false, false));
        workspace.editor_lock.open_non_group_in_other = true;
        workspace.store_binder_routing();
        let preferences = || scribbler::preferences::Preferences::read(&preferences_path).unwrap();
        let mut reopened = Workspace::blank();
        reopened.preferences = preferences();
        reopened.preferences_path = Some(preferences_path.clone());
        let project = scribbler::project::Project::read(&path).unwrap();
        reopened.load(project.clone(), path.clone());
        assert!(reopened.collections.routing == SidebarRouting::Opposite);
        assert!(reopened.editor_lock.open_non_group_in_other);
        reopened.clear_navigation_options();
        let mut fresh = Workspace::blank();
        fresh.preferences = preferences();
        fresh.load(project, path);
        assert!(fresh.collections.routing == SidebarRouting::Active);
        assert!(!fresh.editor_lock.open_non_group_in_other);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn binder_routing_remembers_selected_subgroup_in_outline_and_corkboard() {
        for cards in [false, true] {
            let (mut workspace, initial, group, child, unrelated) = workspace();
            let subgroup = Item::new("Nested group", Kind::Folder);
            let subgroup_id = subgroup.id;
            workspace
                .project
                .get_mut(group)
                .unwrap()
                .children
                .push(subgroup);
            workspace.open_in_pane(Some(initial), true);
            workspace.active_secondary = false;
            workspace.cards = cards;
            workspace.collections.routing = SidebarRouting::Primary;
            workspace.editor_lock.open_non_group_in_other = true;
            workspace.editor_lock.group_selection_routes[0] = GroupSelectionRoute::OtherEditor;
            workspace.select_binder_row(group, Modifiers::NONE, &[]);
            let ctx = egui::Context::default();
            let run = |workspace: &mut Workspace, events| {
                ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        workspace.editor_content(ui, false);
                    },
                )
            };
            for (selected, title) in [(child, "Group member"), (subgroup_id, "Nested group")] {
                let output = run(&mut workspace, vec![]);
                let title_position = text_position(&output, title).expect("group item");
                let position = if cards {
                    title_position
                } else {
                    output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == "Select" => {
                                Some(text.visual_bounding_rect().center())
                            }
                            _ => None,
                        })
                        .min_by(|left, right| {
                            (left.y - title_position.y)
                                .abs()
                                .total_cmp(&(right.y - title_position.y).abs())
                        })
                        .expect("outline selection button")
                };
                click(position, egui::PointerButton::Primary, |events| {
                    run(&mut workspace, events)
                });
                assert_eq!(
                    workspace.secondary,
                    Some(selected),
                    "cards={cards}, {title}"
                );
                workspace.open_in_pane(Some(unrelated), false);
                workspace.open_in_pane(Some(initial), true);
                workspace.select_binder_row(group, Modifiers::NONE, &[]);
                assert_eq!(workspace.selected, Some(group));
                assert_eq!(workspace.secondary, Some(selected));
            }
        }
    }

    #[test]
    fn edit_navigation_history_and_active_shortcut_keep_peer_location() {
        let (mut workspace, a, peer, b, c) = workspace();
        workspace.project.get_mut(a).unwrap().title = "History A".into();
        workspace.project.get_mut(b).unwrap().title = "History B".into();
        workspace.project.get_mut(c).unwrap().title = "History C".into();
        workspace.open_in_pane(Some(peer), true);
        workspace.open_in_pane(Some(b), false);
        workspace.open_in_pane(Some(c), false);
        workspace.active_secondary = false;
        let ctx = egui::Context::default();
        let run = |workspace: &mut Workspace, events, modifiers| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ui| {
                    workspace.active_pane_history_shortcuts(ui.ctx());
                    egui::Panel::top("edit navigation toolbar").show_inside(ui, |ui| {
                        ui.menu_button("Edit", |ui| workspace.edit_toolbar_commands(ui));
                    });
                    egui::CentralPanel::default().show_inside(ui, |ui| workspace.editor(ui, false));
                    workspace.finish_focus_navigation(ui.ctx());
                },
            )
        };
        run(&mut workspace, vec![], Modifiers::NONE);
        ctx.memory_mut(|memory| memory.request_focus(scrivenings::body_id(c, false)));
        for label in ["Edit", "Navigation", "Back"] {
            let output = run(&mut workspace, vec![], Modifiers::NONE);
            click(
                text_position(&output, label).unwrap(),
                egui::PointerButton::Primary,
                |events| run(&mut workspace, events, Modifiers::NONE),
            );
        }
        assert_eq!(
            (workspace.selected, workspace.secondary),
            (Some(b), Some(peer))
        );
        assert!(ctx.memory(|memory| memory.has_focus(scrivenings::body_id(b, false))));
        run(
            &mut workspace,
            vec![egui::Event::Key {
                key: Key::CloseBracket,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
            // The Command key can be released before the frame consumes the bracket press.
            Modifiers::NONE,
        );
        assert_eq!(
            (workspace.selected, workspace.secondary),
            (Some(c), Some(peer))
        );
        workspace.open_in_pane(Some(peer), false);
        assert!(workspace.histories[0].forward.is_empty());
    }

    #[test]
    fn group_selection_routing_footer_arrows_and_history_preserve_binder() {
        let (mut workspace, initial, _, _, unrelated) = workspace();
        let draft = workspace.project.items[0].id;
        let research = workspace.project.items[1].id;
        workspace.cards = false;
        workspace.secondary_cards = false;
        workspace.open_in_pane(Some(research), false);
        workspace.open_in_pane(Some(draft), true);
        let ctx = egui::Context::default();
        let run = |workspace: &mut Workspace, second, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 620.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| workspace.editor_content(ui, second),
            )
        };
        let toggle = |workspace: &mut Workspace, second, label| {
            let output = run(workspace, second, vec![]);
            let button = text_position(&output, label).expect("routing footer");
            click(button, egui::PointerButton::Primary, |events| {
                run(workspace, second, events)
            });
        };
        toggle(&mut workspace, false, "Route Selection: Off");
        assert!(
            workspace.editor_lock.group_selection_routes
                == [GroupSelectionRoute::OtherEditor, GroupSelectionRoute::None,]
        );
        toggle(&mut workspace, false, "Route Selection: Other Editor");
        assert!(workspace.editor_lock.group_selection_routes == [GroupSelectionRoute::None; 2]);
        assert_eq!(workspace.selected, Some(research));

        workspace.project.items[0]
            .children
            .retain(|item| [initial, unrelated].contains(&item.id));
        toggle(&mut workspace, true, "Route Selection: Off");
        let output = run(&mut workspace, true, vec![]);
        let first = text_position(&output, "Select").expect("first row selector");
        click(first, egui::PointerButton::Primary, |events| {
            run(&mut workspace, true, events)
        });
        assert_eq!(workspace.selected, Some(initial));
        let arrow = |workspace: &mut Workspace, key| {
            run(
                workspace,
                true,
                vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
        };
        arrow(&mut workspace, Key::ArrowDown);
        assert_eq!(workspace.selected, Some(unrelated));
        arrow(&mut workspace, Key::ArrowUp);
        assert_eq!(workspace.selected, Some(initial));
        toggle(&mut workspace, true, "Route Selection: Other Editor");
        arrow(&mut workspace, Key::ArrowDown);
        assert_eq!(
            workspace.board.remembered_selection(draft, true),
            Some(unrelated)
        );
        assert_eq!(workspace.selected, Some(initial));
        assert_eq!(workspace.secondary, Some(draft));
        for target in [unrelated, initial, research] {
            workspace.step_pane_history(false, false);
            assert_eq!(workspace.selected, Some(target));
            assert_eq!(workspace.detached_binder_selection, [research]);
        }
    }

    #[test]
    fn navigation_reset_is_project_local_and_inspector_follows_focus() {
        let (mut workspace, initial, group, child, unrelated) = workspace();
        workspace.open_in_pane(Some(group), true);
        workspace.toggle_inspector_binding(false);
        workspace.collections.routing = SidebarRouting::Primary;
        workspace.editor_lock.open_non_group_in_other = true;
        workspace.editor_lock.panes = [true, true];
        workspace.editor_lock.group_selection_routes = [
            GroupSelectionRoute::Copyholder,
            GroupSelectionRoute::OtherEditor,
        ];
        workspace.preferences.binder_selection_does_nothing = true;
        workspace.link_selection = true;
        workspace.active_secondary = true;
        assert_eq!(workspace.inspector_target(), Some(initial));
        for _ in 0..2 {
            workspace.clear_navigation_options();
        }
        assert_eq!(workspace.editor_lock.panes, [false; 2]);
        assert!(workspace.editor_lock.group_selection_routes == [GroupSelectionRoute::None; 2]);
        assert!(!workspace.editor_lock.open_non_group_in_other);
        assert!(!workspace.link_selection);
        assert!(workspace.preferences.binder_selection_does_nothing);
        assert_eq!(workspace.inspector_target(), Some(group));
        workspace.select_binder_row(child, Modifiers::NONE, &[]);
        assert_eq!(workspace.secondary, Some(child));
        workspace.active_secondary = false;
        workspace.select_binder_row(unrelated, Modifiers::NONE, &[]);
        assert_eq!(workspace.inspector_target(), Some(unrelated));
        assert_eq!(workspace.secondary, Some(child));
        workspace.close_split();
        workspace.editor_lock.panes[0] = true;
        workspace.clear_navigation_options();
        workspace.select_binder_row(group, Modifiers::NONE, &[]);
        assert_eq!(workspace.selected, Some(group));
        assert_eq!(workspace.secondary, None);
    }

    #[test]
    fn editor_lock_in_place_a02_split_fallback_and_routing_precedence() {
        let (mut workspace, initial, group, child, unrelated) = workspace();
        workspace.open_in_pane(Some(group), true);
        workspace.active_secondary = false;
        workspace.toggle_content_lock(false);
        let choose =
            |workspace: &mut Workspace, id| workspace.select_binder_row(id, Modifiers::NONE, &[]);
        choose(&mut workspace, unrelated);
        assert_eq!(
            (workspace.selected, workspace.secondary),
            (Some(initial), Some(unrelated))
        );
        assert!(!workspace.active_secondary);
        assert_eq!(workspace.editor_lock.binder_target, Some(true));
        assert_eq!(workspace.detached_binder_anchor, Some(unrelated));
        workspace.preferences.binder_selection_does_nothing = true;
        choose(&mut workspace, child);
        assert_eq!(workspace.secondary, Some(unrelated));
        assert_eq!(workspace.editor_lock.binder_target, Some(false));
        assert_eq!(workspace.detached_binder_anchor, Some(child));
        assert!(!workspace.active_secondary);

        workspace.preferences.binder_selection_does_nothing = false;
        workspace.toggle_content_lock(true);
        assert_eq!(workspace.editor_lock.panes, [true, true]);
        choose(&mut workspace, group);
        assert_eq!(
            (workspace.selected, workspace.secondary),
            (Some(initial), Some(unrelated))
        );

        workspace.toggle_content_lock(true);
        workspace.collections.routing = SidebarRouting::Primary;
        workspace.active_secondary = true;
        choose(&mut workspace, child);
        assert!(workspace.active_secondary);
        assert_eq!(workspace.secondary, Some(child));
        assert_eq!(workspace.editor_lock.binder_target, Some(true));
        assert_eq!(workspace.detached_binder_anchor, Some(child));
        assert_eq!(
            workspace.automatic_editor_target(false, Some(true), true),
            None
        );
        workspace.collections.routing = SidebarRouting::Both;
        workspace.preferences.binder_selection_does_nothing = true;
        choose(&mut workspace, group);
        assert_eq!(
            (workspace.selected, workspace.secondary),
            (Some(initial), Some(group))
        );
        assert_eq!(workspace.editor_lock.panes, [true, false]);
        assert!(workspace.active_secondary);
        assert_eq!(workspace.detached_binder_anchor, Some(group));

        workspace.collections.routing = SidebarRouting::Primary;
        workspace.editor_lock.open_non_group_in_other = true;
        choose(&mut workspace, unrelated);
        assert_eq!(
            (workspace.selected, workspace.secondary),
            (Some(initial), Some(unrelated))
        );
        assert_eq!(workspace.editor_lock.binder_target, Some(true));
    }

    #[test]
    fn editor_lock_in_place_a03_in_group_navigation_and_deliberate_release() {
        let (mut workspace, initial, group, child, unrelated) = workspace();
        let ctx = egui::Context::default();
        let choose =
            |workspace: &mut Workspace, id| workspace.select_binder_row(id, Modifiers::NONE, &[]);
        workspace.open_in_pane(Some(group), false);
        workspace.toggle_content_lock(false);
        for continuous in [false, true] {
            workspace.continuous[0] = continuous;
            choose(&mut workspace, child);
            let _ = ctx.run_ui(Default::default(), |ui| workspace.editor_content(ui, false));
            if continuous {
                assert_eq!(workspace.scrivenings_sessions[0].current, Some(child));
                assert_eq!(workspace.editor_lock.scrivenings_jump[0], None);
            } else {
                assert_eq!(workspace.board.selected_card(false), Some(child));
            }
            assert_eq!(workspace.selected, Some(group));
            assert!(workspace.editor_lock.panes[0]);
            choose(&mut workspace, unrelated);
            assert_eq!(workspace.selected, Some(group));
            assert!(workspace.editor_lock.panes[0]);
        }
        workspace.step_pane_history(false, false);
        assert_eq!(workspace.selected, Some(initial));
        assert!(!workspace.editor_lock.panes[0]);

        workspace.toggle_content_lock(false);
        let run = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.pane_navigation(ui, false);
                },
            )
        };
        let output = run(&mut workspace, vec![]);
        let icon = text_position(&output, "🔒").unwrap();
        run(
            &mut workspace,
            vec![
                egui::Event::PointerMoved(icon),
                pointer(icon, egui::PointerButton::Primary, true),
            ],
        );
        egui::DragAndDrop::set_payload(
            &ctx,
            BinderDrag {
                source: ctx.viewport_id(),
                ids: vec![unrelated],
            },
        );
        run(
            &mut workspace,
            vec![pointer(icon, egui::PointerButton::Primary, false)],
        );
        assert_eq!(workspace.selected, Some(unrelated));
        assert!(!workspace.editor_lock.panes[0]);

        workspace.toggle_content_lock(false);
        assert!(workspace.open_editor_link(&ctx, ReferenceTarget::Item(group), false));
        assert_eq!(workspace.selected, Some(group));
        assert!(!workspace.editor_lock.panes[0]);
        workspace.toggle_content_lock(false);
        workspace.apply_tree_action(TreeAction::OpenSecond(child));
        assert_eq!(workspace.secondary, Some(child));
        workspace.toggle_content_lock(true);
        workspace.apply_tree_action(TreeAction::OpenSecond(unrelated));
        assert_eq!(workspace.secondary, Some(unrelated));
        assert!(!workspace.editor_lock.panes[1]);
        assert!(!workspace.open_manual_bookmark(unrelated, false));
        assert_eq!(workspace.selected, Some(group));
        assert!(workspace.editor_lock.panes[0]);
    }

    #[test]
    fn editor_lock_in_place_a04_inspector_binding_and_restoration() {
        let (mut workspace, initial, group, _, unrelated) = workspace();
        let ctx = egui::Context::default();
        workspace.open_in_pane(Some(group), true);
        workspace.toggle_inspector_binding(true);
        workspace.toggle_content_lock(true);
        workspace.active_secondary = false;
        assert_eq!(workspace.inspector_target(), Some(group));
        assert_eq!(workspace.selected, Some(initial));
        let run = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.pane_navigation(ui, true);
                },
            )
        };
        let output = run(&mut workspace, vec![]);
        let indicator = text_position(&output, "i").expect("bound editor indicator");
        click(indicator, egui::PointerButton::Primary, |events| {
            run(&mut workspace, events)
        });
        assert_eq!(workspace.inspector_pane, None);
        assert!(workspace.editor_lock.panes[1]);
        assert_eq!(workspace.inspector_target(), Some(initial));

        workspace.toggle_inspector_binding(false);
        workspace.open_in_pane(Some(unrelated), false);
        workspace.active_secondary = true;
        assert_eq!(workspace.inspector_target(), Some(unrelated));
        let layout = workspace.current_layout();
        let layout: WorkspaceLayout =
            serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        workspace.close_split();
        assert_eq!(workspace.inspector_pane, None);
        assert_eq!(workspace.editor_lock.panes, [false, false]);
        workspace.restore_layout(layout);
        workspace.clear_navigation_options();
        assert_eq!(workspace.editor_lock.panes, [false, false]);
        workspace.restore_layout(layout);
        assert_eq!(workspace.editor_lock.panes, [false, true]);

        workspace.load(workspace.project.clone(), "reopened.scbr".into());
        assert_eq!(workspace.editor_lock.panes, [false, false]);
        assert_eq!(workspace.inspector_pane, None);
    }
}
