use eframe::egui;
use scribbler::{
    organization::ReferenceTarget,
    project::{Item, Kind, Project},
};
use uuid::Uuid;

use crate::{Workspace, reference_panels, scrivenings};

fn item_label(item: &Item) -> &str {
    if item.title.trim().is_empty() {
        "Untitled"
    } else {
        &item.title
    }
}

pub(super) fn browse_items(
    ui: &mut egui::Ui,
    items: &[Item],
    current: Option<Uuid>,
    availability: &impl Fn(&Item) -> Option<bool>,
) -> Option<Uuid> {
    let mut picked = None;
    for item in items {
        ui.push_id(item.id, |ui| {
            if item.children.is_empty() {
                if let Some(enabled) = availability(item)
                    && ui
                        .add_enabled(
                            enabled,
                            egui::Button::selectable(current == Some(item.id), item_label(item)),
                        )
                        .clicked()
                {
                    picked = Some(item.id);
                    ui.close();
                }
                return;
            }
            ui.menu_button(item_label(item), |ui| {
                if availability(item) == Some(true)
                    && ui
                        .selectable_label(current == Some(item.id), "Open This Item")
                        .clicked()
                {
                    picked = Some(item.id);
                    ui.close();
                }
                if picked.is_none() {
                    picked = egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .show(ui, |ui| {
                            browse_items(ui, &item.children, current, availability)
                        })
                        .inner;
                }
            });
        });
        if picked.is_some() {
            break;
        }
    }
    picked
}

fn project_destinations(
    ui: &mut egui::Ui,
    project: &Project,
    current: Option<Uuid>,
    eligible: impl Fn(&Item) -> bool,
) -> Option<Uuid> {
    let mut picked = None;
    if let Some(organization) = &project.organization_state {
        let mut bookmarks = organization
            .bookmarks_for(None)
            .filter_map(|bookmark| {
                let ReferenceTarget::Item(id) = bookmark.target else {
                    return None;
                };
                let item = project.get(id).filter(|item| eligible(item))?;
                Some((bookmark, item))
            })
            .peekable();
        if bookmarks.peek().is_some() {
            ui.menu_button("Project Bookmarks", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        for (bookmark, item) in bookmarks {
                            if ui
                                .push_id(bookmark.id, |ui| {
                                    ui.selectable_label(current == Some(item.id), &bookmark.title)
                                })
                                .inner
                                .clicked()
                            {
                                picked = Some(item.id);
                                ui.close();
                                break;
                            }
                        }
                    });
            });
            ui.separator();
        }
    }

    picked.or_else(|| browse_items(ui, &project.items, current, &|item| Some(eligible(item))))
}

impl Workspace {
    pub(super) fn project_go_to_menu(&mut self, ui: &mut egui::Ui, secondary: bool) {
        let composition = self.focus.is_some();
        let secondary = secondary && !composition;
        let current = self
            .pane_location(secondary)
            .map(|location| location.primary);
        ui.separator();
        let destination = project_destinations(ui, &self.project, current, |item| {
            !composition || (item.kind == Kind::Text && scrivenings::has_manuscript(item))
        });
        if let Some(id) = destination {
            ui.close();
            self.go_to_project_item(ui.ctx(), secondary, id);
        }
    }

    fn go_to_project_item(&mut self, ctx: &egui::Context, secondary: bool, id: Uuid) {
        if self.planning_view.replaces_editor() {
            self.planning_view.open = false;
        }
        if let Some(body) = self.jump_to_displayed_scrivenings_item(secondary, id) {
            self.opml_focused_editor = Some(secondary);
            ctx.memory_mut(|memory| memory.request_focus(body));
            ctx.request_repaint();
            return;
        }
        self.commit_outline_before_editor_open(secondary);
        self.editor_lock.panes[usize::from(secondary)] = false;
        if secondary {
            self.open_in_pane(Some(id), true);
        } else {
            self.with_preserved_binder_selection(|workspace| {
                workspace.open_in_pane(Some(id), false);
            });
            self.histories[0].preserve_binder_selection = true;
        }
        self.focus_opened_editor(ctx, secondary, id);
        if self.focus.is_some() {
            ctx.memory_mut(|memory| memory.request_focus(scrivenings::body_id(id, secondary)));
        }
    }

