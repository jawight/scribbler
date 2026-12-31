use std::collections::HashSet;

use eframe::egui;
use scribbler::project::{Item, Project};
use uuid::Uuid;

use crate::{
    Workspace, open_compilable_subdocuments::Selection, pane_view::Location,
    selection_content::Content, text_group_navigation::View,
};

pub(super) struct Request {
    project: Uuid,
    source: bool,
    destination: bool,
    split_exists: bool,
    roots: Vec<Uuid>,
}

fn descendants(project: &Project, roots: &[Uuid]) -> Vec<Uuid> {
    fn append(items: &[Item], roots: &HashSet<Uuid>, inside: bool, result: &mut Vec<Uuid>) {
        for item in items {
            if inside {
                result.push(item.id);
            }
            append(
                &item.children,
                roots,
                inside || roots.contains(&item.id),
                result,
            );
        }
    }

    let mut result = Vec::new();
    append(
        &project.items,
        &roots.iter().copied().collect(),
        false,
        &mut result,
    );
    result
}

impl Workspace {
    fn flat_descendant_roots(&self, source: bool) -> Vec<Uuid> {
        match self.active_group_navigation_selection(source) {
            Some(rows) if !rows.is_empty() => rows,
            _ if self.opml_focused_editor == Some(source) => self
                .pane_location(source)
                .map(|location| {
                    if location.selection.is_empty() {
                        vec![location.primary]
                    } else {
                        location.selection
                    }
                })
                .unwrap_or_default(),
            _ => self.sidebar_navigation_selection(),
        }
    }

    pub(super) fn flat_descendant_corkboard_menu(&mut self, ui: &mut egui::Ui) {
        let split_exists = self.secondary.is_some();
        let source = self.active_secondary && split_exists;
        let roots = self.flat_descendant_roots(source);
        let has_descendants = roots.iter().any(|&id| {
            self.project
                .get(id)
                .is_some_and(|item| !item.children.is_empty())
        });
        let available =
            has_descendants && self.copyholders.menu_navigation_focus(ui.ctx()).is_none();
        for (destination, label) in [
            (source, "With All Subdocuments as Flat List"),
            (
                !source,
                "With All Subdocuments as Flat List in Other Editor",
            ),
        ] {
            let peer_locked = destination != source
                && split_exists
                && self.editor_lock.panes[usize::from(destination)];
            if ui
                .add_enabled(available && !peer_locked, egui::Button::new(label))
                .clicked()
            {
                self.pending_flat_descendant_corkboard = Some(Request {
                    project: self.project.id,
                    source,
                    destination,
                    split_exists,
                    roots,
                });
                ui.close();
                break;
            }
        }
    }

    pub(super) fn finish_flat_descendant_corkboard(&mut self, ctx: &egui::Context) {
        let Some(request) = self.pending_flat_descendant_corkboard.take() else {
            return;
        };
        let Request {
            project,
            source,
            destination,
            split_exists,
            roots,
        } = request;
        if self.project.id != project
            || split_exists != self.secondary.is_some()
            || (destination != source
                && split_exists
                && self.editor_lock.panes[usize::from(destination)])
            || self.problem.is_some()
        {
            return;
        }
        let items = descendants(&self.project, &roots);
        let Some(&primary) = items.first() else {
            return;
        };
        let target = Location {
            primary,
            selection: Vec::new(),
            ordinary_selection: false,
            content: Some(Content::Flat(Selection {
                items,
                view: View::Corkboard,
            })),
        };
        if self.pane_history_location(destination).as_ref() == Some(&target) {
            return;
        }

        self.commit_outline_before_editor_open(source);
        if destination != source && split_exists {
            self.commit_outline_before_editor_open(destination);
        }
        if !split_exists && destination {
            self.secondary_cards = self.cards;
            self.prefer_document_for_text_groups[1] = self.prefer_document_for_text_groups[0];
        }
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2};
    use scribbler::project::Kind;

    struct Harness {
        workspace: Workspace,
        ctx: egui::Context,
        frame: eframe::Frame,
        root: Uuid,
        folder: Uuid,
        grandchild: Uuid,
        child: Uuid,
    }

