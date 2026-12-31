use eframe::egui;
use scribbler::project::{Item, Kind, Project};
use scribbler::project_search::ancestor_path;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

use super::{
    BoardView, MULTIPLE_SELECTION, collection_matches, descendants, group_matches,
    selection_is_all_groups, selection_matches,
};
use crate::Workspace;

pub(super) const LABEL: &str = "Jump to Container";

enum Scope<'a> {
    Group(Uuid),
    Collection {
        id: Uuid,
        members: &'a [Uuid],
        selected: Option<Uuid>,
    },
    Selection(&'a [Uuid]),
}

struct Entry {
    id: Uuid,
    label: String,
    highlighted: bool,
}

impl Workspace {
    pub(crate) fn outline_container_picker(&mut self, ui: &mut egui::Ui, secondary: bool) {
        if self.copyholders.showing_editor_snapshot(secondary) {
            return;
        }
        use crate::text_group_navigation::View;
        let project = &self.project;
        let board = &self.board;
        let choice = if let Some(collection) = &self.collections.panes[usize::from(secondary)] {
            let Some((id, selected)) = collection.outline_picker_scope(project) else {
                return;
            };
            choose_container(ui, || {
                let members = collection.member_ids(self);
                board.container_entries(
                    project,
                    secondary,
                    Scope::Collection {
                        id,
                        members: &members,
                        selected,
                    },
                )
            })
        } else if self.editor_mode(secondary) != Some(View::Outline) {
            return;
        } else if !secondary && self.binder_selection.len() > 1 {
            choose_container(ui, || {
                board.container_entries(project, secondary, Scope::Selection(&self.selection_ids()))
            })
        } else if let Some(location) = self.pane_location(secondary) {
            choose_container(ui, || {
                board.container_entries(project, secondary, Scope::Group(location.primary))
            })
        } else {
            None
        };
        if let Some(id) = choice {
            self.board.panes[usize::from(secondary)].container_jump = Some(id);
        }
    }
}

fn choose_container(ui: &mut egui::Ui, entries: impl FnOnce() -> Vec<Entry>) -> Option<Uuid> {
    let mut choice = None;
    ui.menu_button(LABEL, |ui| {
        let entries = entries();
        if entries.is_empty() {
            ui.weak("No containers in this outline.");
            return;
        }
        egui::ScrollArea::vertical()
            .max_height(360.0)
            .show(ui, |ui| {
                for entry in entries {
                    if ui
                        .push_id(entry.id, |ui| {
                            ui.selectable_label(entry.highlighted, entry.label)
                        })
                        .inner
                        .clicked()
                    {
                        choice = Some(entry.id);
                        ui.close();
                    }
                }
            });
    });
    choice
}

impl BoardView {
    fn container_entries(
        &self,
        project: &Project,
        secondary: bool,
        scope: Scope<'_>,
    ) -> Vec<Entry> {
        let pane = &self.panes[usize::from(secondary)];
        let filtered = |ids: &[Uuid]| {
            pane.scope
                .as_ref()
                .is_some_and(|(current, cards)| !cards && current == ids && pane.filter.active())
        };
        let items_for = |ids: Vec<Uuid>| {
            ids.into_iter()
                .filter_map(|id| project.get(id))
                .collect::<Vec<_>>()
        };
        let (candidates, selected) = match scope {
            Scope::Group(group) => {
                let Some(group) = project.get(group) else {
                    return Vec::new();
                };
                let candidates = if filtered(&[group.id]) {
                    items_for(group_matches(project, group, false, pane))
                } else {
                    let mut items = Vec::new();
                    descendants(group, &mut items);
                    items
                };
                (candidates, self.remembered_selection(group.id, secondary))
            }
            Scope::Collection {
                id,
                members,
                selected,
            } => {
                let filter = filtered(&[id]).then_some(pane);
                (
                    items_for(collection_matches(project, members, false, filter)),
                    selected,
                )
            }
            Scope::Selection(ids) => {
                let all_groups = selection_is_all_groups(project, ids);
                let candidates = if filtered(ids) {
                    items_for(selection_matches(project, ids, false, all_groups, pane))
                } else if all_groups {
                    let mut items = Vec::new();
                    for item in ids.iter().filter_map(|id| project.get(*id)) {
                        items.push(item);
                        descendants(item, &mut items);
                    }
                    items
                } else {
                    ids.iter().filter_map(|&id| project.get(id)).collect()
                };
                (
                    candidates,
                    self.remembered_selection(MULTIPLE_SELECTION, false),
                )
            }
        };
        entries(project, candidates, selected)
    }
}