    pub(super) fn project_quick_reference_menu(&mut self, ui: &mut egui::Ui) {
        if let Some(id) = project_destinations(
            ui,
            &self.project,
            None,
            reference_panels::panel_item_eligible,
        ) {
            ui.close();
            self.reference_panels.open(&self.project, &[id]);
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FocusView;
    use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape};
    use scribbler::organization::CollectionKind;

    struct Fixture {
        workspace: Workspace,
        context: egui::Context,
        first: Uuid,
        second: Uuid,
        initial: Uuid,
    }

    impl Fixture {
        fn new() -> Self {
            let mut workspace = Workspace::blank();
            let initial = workspace.selected.unwrap();
            let [first, second] = ["East Branch", "West Branch"].map(|title| {
                let mut folder = Item::new(title, Kind::Folder);
                let mut item = Item::new("Duplicate", Kind::Text);
                item.text = title.to_owned();
                let id = item.id;
                folder.children.push(item);
                workspace.project.items[1].children.push(folder);
                id
            });
            let organization = workspace
                .project
                .organization_state
                .get_or_insert_with(Default::default);
            for (label, target) in [
                ("West Bookmark", ReferenceTarget::Item(second)),
                ("Stale Bookmark", ReferenceTarget::Item(Uuid::new_v4())),
                (
                    "External Bookmark",
                    ReferenceTarget::External("https://example.com".into()),
                ),
            ] {
                organization.add_bookmark(None, label, target).unwrap();
            }
            let context = egui::Context::default();
            context.enable_accesskit();
            context.global_style_mut(|style| style.animation_time = 0.0);
            Self {
                workspace,
                context,
                first,
                second,
                initial,
            }
        }

        fn frame(&mut self, events: Vec<Event>) -> FullOutput {
            self.context.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    if self.workspace.focus.is_some() {
                        self.workspace.focus_view(ui);
                    } else {
                        ui.menu_button("Navigate", |ui| {
                            self.workspace.navigation_toolbar_commands(ui)
                        });
                        ui.menu_button("Edit", |ui| self.workspace.edit_toolbar_commands(ui));
                    }
                },
            )
        }

        fn click(&mut self, label: &str) {
            let output = self.frame(Vec::new());
            let point = crate::toolbar_icons::control_position(&output, label)
                .or_else(|| position(&output, label))
                .unwrap_or_else(|| panic!("missing {label:?}"));
            for pressed in [true, false] {
                self.frame(vec![
                    Event::PointerMoved(point),
                    Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ]);
            }
        }