    impl Harness {
        fn new() -> Self {
            let mut workspace = Workspace::blank();
            let mut root = Item::new("Folder A", Kind::Folder);
            let mut folder = Item::new("Folder B", Kind::Folder);
            let grandchild = Item::new("Grandchild D", Kind::Text);
            let child = Item::new("Child C", Kind::Text);
            let ids = (root.id, folder.id, grandchild.id, child.id);
            folder.children.push(grandchild);
            root.children.extend([folder, child]);
            workspace.project.items[0].children.push(root);
            workspace.binder_visible = true;
            workspace.open_in_pane(Some(ids.0), false);
            workspace.set_preferred_group_view(false, View::Corkboard);
            Self {
                workspace,
                ctx: Default::default(),
                frame: eframe::Frame::_new_kittest(),
                root: ids.0,
                folder: ids.1,
                grandchild: ids.2,
                child: ids.3,
            }
        }

        fn run(&mut self, events: Vec<Event>) -> egui::FullOutput {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(1400.0, 1000.0),
                )),
                events,
                ..Default::default()
            };
            self.ctx.run_ui(input, |ui| {
                eframe::App::ui(&mut self.workspace, ui, &mut self.frame)
            })
        }

        fn text_position(&mut self, label: &str, last: bool) -> Pos2 {
            let output = self.run(vec![]);
            let positions = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            });
            let position = if last {
                positions.last()
            } else {
                positions.into_iter().next()
            };
            position.unwrap_or_else(|| panic!("missing {label}"))
        }

        fn pointer(&mut self, pos: Pos2, pressed: bool) {
            self.run(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }

        fn open_flat(&mut self, peer: bool) {
            let label = if peer {
                "With All Subdocuments as Flat List in Other Editor"
            } else {
                "With All Subdocuments as Flat List"
            };
            for name in ["Navigate", "Open", label] {
                let pos = self.text_position(name, true);
                self.run(vec![Event::PointerMoved(pos)]);
                self.pointer(pos, true);
                self.pointer(pos, false);
            }
        }
    }

    #[test]
    fn fdc_01_current_corkboard_displays_all_levels_without_reordering_binder() {
        let mut harness = Harness::new();
        let original = harness.workspace.project.items[0].clone();
        let original_sidebar = harness.workspace.sidebar_navigation_selection();
        harness.open_flat(false);
        assert_eq!(
            harness.workspace.flat_selection(false).unwrap().items,
            [harness.folder, harness.grandchild, harness.child],
        );
        assert_eq!(harness.workspace.editor_mode(false), Some(View::Corkboard));
        assert_eq!(
            harness.workspace.sidebar_navigation_selection(),
            original_sidebar
        );
        assert!(harness.workspace.secondary.is_none());

        harness.workspace.binder_visible = false;
        let from = harness.text_position("Grandchild D", true);
        let to = harness.text_position("Folder B", true);
        harness.text_position("Child C", true);
        harness.run(vec![Event::PointerMoved(from)]);
        harness.pointer(from, true);
        harness.run(vec![Event::PointerMoved(to)]);
        harness.pointer(to, false);
        assert_eq!(harness.workspace.project.items[0], original);
        assert_eq!(
            descendants(&harness.workspace.project, &[harness.root, harness.folder]),
            [harness.folder, harness.grandchild, harness.child],
        );
    }

    #[test]
    fn fdc_02_creates_or_reuses_peer_preserving_source() {
        for (split_exists, source) in [(false, false), (true, false), (true, true)] {
            let mut harness = Harness::new();
            if split_exists {
                let peer_item = harness.workspace.project.items[1].id;
                harness.workspace.open_in_pane(Some(peer_item), true);
                if source {
                    harness.workspace.open_in_pane(Some(harness.root), true);
                }
            }
            harness.workspace.active_secondary = source;
            harness.workspace.opml_focused_editor = Some(source);
            let original = harness.workspace.pane_history_location(source);
            let source_view = harness.workspace.editor_mode(source);
            let project = harness.workspace.project.items.clone();
            harness.open_flat(true);
            assert_eq!(harness.workspace.pane_history_location(source), original);
            assert_eq!(harness.workspace.editor_mode(source), source_view);
            assert_eq!(
                harness.workspace.editor_mode(!source),
                Some(View::Corkboard)
            );
            assert_eq!(
                harness.workspace.flat_selection(!source).unwrap().items,
                [harness.folder, harness.grandchild, harness.child],
            );
            assert_eq!(harness.workspace.project.items, project);
            assert_eq!(harness.workspace.active_secondary, !source);
        }
    }
}
