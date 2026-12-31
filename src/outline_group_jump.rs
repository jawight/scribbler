use eframe::egui::{self, Key, Modifiers};
use scribbler::project::{Kind, Project};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Previous,
    Next,
}

const MODIFIERS: Modifiers = Modifiers::CTRL.plus(Modifiers::ALT);

pub(super) fn shortcut(ui: &egui::Ui) -> Option<Direction> {
    ui.input_mut(|input| {
        let modifiers = input.modifiers;
        if !modifiers.matches_exact(MODIFIERS)
            || modifiers.mac_cmd
            || (cfg!(target_os = "macos") && modifiers.command)
        {
            return None;
        }
        if input.consume_key(MODIFIERS, Key::ArrowUp) {
            Some(Direction::Previous)
        } else if input.consume_key(MODIFIERS, Key::ArrowDown) {
            Some(Direction::Next)
        } else {
            None
        }
    })
}

pub(super) fn destination(
    project: &Project,
    rows: impl DoubleEndedIterator<Item = Uuid>,
    source: Uuid,
    direction: Direction,
    include_containers: bool,
) -> Option<Uuid> {
    fn following(
        rows: impl Iterator<Item = Uuid>,
        source: Uuid,
        eligible: impl FnMut(&Uuid) -> bool,
    ) -> Option<Uuid> {
        rows.skip_while(|id| *id != source).skip(1).find(eligible)
    }

    let eligible = |id: &Uuid| {
        project.get(*id).is_some_and(|item| {
            item.kind == Kind::Folder || (include_containers && !item.children.is_empty())
        })
    };
    match direction {
        Direction::Previous => following(rows.rev(), source, eligible),
        Direction::Next => following(rows, source, eligible),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Workspace, text_group_navigation::View};
    use egui::{Event, FullOutput, PointerButton, Pos2, RawInput, Rect, Shape};
    use scribbler::project::Item;

    struct Fixture {
        workspace: Workspace,
        ctx: egui::Context,
        binder: bool,
        root: Uuid,
        a: Uuid,
        b: Uuid,
        leaf: Uuid,
        file: Uuid,
        c: Uuid,
    }

    impl Fixture {
        fn new(binder: bool) -> Self {
            let mut workspace = Workspace::blank();
            workspace.preferences.treat_text_parents_as_folders = false;
            let root = workspace.project.items[0].id;
            let mut a = Item::new("Folder A", Kind::Folder);
            let b = Item::new("Folder B", Kind::Folder);
            let leaf = Item::new("Leaf between groups", Kind::Text);
            let mut file = Item::new("File parent", Kind::Text);
            file.children.push(Item::new("Child leaf", Kind::Text));
            let c = Item::new("Folder C", Kind::Folder);
            let (a_id, b_id, leaf_id, file_id, c_id) = (a.id, b.id, leaf.id, file.id, c.id);
            a.children.extend([b, leaf]);
            workspace.project.items[0].children = vec![a, file, c];
            workspace.open_in_pane(Some(root), false);
            workspace.set_preferred_group_view(false, View::Outline);
            let ctx = egui::Context::default();
            ctx.global_style_mut(|style| style.animation_time = 0.0);
            Self {
                workspace,
                ctx,
                binder,
                root,
                a: a_id,
                b: b_id,
                leaf: leaf_id,
                file: file_id,
                c: c_id,
            }
        }

        fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers) -> FullOutput {
            self.ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1400.0, 900.0))),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ui| {
                    if self.binder {
                        self.workspace.navigator(ui);
                    } else {
                        self.workspace.editor(ui, false);
                    }
                },
            )
        }

        fn shape_positions(output: &FullOutput, label: &str) -> Vec<Pos2> {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .collect()
        }

        fn click_at(&mut self, pos: Pos2, modifiers: Modifiers) {
            for pressed in [true, false] {
                self.frame(
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers,
                        },
                    ],
                    modifiers,
                );
            }
            self.frame(vec![], Modifiers::NONE);
        }

        fn click(&mut self, label: &str, modifiers: Modifiers) {
            let output = self.frame(vec![], Modifiers::NONE);
            let pos = Self::shape_positions(&output, label)
                .first()
                .copied()
                .unwrap_or_else(|| panic!("missing {label}"));
            let target = if self.binder {
                pos
            } else {
                Self::shape_positions(&output, "Select")
                    .into_iter()
                    .min_by(|a, b| (a.y - pos.y).abs().total_cmp(&(b.y - pos.y).abs()))
                    .unwrap_or_else(|| panic!("missing Select control for {label}"))
            };
            self.click_at(target, modifiers);
        }

        fn toggle_a(&mut self, expanded: bool) {
            if self.binder {
                self.workspace
                    .apply_tree_action(crate::TreeAction::SetExpansion(Some(self.a), !expanded));
                return;
            }
            let output = self.frame(vec![], Modifiers::NONE);
            let row = Self::shape_positions(&output, "Folder A")[0];
            let indicator = if expanded { "▾" } else { "▸" };
            let pos = Self::shape_positions(&output, indicator)
                .into_iter()
                .filter(|pos| pos.x < row.x)
                .min_by(|a, b| (a.y - row.y).abs().total_cmp(&(b.y - row.y).abs()))
                .unwrap_or_else(|| panic!("missing {indicator} for Folder A"));
            self.click_at(pos, Modifiers::NONE);
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            for pressed in [true, false] {
                self.frame(
                    vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    }],
                    modifiers,
                );
            }
            self.frame(vec![], Modifiers::NONE);
        }

        fn selected(&self) -> Vec<Uuid> {
            if self.binder {
                self.workspace
                    .binder_selection
                    .clone()
                    .into_iter()
                    .chain(
                        self.workspace
                            .selected
                            .filter(|_| self.workspace.binder_selection.is_empty()),
                    )
                    .collect()
            } else {
                assert_eq!(self.workspace.selected, Some(self.root));
                self.workspace.board.duplicate_selection(self.root, false)
            }
        }

        fn is_visible(&mut self, label: &str) -> bool {
            !Self::shape_positions(&self.frame(vec![], Modifiers::NONE), label).is_empty()
        }
    }

    #[test]
    fn outline_group_jump_crosses_depth_in_binder_and_outliner_without_wrapping() {
        for binder in [true, false] {
            let mut fixture = Fixture::new(binder);
            if !binder {
                fixture.toggle_a(false);
            }
            assert!(fixture.is_visible("Folder B"));
            fixture.click("Folder A", Modifiers::NONE);
            assert_eq!(fixture.selected(), [fixture.a]);

            for (direction, expected) in [
                (Key::ArrowUp, fixture.a),
                (Key::ArrowDown, fixture.b),
                (Key::ArrowDown, fixture.c),
                (Key::ArrowDown, fixture.c),
                (Key::ArrowUp, fixture.b),
            ] {
                fixture.key(direction, MODIFIERS);
                assert_eq!(fixture.selected(), [expected], "Binder={binder}");
            }
            assert!(fixture.is_visible("Folder B"));
        }
    }

    #[test]
    fn outline_group_jump_skips_collapsed_branches_and_honors_file_parent_preference() {
        for binder in [true, false] {
            let mut fixture = Fixture::new(binder);
            if binder {
                fixture.toggle_a(true);
            }
            assert!(!fixture.is_visible("Folder B"));
            fixture.click("Folder A", Modifiers::NONE);
            fixture.key(Key::ArrowDown, MODIFIERS);
            assert_eq!(fixture.selected(), [fixture.c], "Binder={binder}");
            assert!(!fixture.is_visible("Folder B"));

            fixture.workspace.preferences.treat_text_parents_as_folders = true;
            fixture.key(Key::ArrowUp, MODIFIERS);
            assert_eq!(fixture.selected(), [fixture.file], "Binder={binder}");
            fixture.key(Key::ArrowUp, MODIFIERS);
            assert_eq!(fixture.selected(), [fixture.a], "Binder={binder}");
            fixture.key(Key::ArrowDown, MODIFIERS);
            assert_eq!(fixture.selected(), [fixture.file], "Binder={binder}");
            assert!(!fixture.is_visible("Folder B"));
        }
    }

    #[test]
    fn outline_group_jump_starts_at_focused_row_of_disjoint_selection() {
        for binder in [true, false] {
            let mut fixture = Fixture::new(binder);
            if !binder {
                fixture.toggle_a(false);
            }
            fixture.click("Folder A", Modifiers::NONE);
            fixture.click("Leaf between groups", Modifiers::COMMAND);
            assert!(fixture.selected().contains(&fixture.leaf));
            assert!(fixture.selected().contains(&fixture.a));

            fixture.key(Key::ArrowDown, MODIFIERS);
            assert_eq!(fixture.selected(), [fixture.c], "Binder={binder}");
        }
    }

    #[test]
    fn outline_group_jump_uses_filtered_outliner_rows_and_leaves_filter_in_place() {
        let mut fixture = Fixture::new(false);
        fixture.workspace.board.request_find(false);
        fixture.frame(vec![], Modifiers::NONE);
        fixture.frame(vec![Event::Text("Folder".into())], Modifiers::NONE);
        assert!(!fixture.is_visible("File parent"));
        assert!(fixture.is_visible("Folder B"));
        fixture.workspace.preferences.treat_text_parents_as_folders = true;

        fixture.click("Folder B", Modifiers::NONE);
        fixture.key(Key::ArrowDown, MODIFIERS);
        assert_eq!(fixture.selected(), [fixture.c]);
        assert!(!fixture.is_visible("File parent"));
        assert!(
            fixture
                .workspace
                .board
                .filtered(&[fixture.root], false, false)
        );
    }
}