        fn choose(&mut self, path: &[&str]) {
            for label in path {
                self.click(label);
            }
            self.frame(Vec::new());
        }
    }

    fn position(output: &FullOutput, label: &str) -> Option<Pos2> {
        fn shape_position(shape: &Shape, label: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| shape_position(shape, label)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|shape| shape_position(&shape.shape, label))
    }

    #[test]
    fn pin_01_project_bookmarks_precede_hierarchy_and_duplicate_titles_resolve_by_branch() {
        let mut fixture = Fixture::new();
        fixture.choose(&["Navigate", "Go To"]);
        let output = fixture.frame(Vec::new());
        assert!(
            position(&output, "Project Bookmarks").unwrap().y
                < position(&output, "Research").unwrap().y
        );
        fixture.click("Project Bookmarks");
        let output = fixture.frame(Vec::new());
        assert!(position(&output, "Stale Bookmark").is_none());
        assert!(position(&output, "External Bookmark").is_none());
        fixture.click("West Bookmark");
        assert_eq!(fixture.workspace.selected, Some(fixture.second));

        fixture.choose(&["Navigate", "Go To", "Research", "East Branch", "Duplicate"]);
        assert_eq!(fixture.workspace.selected, Some(fixture.first));
    }

    #[test]
    fn pin_02_project_navigation_preserves_collection_hoist_and_hidden_sidebar() {
        let mut fixture = Fixture::new();
        let workspace = &mut fixture.workspace;
        let organization = workspace.project.organization_state.as_mut().unwrap();
        let collection = organization.create_collection(
            "Custom",
            CollectionKind::Standard {
                items: vec![fixture.initial],
            },
        );
        workspace.set_sidebar_collection(Some(collection));
        let order = workspace.sidebar_navigation_order();
        let root = workspace.project.items[0].id;
        workspace.binder_hoist = Some((root, Default::default()));
        workspace.binder_visible = false;

        fixture.choose(&["Navigate", "Go To", "Research", "West Branch", "Duplicate"]);
        let workspace = &fixture.workspace;
        assert_eq!(workspace.selected, Some(fixture.second));
        assert!(!workspace.binder_visible);
        assert!(workspace.sidebar_navigation_is_collection());
        assert_eq!(workspace.sidebar_navigation_order(), order);
        assert_eq!(
            workspace.binder_hoist.as_ref().map(|(id, _)| *id),
            Some(root)
        );
    }

    #[test]
    fn pin_03_quick_reference_menu_reuses_existing_panel_and_preserves_main_editors() {
        let mut fixture = Fixture::new();
        fixture.workspace.open_in_pane(Some(fixture.first), true);
        fixture.choose(&["Navigate", "Open Quick Reference"]);
        let output = fixture.frame(Vec::new());
        assert!(
            position(&output, "Project Bookmarks").unwrap().y
                < position(&output, "Research").unwrap().y
        );
        fixture.choose(&["Research", "West Branch", "Duplicate"]);
        assert_eq!(
            fixture
                .workspace
                .reference_panels
                .open_items()
                .collect::<Vec<_>>(),
            [fixture.second]
        );
        assert_eq!(fixture.workspace.selected, Some(fixture.initial));
        assert_eq!(fixture.workspace.secondary, Some(fixture.first));
        assert!(fixture.workspace.active_secondary);

        fixture.choose(&[
            "Navigate",
            "Open Quick Reference",
            "Project Bookmarks",
            "West Bookmark",
        ]);
        assert_eq!(
            fixture
                .workspace
                .reference_panels
                .open_items()
                .collect::<Vec<_>>(),
            [fixture.second]
        );
    }

    #[test]
    fn pin_04_edit_menu_and_composition_use_same_project_destinations() {
        let mut fixture = Fixture::new();
        fixture.workspace.editor_lock.panes[0] = true;
        fixture.choose(&[
            "Edit",
            "Go To",
            "Research",
            "East Branch",
            "Duplicate",
        ]);
        assert_eq!(fixture.workspace.selected, Some(fixture.first));
        assert!(!fixture.workspace.editor_lock.panes[0]);

        fixture.workspace.focus = Some(FocusView {
            previous_fullscreen: false,
            paper_width: 500.0,
            dim: 0.4,
        });
        fixture.choose(&["Go To", "Trash"]);
        assert_eq!(fixture.workspace.selected, Some(fixture.first));
        fixture.choose(&["Go To", "Project Bookmarks", "West Bookmark"]);
        assert_eq!(fixture.workspace.selected, Some(fixture.second));
        assert!(fixture.workspace.focus.is_some());
    }
    #[test]
    fn pin_04_jump_within_locked_scrivenings_keeps_location_lock_and_history() {
        let mut fixture = Fixture::new();
        let container = fixture.workspace.project.items[1].id;
        fixture.workspace.open_in_pane(Some(container), false);
        fixture.workspace.editor_lock.panes[0] = true;
        fixture.workspace.scrivenings_sessions[0].current = Some(fixture.first);
        fixture.workspace.formatting_editors.previous_continuous[0] =
            vec![fixture.first, fixture.second];

        fixture.choose(&["Navigate", "Go To", "Project Bookmarks", "West Bookmark"]);
        assert_eq!(fixture.workspace.selected, Some(container));
        assert_eq!(
            fixture.workspace.editor_lock.scrivenings_jump[0],
            Some(fixture.second)
        );
        assert!(fixture.workspace.editor_lock.panes[0]);
        assert!(!fixture.workspace.histories[0].trail(false).is_empty());
        assert_eq!(fixture.workspace.histories[0].trail(false).len(), 1);
    }
}
