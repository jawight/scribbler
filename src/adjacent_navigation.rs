use eframe::egui::{self, Id, Key, Modifiers};
use scribbler::project::Kind;
use uuid::Uuid;

use crate::{Workspace, scrivenings, tr};

#[derive(Clone, Copy)]
enum Destination {
    Editor(bool),
    Copyholder(bool),
}

#[derive(Clone, Copy)]
pub(super) enum NavigationCommand {
    Back,
    Forward,
    PreviousDocument,
    NextDocument,
}

impl NavigationCommand {
    pub(super) const ALL: [Self; 4] = [
        Self::Back,
        Self::Forward,
        Self::PreviousDocument,
        Self::NextDocument,
    ];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Back => "Back",
            Self::Forward => "Forward",
            Self::PreviousDocument => "Previous Document",
            Self::NextDocument => "Next Document",
        }
    }

    pub(super) fn shortcut(self) -> &'static str {
        match self {
            Self::Back => "⌘[",
            Self::Forward => "⌘]",
            Self::PreviousDocument => "⌥⌘↑",
            Self::NextDocument => "⌥⌘↓",
        }
    }
}

const ADJACENT_COMMANDS: [NavigationCommand; 2] = [
    NavigationCommand::PreviousDocument,
    NavigationCommand::NextDocument,
];

impl Workspace {
    fn adjacent_documents(&self, destination: Destination) -> [Option<Uuid>; 2] {
        let current = match destination {
            Destination::Editor(second) => self.scrivenings_sessions[usize::from(second)]
                .current
                .or_else(|| self.pane_location(second).map(|location| location.primary)),
            Destination::Copyholder(second) => self.copyholders.navigation_item(second),
        };
        let Some(current) = current else {
            return [None, None];
        };
        let order = self.sidebar_navigation_order();
        let Some(index) = order.iter().position(|id| *id == current) else {
            return [None, None];
        };
        [
            index.checked_sub(1).and_then(|prior| order.get(prior)),
            order.get(index + 1),
        ]
        .map(|id| {
            id.copied().filter(|id| match destination {
                Destination::Editor(_) => true,
                Destination::Copyholder(_) => crate::reference_panels::eligible(&self.project, *id),
            })
        })
    }

    pub(super) fn jump_to_displayed_scrivenings_item(
        &mut self,
        second: bool,
        document: Uuid,
    ) -> Option<Id> {
        let pane = usize::from(second);
        let session = &mut self.scrivenings_sessions[pane];
        if session.current.is_none()
            || !self.formatting_editors.previous_continuous[pane].contains(&document)
        {
            return None;
        }
        session.clear_spanning_selection();
        self.editor_lock.scrivenings_jump[pane] = Some(document);
        self.active_secondary = second;
        Some(scrivenings::body_id(document, second))
    }

    fn navigate_adjacent(
        &mut self,
        ctx: &egui::Context,
        destination: Destination,
        document: Uuid,
    ) -> Option<Id> {
        let is_text = self.project.get(document)?.kind == Kind::Text;
        let focus = match destination {
            Destination::Editor(second) => {
                if let Some(body) = self.jump_to_displayed_scrivenings_item(second, document) {
                    Some(body)
                } else {
                    self.open_in_pane(Some(document), second);
                    (is_text
                        && self.editor_mode(second)
                            == Some(crate::text_group_navigation::View::Document))
                    .then(|| scrivenings::body_id(document, second))
                }
            }
            Destination::Copyholder(second) => {
                self.copyholders.navigate_to(&self.project, second, document)
            }
        };
        if let Some(focus) = focus {
            ctx.memory_mut(|memory| memory.request_focus(focus));
        }
        ctx.request_repaint();
        focus
    }

