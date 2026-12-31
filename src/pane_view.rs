use crate::ui_language::tr;
use crate::selection_content::Content;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Location {
    pub primary: Uuid,
    pub selection: Vec<Uuid>,
    pub ordinary_selection: bool,
    pub content: Option<Content>,
}

impl Location {
    pub(super) fn same_items(&self, other: &Self) -> bool {
        fn items(location: &Location) -> &[Uuid] {
            if location.selection.is_empty() {
                std::slice::from_ref(&location.primary)
            } else {
                location.selection.as_slice()
            }
        }
        items(self) == items(other)
    }
}

#[derive(Default)]
pub(super) struct History {
    pub back: Vec<Location>,
    pub forward: Vec<Location>,
    pub preserve_binder_selection: bool,
}

impl History {
    pub(super) fn clear_menu(&mut self, ui: &mut eframe::egui::Ui) {
        if ui
            .add_enabled(
                !(self.back.is_empty() && self.forward.is_empty()),
                eframe::egui::Button::new(tr("Clear Navigation History")),
            )
            .clicked()
        {
            *self = Self::default();
            ui.close();
        }
    }

    pub fn trail(&self, forward: bool) -> &[Location] {
        if forward { &self.forward } else { &self.back }
    }

    pub fn record(&mut self, current: Option<Location>) {
        if let Some(current) = current {
            if self.back.len() >= 100 {
                self.back.remove(0);
            }
            self.back.push(current);
        }
        self.forward.clear();
    }

    pub fn step(
        &mut self,
        current: Option<Location>,
        forward: bool,
        exists: impl Fn(Uuid) -> bool,
    ) -> Option<Location> {
        let (source, destination) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        while let Some(location) = source.pop() {
            let Some(location) = available_location(location, &exists) else {
                continue;
            };
            if Some(&location) != current.as_ref() {
                destination.extend(current);
                return Some(location);
            }
        }
        None
    }
}

