use crate::{Workspace, enclosing_group::focused_widget_in};
use eframe::egui::{self, Id, Key, Modifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pane {
    Sidebar,
    Editor(bool),
    Copyholder(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Next,
    Sidebar,
    FirstEditor,
    SecondEditor,
    Title,
    Copyholder,
}

#[derive(Clone, Copy)]
enum Destination {
    Pane(Pane),
    Title(bool),
}

const COMMANDS: [(Command, Key, &str); 6] = [
    (Command::Next, Key::Tab, "⌃Tab"),
    (Command::Sidebar, Key::B, "⌃⌥⌘B"),
    (Command::FirstEditor, Key::E, "⌃⌥⌘E"),
    (Command::SecondEditor, Key::R, "⌃⌥⌘R"),
    (Command::Title, Key::T, "⌃⌥⌘T"),
    (Command::Copyholder, Key::D, "⌃⌥⌘D"),
];

#[derive(Default)]
pub(super) struct FocusTargets {
    sidebar: Option<Id>,
    editors: [Option<Id>; 2],
    bodies: [Option<Id>; 2],
    titles: [Option<Id>; 2],
    copyholders: [Option<Id>; 2],
}

#[derive(Default)]
pub(super) struct NavigationFocus {
    pub(super) targets: FocusTargets,
    last_owner: Option<(Pane, Id)>,
    pending: Option<Destination>,
    restore_after_layout: Option<Id>,
}

impl FocusTargets {
    pub(super) fn sidebar(&mut self, row: &egui::Response, selected: bool) {
        if row.enabled() && (selected || self.sidebar.is_none()) {
            self.sidebar = Some(row.id);
        }
    }

    pub(super) fn editor(&mut self, hit: Id, secondary: bool) {
        self.editors[usize::from(secondary)] = Some(hit);
    }

    pub(super) fn body(&mut self, body: Id, secondary: bool, preferred: bool) {
        let slot = &mut self.bodies[usize::from(secondary)];
        if preferred || slot.is_none() {
            *slot = Some(body);
        }
    }

    pub(super) fn title(&mut self, title: Id, secondary: bool) {
        self.titles[usize::from(secondary)] = Some(title);
    }

    pub(super) fn copyholder(&mut self, target: Id, secondary: bool) {
        self.copyholders[usize::from(secondary)] = Some(target);
    }

    fn widget(&self, destination: Destination) -> Option<Id> {
        match destination {
            Destination::Pane(Pane::Sidebar) => self.sidebar,
            Destination::Pane(Pane::Editor(second)) => {
                self.bodies[usize::from(second)].or(self.editors[usize::from(second)])
            }
            Destination::Pane(Pane::Copyholder(second)) => self.copyholders[usize::from(second)],
            Destination::Title(second) => self.titles[usize::from(second)],
        }
    }
}

impl NavigationFocus {
    pub(super) fn restore_after_layout(&mut self, id: Id) {
        self.restore_after_layout = Some(id);
    }

    pub(super) fn editor_focus_for_menu(&self) -> Option<Id> {
        match self.last_owner {
            Some((Pane::Editor(_), widget)) => Some(widget),
            _ => None,
        }
    }

    pub(super) fn remember(&mut self, ui: &egui::Ui, pane: Pane) {
        if let Some(widget) = focused_widget_in(ui) {
            self.last_owner = Some((pane, widget));
        }
    }
}

impl Workspace {
    fn focus_navigation_destination(
        &self,
        ctx: &egui::Context,
        command: Command,
        from_menu: bool,
    ) -> Option<Destination> {
        let split = self.secondary.is_some();
        let active = self.active_secondary && split;
        let copyholder = self.copyholders.navigation_focus(ctx);
        let owner = self
            .navigation_focus
            .last_owner
            .filter(|&(_, widget)| from_menu || ctx.memory(|memory| memory.has_focus(widget)));
        let first = split && self.stacked;
        let pane = match command {
            Command::Next => {
                let active = copyholder
                    .map(Pane::Copyholder)
                    .or_else(|| owner.map(|(pane, _)| pane))
                    .unwrap_or(Pane::Editor(active));
                match active {
                    Pane::Sidebar => Pane::Editor(first),
                    Pane::Editor(second) | Pane::Copyholder(second) if split && second == first => {
                        Pane::Editor(!first)
                    }
                    _ if self.binder_visible => Pane::Sidebar,
                    _ => Pane::Editor(first),
                }
            }
            Command::Sidebar if self.binder_visible => Pane::Sidebar,
            Command::FirstEditor => Pane::Editor(first),
            Command::SecondEditor if split => Pane::Editor(!first),
            Command::Title
                if self.navigation_focus.targets.titles[usize::from(active)].is_some() =>
            {
                return Some(Destination::Title(active));
            }
            Command::Copyholder => {
                let available = self.navigation_focus.targets.copyholders;
                let second = match (available[0].is_some(), split && available[1].is_some()) {
                    (true, true) => copyholder.unwrap_or(active),
                    (true, false) => false,
                    (false, true) => true,
                    (false, false) => return None,
                };
                Pane::Copyholder(second)
            }
            _ => return None,
        };
        Some(Destination::Pane(pane))
    }

    fn focus_pane_label(&self, pane: Pane) -> &str {
        match pane {
            Pane::Sidebar if self.sidebar_search_collection().is_some() => "Search Results",
            Pane::Sidebar => "Binder",
            Pane::Editor(_) if self.secondary.is_none() => "Editor",
            Pane::Editor(false) if self.stacked => "Top Editor",
            Pane::Editor(true) if self.stacked => "Bottom Editor",
            Pane::Editor(false) => "Left Editor",
            Pane::Editor(true) => "Right Editor",
            Pane::Copyholder(_) => "Copyholder",
        }
    }

    pub(super) fn focus_navigation_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Move Focus To", |ui| {
            for (command, _, shortcut) in COMMANDS {
                let destination = self.focus_navigation_destination(ui.ctx(), command, true);
                let label = match (command, destination) {
                    (Command::Next, Some(Destination::Pane(pane))) => {
                        format!("Next View ({})", self.focus_pane_label(pane))
                    }
                    (_, Some(Destination::Pane(pane))) => self.focus_pane_label(pane).into(),
                    (Command::Sidebar, _) => "Binder".into(),
                    (Command::SecondEditor, _) => "Other Editor".into(),
                    (Command::Title, _) => "Editor Title".into(),
                    _ => "Copyholder".into(),
                };
                if ui
                    .add_enabled(
                        destination.is_some(),
                        egui::Button::new(label).shortcut_text(shortcut),
                    )
                    .clicked()
                {
                    self.navigation_focus.pending = destination;
                    ui.close();
                }
            }
        });
    }

    pub(super) fn focus_navigation_shortcuts(&mut self, ctx: &egui::Context) {
        let command = ctx.input_mut(|input| {
            let mut command = None;
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                let found = COMMANDS.iter().find(|(candidate, binding, _)| {
                    let expected = if *candidate == Command::Next {
                        Modifiers::CTRL
                    } else {
                        Modifiers::CTRL | Modifiers::ALT | Modifiers::MAC_CMD | Modifiers::COMMAND
                    };
                    *key == *binding && *modifiers == expected
                });
                if let Some((matched, _, _)) = found {
                    command = Some(*matched);
                    false
                } else {
                    true
                }
            });
            command
        });
        if let Some(command) = command {
            self.navigation_focus.pending = self.focus_navigation_destination(ctx, command, false);
        }
    }

    pub(super) fn finish_focus_navigation(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.navigation_focus.restore_after_layout.take() {
            ctx.memory_mut(|memory| memory.request_focus(id));
            ctx.request_repaint();
        }
        let Some(destination) = self.navigation_focus.pending.take() else {
            return;
        };
        if let Some(id) = self.navigation_focus.targets.widget(destination) {
            let pane = match destination {
                Destination::Pane(pane) => pane,
                Destination::Title(second) => Pane::Editor(second),
            };
            if let Pane::Editor(second) | Pane::Copyholder(second) = pane {
                self.active_secondary = second;
                self.opml_focused_editor = Some(second);
            }
            if matches!(destination, Destination::Title(_))
                && let Some(mut state) = egui::TextEdit::load_state(ctx, id)
            {
                let count = self
                    .pane_location(self.active_secondary)
                    .and_then(|location| self.project.get(location.primary))
                    .map_or(0, |item| item.title.chars().count());
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(count),
                    )));
                state.store(ctx, id);
            }
            ctx.memory_mut(|memory| memory.request_focus(id));
            self.navigation_focus.last_owner = Some((pane, id));
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;
    use scribbler::project::Kind;
    use uuid::Uuid;

    struct Harness {
        app: Workspace,
        ctx: egui::Context,
        frame: eframe::Frame,
        left: Uuid,
        right: Uuid,
    }

    impl Harness {
        fn new(split: bool) -> Self {
            let mut app = Workspace::blank();
            let left = app.selected.unwrap();
            let mut right = Item::new("Right item", Kind::Text);
            right.text = "Right body".into();
            let right_id = right.id;
            app.project.items[0].children.push(right);
            app.project.get_mut(left).unwrap().text = "Left body".into();
            if split {
                app.open_in_pane(Some(right_id), true);
            }
            app.binder_visible = true;
            let mut harness = Self {
                app,
                ctx: Default::default(),
                frame: eframe::Frame::_new_kittest(),
                left,
                right: right_id,
            };
            harness.run(Vec::new());
            harness
        }

        fn run(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let raw = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 1000.0),
                )),
                ..Default::default()
            };
            self.ctx.run_ui(raw, |ui| {
                eframe::App::ui(&mut self.app, ui, &mut self.frame);
            })
        }

        fn keyboard(&mut self, key: Key, modifiers: Modifiers) {
            self.run(vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            }]);
        }

        fn shortcut(&mut self, key: Key) {
            let modifiers = if key == Key::Tab {
                Modifiers::CTRL
            } else {
                Modifiers::CTRL | Modifiers::ALT | Modifiers::MAC_CMD | Modifiers::COMMAND
            };
            self.keyboard(key, modifiers);
        }

        fn assert_focus(&self, destination: Destination) {
            let expected = self
                .app
                .navigation_focus
                .targets
                .widget(destination)
                .unwrap();
            assert_eq!(self.ctx.memory(|memory| memory.focused()), Some(expected));
        }

        fn assert_split(&self) {
            assert_eq!(self.app.selected, Some(self.left));
            assert_eq!(self.app.secondary, Some(self.right));
        }
    }

    const SIDEBAR: Destination = Destination::Pane(Pane::Sidebar);
    const PRIMARY: Destination = Destination::Pane(Pane::Editor(false));
    const SECONDARY: Destination = Destination::Pane(Pane::Editor(true));

    #[test]
    fn navigation_focus_nfo_01_02_cycle_and_direct_sidebar_preserve_documents() {
        let mut harness = Harness::new(true);
        harness.shortcut(Key::B);
        harness.assert_focus(SIDEBAR);
        for expected in [PRIMARY, SECONDARY, SIDEBAR] {
            harness.shortcut(Key::Tab);
            harness.assert_focus(expected);
        }
        harness.app.binder_visible = false;
        harness.shortcut(Key::E);
        for expected in [SECONDARY, PRIMARY] {
            harness.shortcut(Key::Tab);
            harness.assert_focus(expected);
        }
        harness.shortcut(Key::B);
        harness.assert_focus(PRIMARY);
        assert!(!harness.app.binder_visible);
        harness.assert_split();
    }

    #[test]
    fn navigation_focus_menu_next_view_and_search_sidebar_use_the_same_destinations() {
        let mut harness = Harness::new(true);
        harness.app.open_project_search_controls(&harness.ctx);
        harness.app.search.query = "Right item".into();
        harness.run(Vec::new());
        harness.shortcut(Key::B);
        harness.assert_focus(SIDEBAR);
        assert_eq!(
            harness.app.focus_pane_label(Pane::Sidebar),
            "Search Results"
        );
        harness.assert_split();

        for label in ["Navigate", "Move Focus To", "Next View (Left Editor)"] {
            let output = harness.run(Vec::new());
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"));
            harness.run(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                harness.run(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
        }
        harness.assert_focus(PRIMARY);
        harness.assert_split();
    }

    #[test]
    fn navigation_focus_nfo_03_04_editor_shortcuts_follow_split_orientation() {
        let mut harness = Harness::new(false);
        harness.shortcut(Key::B);
        harness.shortcut(Key::E);
        harness.assert_focus(PRIMARY);
        assert!(
            harness
                .app
                .focus_navigation_destination(&harness.ctx, Command::SecondEditor, true)
                .is_none()
        );
        harness.shortcut(Key::R);
        harness.assert_focus(PRIMARY);
        assert!(harness.app.secondary.is_none());
        harness.app.open_in_pane(Some(harness.right), true);
        for stacked in [false, true] {
            harness.app.stacked = stacked;
            for (key, expected) in if stacked {
                [(Key::E, SECONDARY), (Key::R, PRIMARY)]
            } else {
                [(Key::E, PRIMARY), (Key::R, SECONDARY)]
            } {
                harness.shortcut(key);
                harness.assert_focus(expected);
                harness.assert_split();
            }
        }
    }

    #[test]
    fn navigation_focus_nfo_05_06_title_return_restores_body_and_multiselect_disables_title() {
        let mut harness = Harness::new(false);
        harness.shortcut(Key::T);
        harness.assert_focus(Destination::Title(false));
        harness.run(vec![egui::Event::Text("Renamed".into())]);
        harness.keyboard(Key::Enter, Modifiers::NONE);
        assert_eq!(
            harness.app.project.get(harness.left).unwrap().text,
            "Left body"
        );
        assert_eq!(
            harness.app.project.get(harness.left).unwrap().title,
            "Renamed"
        );
        harness.assert_focus(PRIMARY);
        harness.run(vec![egui::Event::Text("!".into())]);
        assert!(
            harness
                .app
                .project
                .get(harness.left)
                .unwrap()
                .text
                .contains('!')
        );

        harness.app.binder_selection = vec![harness.left, harness.right];
        harness.run(Vec::new());
        assert!(
            harness
                .app
                .focus_navigation_destination(&harness.ctx, Command::Title, true)
                .is_none()
        );
        harness.shortcut(Key::T);
        assert!(
            harness
                .app
                .navigation_focus
                .targets
                .widget(Destination::Title(false))
                .is_none()
        );
        assert_eq!(
            harness.app.project.get(harness.right).unwrap().title,
            "Right item"
        );
    }

    #[test]
    fn navigation_focus_nfo_07_08_copyholder_follows_attached_editor() {
        let mut harness = Harness::new(true);
        assert!(
            harness
                .app
                .focus_navigation_destination(&harness.ctx, Command::Copyholder, true)
                .is_none()
        );
        harness.shortcut(Key::D);
        assert!(
            harness
                .app
                .copyholders
                .navigation_focus(&harness.ctx)
                .is_none()
        );

        harness
            .app
            .copyholders
            .load(false, harness.right, true, false);
        harness.run(Vec::new());
        for editor in [Key::E, Key::R] {
            harness.shortcut(editor);
            harness.shortcut(Key::D);
            harness.assert_focus(Destination::Pane(Pane::Copyholder(false)));
            assert_eq!(
                harness.app.copyholders.navigation_focus(&harness.ctx),
                Some(false)
            );
        }
        harness
            .app
            .copyholders
            .load(true, harness.left, true, false);
        harness.run(Vec::new());
        for (editor, second) in [(Key::E, false), (Key::R, true)] {
            harness.shortcut(editor);
            harness.shortcut(Key::D);
            harness.assert_focus(Destination::Pane(Pane::Copyholder(second)));
            assert_eq!(
                harness.app.copyholders.navigation_focus(&harness.ctx),
                Some(second)
            );
        }
        harness.assert_split();
    }
}