    pub(super) fn adjacent_navigation_shortcuts(&mut self, ctx: &egui::Context) {
        let focused = self.copyholders.navigation_focus(ctx);
        self.copyholders.remember_navigation_focus(ctx, focused);
        let modifiers = Modifiers::ALT | Modifiers::COMMAND;
        let direction = ctx.input_mut(|input| {
            if !input.modifiers.matches_exact(modifiers) {
                return None;
            }
            [Key::ArrowUp, Key::ArrowDown]
                .iter()
                .position(|&key| input.consume_key(modifiers, key))
        });
        if let Some(direction) = direction {
            let destination = focused.map_or(
                Destination::Editor(self.active_secondary),
                Destination::Copyholder,
            );
            if let Some(document) = self.adjacent_documents(destination)[direction] {
                self.navigate_adjacent(ctx, destination, document);
            }
        }
    }

    pub(super) fn adjacent_navigation_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Go To", |ui| {
            self.selection_content_menu(ui);
            self.enclosing_group_menu(ui);
            let copyholder = self.copyholders.menu_navigation_focus(ui.ctx());
            let destination = copyholder
                .filter(|second| self.copyholders.navigation_item(*second).is_some())
                .map_or(
                    Destination::Editor(self.active_secondary),
                    Destination::Copyholder,
                );
            for (command, document) in ADJACENT_COMMANDS
                .into_iter()
                .zip(self.adjacent_documents(destination))
            {
                if ui
                    .add_enabled(
                        document.is_some(),
                        egui::Button::new(command.label()).shortcut_text(command.shortcut()),
                    )
                    .clicked()
                    && let Some(document) = document
                {
                    self.navigate_adjacent(ui.ctx(), destination, document);
                    ui.close();
                }
            }
            if let Some(second) = copyholder {
                self.copyholder_go_to_menu(ui, second);
            }
            self.editor_collections_menu(ui, self.active_secondary, "Collection");
            if copyholder.is_none() {
                self.project_go_to_menu(ui, self.active_secondary);
            }
        });
    }

    fn menu_destination(&self, ctx: &egui::Context) -> Destination {
        self.copyholders
            .menu_navigation_focus(ctx)
            .map_or(Destination::Editor(self.active_secondary), Destination::Copyholder)
    }

    pub(super) fn navigation_menu_state(&self, ctx: &egui::Context) -> [bool; 4] {
        let destination = self.menu_destination(ctx);
        let [previous, next] = self.adjacent_documents(destination);
        let [back, forward] = [false, true].map(|forward| match destination {
            Destination::Editor(second) => {
                !self.histories[usize::from(second)].trail(forward).is_empty()
            }
            Destination::Copyholder(second) => self.copyholders.has_history(second, forward),
        });
        [back, forward, previous.is_some(), next.is_some()]
    }

    pub(super) fn run_navigation_menu(&mut self, ctx: &egui::Context, command: NavigationCommand) {
        let destination = self.menu_destination(ctx);
        match command {
            NavigationCommand::Back | NavigationCommand::Forward => {
                let forward = matches!(command, NavigationCommand::Forward);
                let copyholder = match destination {
                    Destination::Editor(_) => None,
                    Destination::Copyholder(second) => Some(second),
                };
                self.navigate_history(ctx, copyholder, forward, true);
            }
            NavigationCommand::PreviousDocument | NavigationCommand::NextDocument => {
                let next = matches!(command, NavigationCommand::NextDocument);
                if let Some(document) = self.adjacent_documents(destination)[usize::from(next)]
                    && let Some(focus) = self.navigate_adjacent(ctx, destination, document)
                {
                    self.navigation_focus.restore_after_layout(focus);
                }
            }
        }
    }

    pub(super) fn edit_navigation_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(tr("Navigation"), |ui| {
            for (command, enabled) in NavigationCommand::ALL
                .into_iter()
                .zip(self.navigation_menu_state(ui.ctx()))
            {
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new(tr(command.label())).shortcut_text(command.shortcut()),
                    )
                    .clicked()
                {
                    self.run_navigation_menu(ui.ctx(), command);
                    ui.close();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typewriter::tests::workspace_frame;
    use scribbler::{
        organization::CollectionKind,
        project::Item,
        project_search::{SearchField, SearchOptions, SearchOrder},
    };

    fn fixture() -> (Workspace, [Uuid; 5]) {
        let mut workspace = Workspace::blank();
        let initial = workspace.selected.unwrap();
        let mut group = Item::new("Group", Kind::Folder);
        let second = Item::new("Match Z", Kind::Text);
        let third = Item::new("Match A", Kind::Text);
        let following = Item::new("Match M", Kind::Text);
        let ids = [initial, group.id, second.id, third.id, following.id];
        group.children.extend([second, third]);
        workspace.project.items[0]
            .children
            .extend([group, following]);
        (workspace, ids)
    }

    fn shortcut(
        workspace: &mut Workspace,
        ctx: &egui::Context,
        key: Key,
        mut draw: impl FnMut(&mut Workspace, &mut egui::Ui),
    ) {
        let modifiers = Modifiers::ALT | Modifiers::COMMAND;
        let _ = ctx.run_ui(
            egui::RawInput {
                modifiers,
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |ui| {
                workspace.adjacent_navigation_shortcuts(ctx);
                draw(workspace, ui);
            },
        );
    }

    #[test]
    fn adjacent_navigation_binder_nested_and_endpoints() {
        let (mut workspace, [_, group, second, third, following]) = fixture();
        let ctx = egui::Context::default();
        for expanded in [false, true] {
            workspace.project.get_mut(group).unwrap().expanded = expanded;
            workspace.open_in_pane(Some(following), false);
            shortcut(&mut workspace, &ctx, Key::ArrowUp, |_, _| {});
            assert_eq!(workspace.selected, Some(third));
            shortcut(&mut workspace, &ctx, Key::ArrowUp, |_, _| {});
            assert_eq!(workspace.selected, Some(second));
            shortcut(&mut workspace, &ctx, Key::ArrowDown, |_, _| {});
            assert_eq!(workspace.selected, Some(third));
        }
        let order = workspace.sidebar_navigation_order();
        for visible in [true, false] {
            workspace.binder_visible = visible;
            for (id, key) in [
                (order[0], Key::ArrowUp),
                (*order.last().unwrap(), Key::ArrowDown),
            ] {
                workspace.open_in_pane(Some(id), false);
                shortcut(&mut workspace, &ctx, key, |_, _| {});
                assert_eq!(workspace.selected, Some(id));
            }
        }
    }

    #[test]
    fn edit_navigation_distinguishes_history_from_sidebar_order() {
        let (mut workspace, [_, group, second, third, following]) = fixture();
        workspace.project.get_mut(group).unwrap().expanded = false;
        workspace.open_in_pane(Some(third), false);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.adjacent_navigation_menu(ui);
                    ui.menu_button("Edit", |ui| workspace.edit_toolbar_commands(ui));
                    workspace.pane_navigation(ui, false);
                },
            )
        };
        let click = |workspace: &mut Workspace, label: &str, output: egui::FullOutput| {
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing button {label}"));
            for pressed in [true, false] {
                frame(
                    workspace,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            frame(workspace, vec![])
        };
        let output = frame(&mut workspace, vec![]);
        for icon in ["‹", "›", "˄", "˅"] {
            assert!(!output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == icon)
            }));
        }
        let output = click(&mut workspace, "Go To", output);
        let output = click(&mut workspace, "Previous Document", output);
        assert_eq!(workspace.selected, Some(second));

        let output = click(&mut workspace, "Edit", output);
        let output = click(&mut workspace, "Navigation", output);
        assert_eq!(workspace.navigation_menu_state(&ctx), [true, false, true, true]);
        for command in NavigationCommand::ALL {
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == command.shortcut())
            }));
        }
        let output = click(&mut workspace, "Back", output);
        assert_eq!(workspace.selected, Some(third));

        let output = click(&mut workspace, "Edit", output);
        let output = click(&mut workspace, "Navigation", output);
        assert!(workspace.navigation_menu_state(&ctx)[NavigationCommand::Forward as usize]);
        let output = click(&mut workspace, "Forward", output);
        assert_eq!(workspace.selected, Some(second));

        let output = click(&mut workspace, "Edit", output);
        let output = click(&mut workspace, "Navigation", output);
        let output = click(&mut workspace, "Next Document", output);
        assert_eq!(workspace.selected, Some(third));

        let output = click(&mut workspace, "Go To", output);
        click(&mut workspace, "Next Document", output);
        assert_eq!(workspace.selected, Some(following));
    }

    #[test]
    fn adjacent_navigation_collections_and_search_follow_display_order() {
        let (mut workspace, [initial, _, second, third, following]) = fixture();
        let collection = workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .create_collection(
                "Custom",
                CollectionKind::Standard {
                    items: vec![following, second, third],
                },
            );
        workspace.set_sidebar_collection(Some(collection));
        workspace.open_in_pane(Some(second), false);
        let editor = Destination::Editor(false);
        assert_eq!(
            workspace.adjacent_documents(editor),
            [Some(following), Some(third)]
        );

        workspace.start_project_search(
            "Match".into(),
            SearchOptions {
                field: SearchField::Title,
                order: SearchOrder::TitleDescending,
                ..Default::default()
            },
        );
        workspace.open_in_pane(Some(following), false);
        assert_eq!(
            workspace.adjacent_documents(editor),
            [Some(second), Some(third)]
        );
        workspace.open_in_pane(Some(initial), false);
        assert_eq!(workspace.adjacent_documents(editor), [None, None]);
    }

    #[test]
    fn adjacent_navigation_retains_copyholder_focus_and_main_locations() {
        let (mut workspace, [initial, _, second, third, following]) = fixture();
        workspace.open_in_pane(Some(following), true);
        workspace.copyholders.load(true, second, false, false);
        let ctx = egui::Context::default();
        workspace_frame(&ctx, vec![], |ui| workspace.draw_copyholder(ui, true));
        workspace
            .copyholders
            .editor_body_ids(second)
            .next()
            .inspect(|id| ctx.memory_mut(|memory| memory.request_focus(*id)))
            .expect("copyholder body");
        for (key, item) in [(Key::ArrowDown, third), (Key::ArrowUp, second)] {
            shortcut(&mut workspace, &ctx, key, |workspace, ui| {
                workspace.draw_copyholder(ui, true);
            });
            assert_eq!(workspace.copyholders.navigation_item(true), Some(item));
            assert_eq!(workspace.copyholders.navigation_focus(&ctx), Some(true));
            assert_eq!(
                (workspace.selected, workspace.secondary),
                (Some(initial), Some(following))
            );
        }
    }

    #[test]
    fn adjacent_navigation_stays_in_scrivenings_then_leaves_at_session_edge() {
        let (mut workspace, [_, group, second, third, following]) = fixture();
        let ctx = egui::Context::default();
        workspace.open_in_pane(Some(group), false);
        workspace.continuous[0] = true;
        workspace.preferences.scrivenings.include_group_text = false;
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, false));
        workspace.formatting_editors.previous_continuous =
            std::mem::take(&mut workspace.formatting_editors.continuous);
        assert_eq!(workspace.scrivenings_sessions[0].current, Some(second));
        workspace.editor_lock.panes[0] = true;

        shortcut(&mut workspace, &ctx, Key::ArrowDown, |workspace, ui| {
            workspace.editor_content(ui, false);
        });
        assert_eq!(workspace.scrivenings_sessions[0].current, Some(third));
        assert_eq!(workspace.selected, Some(group));
        assert!(workspace.editor_lock.panes[0]);

        shortcut(&mut workspace, &ctx, Key::ArrowDown, |workspace, ui| {
            workspace.editor_content(ui, false);
        });
        assert_eq!(workspace.selected, Some(following));
        assert_eq!(workspace.scrivenings_sessions[0].current, None);
        assert!(!workspace.editor_lock.panes[0]);
    }
}