fn available_location(mut location: Location, exists: &impl Fn(Uuid) -> bool) -> Option<Location> {
    if let Some(content) = &mut location.content {
        let items = match content {
            Content::Single(id) => {
                if !exists(*id) {
                    return None;
                }
                None
            }
            Content::Combined(items) | Content::Ordinary(items) => Some(items),
            Content::Compilable(selection) | Content::Flat(selection) => Some(&mut selection.items),
        };
        if let Some(items) = items {
            items.retain(|id| exists(*id));
            if !exists(location.primary) {
                location.primary = *items.first()?;
            }
            if items.is_empty() {
                return None;
            }
        }
    }
    location.selection.retain(|id| exists(*id));
    if !exists(location.primary) {
        location.primary = *location.selection.first()?;
    }
    if location.selection.len() < 2 {
        location.selection.clear();
        location.ordinary_selection = false;
    }
    Some(location)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{Workspace, rich_view};
    use eframe::egui::Id;
    use eframe::egui::{self, Key, Modifiers};
    use scribbler::project::{Item, Kind};

    fn fixture() -> (Workspace, [Uuid; 4]) {
        let mut workspace = Workspace::blank();
        let a = workspace.selected.unwrap();
        let [b, c, d] = ["B", "C", "D"].map(|title| {
            let item = Item::new(title, Kind::Text);
            let id = item.id;
            workspace.project.items[0].children.push(item);
            id
        });
        (workspace, [a, b, c, d])
    }

    fn clear_through_navigation_menu(workspace: &mut Workspace, ctx: &egui::Context) {
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.adjacent_navigation_shortcuts(ctx);
                    workspace.navigation_toolbar_commands(ui);
                },
            )
        };
        let mut output = frame(workspace, vec![]);
        for label in ["Editor", "Clear Navigation History"] {
            let position = output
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
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            output = frame(workspace, vec![]);
        }
    }

    #[test]
    fn document_history_clear_keeps_current_location_and_removes_both_trails() {
        let (mut workspace, [a, b, c, _]) = fixture();
        workspace.open_in_pane(Some(b), false);
        workspace.open_in_pane(Some(c), false);
        workspace.step_pane_history(false, false);
        assert_eq!(workspace.selected, Some(b));
        assert_eq!(workspace.histories[0].trail(false)[0].primary, a);
        assert_eq!(workspace.histories[0].trail(true)[0].primary, c);

        let ctx = egui::Context::default();
        clear_through_navigation_menu(&mut workspace, &ctx);
        for forward in [false, true] {
            assert!(workspace.histories[0].trail(forward).is_empty());
            workspace.step_pane_history(false, forward);
            assert_eq!(workspace.selected, Some(b));
        }
        clear_through_navigation_menu(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(b));
    }

    #[test]
    fn document_history_clear_isolates_active_split_pane_and_starts_new_trail() {
        let (mut workspace, [a, b, c, d]) = fixture();
        workspace.open_in_pane(Some(b), false);
        workspace.open_in_pane(Some(c), false);
        workspace.step_pane_history(false, false);
        workspace.open_in_pane(Some(a), true);
        workspace.open_in_pane(Some(c), true);
        workspace.open_in_pane(Some(b), true);
        workspace.step_pane_history(true, false);

        let ctx = egui::Context::default();
        assert!(workspace.active_secondary);
        clear_through_navigation_menu(&mut workspace, &ctx);
        assert_eq!(workspace.secondary, Some(c));
        assert!(workspace.histories[1].trail(true).is_empty());

        workspace.open_in_pane(Some(d), true);
        workspace.step_pane_history(true, false);
        assert_eq!(workspace.secondary, Some(c));
        workspace.step_pane_history(true, false);
        assert_eq!(workspace.secondary, Some(c));
        workspace.step_pane_history(false, false);
        assert_eq!(workspace.selected, Some(a));
        workspace.step_pane_history(false, true);
        assert_eq!(workspace.selected, Some(b));
        workspace.step_pane_history(false, true);
        assert_eq!(workspace.selected, Some(c));
    }

    #[test]
    fn document_history_clear_focused_copyholder_preserves_main_history_and_undo() {
        let (mut workspace, [a, b, c, d]) = fixture();
        workspace.open_in_pane(Some(b), false);
        let body = Id::new(("body", b, false));
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            rich_view::queue_timestamp(ui, body, "", "00:01:05".into());
            workspace.edit_text_item(ui, b, false);
        });
        assert_eq!(workspace.project.get(b).unwrap().text, "00:01:05");

        for item in [a, c, d] {
            workspace.copyholders.load(false, item, false, false);
        }
        workspace
            .copyholders
            .step_history(&workspace.project, false, false)
            .unwrap();
        assert_eq!(workspace.copyholders.navigation_item(false), Some(c));
        let copyholder_body = workspace.copyholders.editor_body_ids(c).next().unwrap();
        let _ = ctx.run_ui(Default::default(), |ui| {
            workspace.draw_copyholder(ui, false)
        });
        ctx.memory_mut(|memory| memory.request_focus(copyholder_body));
        clear_through_navigation_menu(&mut workspace, &ctx);
        for forward in [false, true] {
            assert!(
                workspace
                    .copyholders
                    .step_history(&workspace.project, false, forward)
                    .is_none()
            );
            assert_eq!(workspace.copyholders.navigation_item(false), Some(c));
        }

        ctx.memory_mut(|memory| memory.request_focus(body));
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::Z,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                }],
                ..Default::default()
            },
            |ui| workspace.edit_text_item(ui, b, false),
        );
        assert_eq!(workspace.project.get(b).unwrap().text, "");
        workspace.step_pane_history(false, false);
        assert_eq!(workspace.selected, Some(a));
    }

    #[test]
    fn document_history_clear_stays_empty_after_project_reopens() {
        let (mut workspace, [a, b, c, _]) = fixture();
        let directory =
            std::env::temp_dir().join(format!("scribbler-history-clear-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("Draft.scbr");
        workspace.project.write(&path).unwrap();
        workspace.preferences_path = Some(directory.join("preferences.json"));
        workspace.open_project_at(path.clone());
        workspace.open_in_pane(Some(a), false);
        workspace.open_in_pane(Some(b), false);
        workspace.copyholders.load(false, a, false, false);
        workspace.copyholders.load(false, c, false, false);

        let ctx = egui::Context::default();
        clear_through_navigation_menu(&mut workspace, &ctx);
        let copyholder_body = workspace.copyholders.editor_body_ids(c).next().unwrap();
        let _ = ctx.run_ui(Default::default(), |ui| {
            workspace.draw_copyholder(ui, false)
        });
        ctx.memory_mut(|memory| memory.request_focus(copyholder_body));
        clear_through_navigation_menu(&mut workspace, &ctx);
        workspace.request(crate::Action::CloseProject, &ctx);
        workspace.open_project_at(path);
        assert_eq!(workspace.copyholders.navigation_item(false), Some(c));
        for forward in [false, true] {
            assert!(workspace.histories[0].trail(forward).is_empty());
            assert!(
                workspace
                    .copyholders
                    .step_history(&workspace.project, false, forward)
                    .is_none()
            );
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn back_and_forward_skip_missing_items_and_new_branch_clears_forward() {
        let [a, b, c] = std::array::from_fn(|_| Uuid::new_v4());
        let single = |primary| {
            Some(Location {
                ordinary_selection: false,
                content: None,
                primary,
                selection: Vec::new(),
            })
        };
        let mut history = History::default();
        history.record(single(a));
        history.record(single(b));
        assert_eq!(history.step(single(c), false, |id| id != b), single(a));
        assert_eq!(history.step(single(a), true, |_| true), single(c));
        assert_eq!(history.step(single(c), false, |_| true), single(a));
        history.record(single(a));
        assert!(history.forward.is_empty());
    }
}