fn entries(project: &Project, candidates: Vec<&Item>, selected: Option<Uuid>) -> Vec<Entry> {
    let ancestors = |id| ancestor_path(project, id).unwrap_or_default();
    let selected_path = selected.map(ancestors).unwrap_or_default();
    let mut seen = HashSet::new();
    let containers: Vec<&Item> = candidates
        .into_iter()
        .filter(|item| seen.insert(item.id))
        .filter(|item| item.kind != Kind::Text || !item.children.is_empty())
        .collect();
    let container_ids: HashSet<_> = containers.iter().map(|item| item.id).collect();
    let nearest = selected_path
        .into_iter()
        .rev()
        .find(|id| container_ids.contains(id));
    let mut counts = HashMap::new();
    for item in &containers {
        *counts.entry(item.title.as_str()).or_insert(0) += 1;
    }
    let mut labels = HashMap::new();
    containers
        .into_iter()
        .map(|item| {
            let mut label = item.title.clone();
            if counts[item.title.as_str()] > 1 {
                let breadcrumb = ancestors(item.id)
                    .into_iter()
                    .filter_map(|id| project.get(id))
                    .map(|ancestor| ancestor.title.as_str())
                    .collect::<Vec<_>>()
                    .join(" / ");
                if !breadcrumb.is_empty() {
                    label = format!("{label} · {breadcrumb}");
                }
                let ordinal = labels.entry(label.clone()).or_insert(0);
                *ordinal += 1;
                if *ordinal > 1 {
                    label = format!("{label} ({ordinal})");
                }
            }
            Entry {
                id: item.id,
                label,
                highlighted: nearest == Some(item.id),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_lock::GroupSelectionRoute;
    use crate::text_group_navigation::View;
    use egui::{Event, Modifiers, PointerButton, Pos2};

    fn folder(title: &str, children: Vec<Item>) -> Item {
        let mut folder = Item::new(title, Kind::Folder);
        folder.children = children;
        folder
    }

    fn visible_text(output: &egui::FullOutput, label: &str) -> Option<Pos2> {
        fn center(shape: &egui::Shape, clip: egui::Rect, label: &str) -> Option<Pos2> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    let rect = text.visual_bounding_rect();
                    clip.contains(rect.center()).then_some(rect.center())
                }
                egui::Shape::Vec(shapes) => {
                    shapes.iter().find_map(|shape| center(shape, clip, label))
                }
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| center(&shape.shape, shape.clip_rect, label))
    }

    #[test]
    fn ocp_01_and_03_nearest_container_duplicate_identity_and_filtered_scope() {
        let mut project = Workspace::blank().project;
        let leaf = Item::new("Deep Leaf", Kind::Text);
        let leaf_id = leaf.id;
        let first = folder("Repeated", vec![leaf]);
        let second = folder("Repeated", Vec::new());
        let first_id = first.id;
        let second_id = second.id;
        let mut text_parent = Item::new("Text Parent", Kind::Text);
        text_parent.children = vec![first, second];
        let text_id = text_parent.id;
        let outside = folder("Outside", Vec::new());
        let group = project.items[0].id;
        project.items[0].children = vec![text_parent];
        project.items[1].children = vec![outside];

        let mut board = BoardView::default();
        let state = board.groups.entry((group, false)).or_default();
        state.selection = vec![text_id, leaf_id];
        state.anchor = Some(leaf_id);
        let menu = board.container_entries(&project, false, Scope::Group(group));
        assert_eq!(
            menu.iter().map(|entry| entry.id).collect::<Vec<_>>(),
            [text_id, first_id, second_id]
        );
        assert_eq!(
            menu.iter().find(|entry| entry.highlighted).unwrap().id,
            first_id
        );
        assert_ne!(menu[1].label, menu[2].label);

        let pane = &mut board.panes[0];
        pane.prepare(&[group], false, Default::default());
        pane.filter.open = true;
        pane.filter.query = "Repeated".into();
        let menu = board.container_entries(&project, false, Scope::Group(group));
        assert_eq!(
            menu.iter().map(|entry| entry.id).collect::<Vec<_>>(),
            [first_id, second_id]
        );

        let menu = board.container_entries(
            &project,
            false,
            Scope::Collection {
                id: Uuid::new_v4(),
                members: &[text_id, leaf_id],
                selected: Some(leaf_id),
            },
        );
        assert_eq!(menu.len(), 1);
        assert_eq!(menu[0].id, text_id);
        assert!(menu[0].highlighted);
        let empty = board.container_entries(&project, false, Scope::Selection(&[leaf_id]));
        assert!(empty.is_empty());
    }

    struct Fixture {
        workspace: Workspace,
        ctx: egui::Context,
    }

    impl Fixture {
        fn draw(&mut self, secondary: bool, events: Vec<Event>) -> egui::FullOutput {
            self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(1150.0, 450.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    self.workspace.editor(ui, secondary);
                },
            )
        }

        fn click(&mut self, secondary: bool, label: &str) {
            self.draw(secondary, Vec::new());
            let output = self.draw(secondary, Vec::new());
            let pos =
                visible_text(&output, label).unwrap_or_else(|| panic!("No visible label: {label}"));
            let event = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.draw(secondary, vec![Event::PointerMoved(pos), event(true)]);
            self.draw(secondary, vec![event(false)]);
        }
    }

    #[test]
    fn ocp_02_and_04_header_pick_scrolls_selects_and_respects_editor_routing() {
        let mut fixture = Fixture {
            ctx: Default::default(),
            workspace: Workspace::blank(),
        };
        let workspace = &mut fixture.workspace;
        workspace.startup = false;
        workspace.inspector = false;
        let distant = folder("Distant Container", Vec::new());
        let distant_id = distant.id;
        let parent = folder("Distant Parent", vec![distant]);
        let parent_id = parent.id;
        let other = folder("Other Container", Vec::new());
        let other_id = other.id;
        let left = workspace.project.items[0].id;
        let right = workspace.project.items[1].id;
        workspace.project.items[0].children = (0..50)
            .map(|n| Item::new(format!("Note {n:02}"), Kind::Text))
            .collect();
        workspace.project.items[0].children.push(parent);
        workspace.project.items[1].children = vec![other];
        workspace.open_in_pane(Some(left), false);
        workspace.open_in_pane(Some(right), true);
        workspace.set_preferred_group_view(false, View::Outline);
        workspace.set_preferred_group_view(true, View::Outline);
        let frame = fixture.draw(false, Vec::new());
        assert!(visible_text(&frame, "Distant Container").is_none());
        fixture.click(false, LABEL);
        fixture.click(false, "Distant Container");
        let mut frame = fixture.draw(false, Vec::new());
        for _ in 0..32 {
            frame = fixture.draw(false, Vec::new());
        }
        assert!(visible_text(&frame, "Distant Container").is_some());
        assert!(visible_text(&frame, "Note 00").is_none());
        let workspace = &fixture.workspace;
        assert!(
            workspace.board.groups[&(left, false)]
                .expanded
                .contains(&parent_id)
        );
        assert_eq!(
            workspace.board.duplicate_selection(left, false),
            [distant_id]
        );
        assert_eq!(workspace.pane_location(false).unwrap().primary, left);
        assert_eq!(workspace.pane_location(true).unwrap().primary, right);

        fixture.workspace.editor_lock.group_selection_routes[1] = GroupSelectionRoute::OtherEditor;
        fixture.click(true, LABEL);
        fixture.click(true, "Other Container");
        assert_eq!(
            fixture.workspace.board.duplicate_selection(right, true),
            [other_id]
        );
        assert_eq!(
            fixture.workspace.pane_location(true).unwrap().primary,
            right
        );
        assert_eq!(
            fixture.workspace.pane_location(false).unwrap().primary,
            other_id
        );
        assert!(fixture.workspace.active_secondary);
    }
}
