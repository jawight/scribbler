use eframe::egui;
use scribbler::{
    organization::{Bookmark, ReferenceTarget},
    project::{Item, Project},
};
use uuid::Uuid;

use super::{Copyholder, Workspace};

pub(super) fn picker_item(project: &Project, id: Uuid) -> Option<&Item> {
    project.get(id).filter(|item| !item.kind.is_root())
}

fn internal_target(project: &Project, target: &ReferenceTarget) -> Option<Uuid> {
    let ReferenceTarget::Item(id) = target else {
        return None;
    };
    picker_item(project, *id).map(|item| item.id)
}

fn host_bookmarks(project: &Project, host: Option<Uuid>) -> impl Iterator<Item = &Bookmark> {
    let host = host.filter(|&id| project.get(id).is_some());
    project
        .organization_state
        .iter()
        .flat_map(move |organization| {
            host.into_iter().flat_map(move |id| {
                organization
                    .bookmarks_for(Some(id))
                    .filter(|bookmark| internal_target(project, &bookmark.target).is_some())
            })
        })
}

impl Copyholder {
    fn recent_items<'a>(&'a self, project: &'a Project) -> impl Iterator<Item = &'a Item> {
        let current = self.item();
        self.navigation
            .recent
            .iter()
            .filter_map(move |&id| picker_item(project, id).filter(|item| Some(item.id) != current))
    }

    pub(super) fn has_picker_choices(&self, project: &Project, host: Option<Uuid>) -> bool {
        self.recent_items(project).next().is_some()
            || host_bookmarks(project, host).next().is_some()
    }

    pub(super) fn item_picker_menu(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        host: Option<Uuid>,
    ) {
        let mut picked = None;
        {
            let mut recent = self.recent_items(project).peekable();
            if recent.peek().is_some() {
                ui.menu_button("Recent", |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .show(ui, |ui| {
                            for item in recent {
                                if ui
                                    .push_id(item.id, |ui| ui.button(&item.title))
                                    .inner
                                    .clicked()
                                {
                                    picked = Some(item.id);
                                    ui.close();
                                }
                            }
                        });
                });
            }
        }

        let mut bookmarks = host_bookmarks(project, host).peekable();
        if bookmarks.peek().is_some()
            && let Some(host) = host.and_then(|id| project.get(id))
        {
            ui.menu_button(format!("{} Bookmarks", host.title), |ui| {
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        for bookmark in bookmarks {
                            if ui
                                .push_id(bookmark.id, |ui| ui.button(&bookmark.title))
                                .inner
                                .clicked()
                            {
                                picked = internal_target(project, &bookmark.target);
                                ui.close();
                            }
                        }
                    });
            });
        }

        if let Some(item) = picked
            && let Some(focus) = self.navigate_to(project, item)
        {
            ui.memory_mut(|memory| memory.request_focus(focus));
            ui.ctx().request_repaint();
        }
    }
}

impl Workspace {
    pub(crate) fn copyholder_go_to_menu(&mut self, ui: &mut egui::Ui, secondary: bool) {
        ui.separator();
        let current = self.copyholders.navigation_item(secondary);
        let picked =
            crate::project_item_menu::browse_items(ui, &self.project.items, current, &|item| {
                (!item.kind.is_root()).then_some(true)
            });
        if let Some(item) = picked
            && let Some(focus) = self.copyholders.navigate_to(&self.project, secondary, item)
        {
            ui.memory_mut(|memory| memory.request_focus(focus));
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape};
    use scribbler::project::Kind;

    struct Fixture {
        workspace: Workspace,
        context: egui::Context,
        host: Uuid,
        companion: Uuid,
        first: Uuid,
        second: Uuid,
        folder: Uuid,
        nested: Uuid,
        right: bool,
    }

    impl Fixture {
        fn new() -> Self {
            let mut workspace = Workspace::blank();
            let host = workspace.selected.unwrap();
            workspace.project.get_mut(host).unwrap().title = "Host draft".into();
            let make_item = |title: &str| {
                let mut item = Item::new(title, Kind::Text);
                item.text = format!("{title} manuscript");
                item
            };
            let companion = make_item("Companion draft");
            let first = make_item("First note");
            let second = make_item("Second note");
            let mut folder = Item::new("Field notes", Kind::Folder);
            let nested = make_item("Nested reference");
            let (companion_id, first_id, second_id, folder_id, nested_id) =
                (companion.id, first.id, second.id, folder.id, nested.id);
            workspace.project.items[0]
                .children
                .extend([companion, first, second]);
            folder.children.push(nested);
            workspace.project.items[1].children.push(folder);
            workspace.open_in_pane(Some(companion_id), true);
            let context = egui::Context::default();
            context.global_style_mut(|style| style.animation_time = 0.0);
            Self {
                workspace,
                context,
                host,
                companion: companion_id,
                first: first_id,
                second: second_id,
                folder: folder_id,
                nested: nested_id,
                right: false,
            }
        }

        fn frame(&mut self, events: Vec<Event>) -> FullOutput {
            self.context.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1100.0, 800.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    self.workspace.adjacent_navigation_shortcuts(ui.ctx());
                    self.workspace.adjacent_navigation_menu(ui);
                    self.workspace.draw_copyholder(ui, self.right);
                },
            )
        }

        fn click(&mut self, label: &str, button: PointerButton) -> FullOutput {
            let output = self.frame(vec![]);
            let pos = label_position(&output, label).unwrap_or_else(|| panic!("missing {label:?}"));
            self.click_position(pos, button)
        }

        fn click_position(&mut self, pos: Pos2, button: PointerButton) -> FullOutput {
            let event = |pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(pos), event(true)]);
            self.frame(vec![event(false)]);
            self.frame(vec![])
        }

        fn assert_main_unchanged(&self) {
            assert_eq!(self.workspace.selected, Some(self.host));
            assert_eq!(self.workspace.secondary, Some(self.companion));
        }

        fn recent(&self, second: bool) -> Vec<Uuid> {
            self.workspace.copyholders.panes[usize::from(second)]
                .as_ref()
                .unwrap()
                .recent_items(&self.workspace.project)
                .map(|item| item.id)
                .collect()
        }
    }

    fn label_position(output: &FullOutput, label: &str) -> Option<Pos2> {
        fn find(shape: &Shape, label: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|shape| find(&shape.shape, label))
    }

    #[test]
    fn cip_01_recent_is_split_local_survives_dock_close_and_expires_at_project_reopen() {
        let mut fixture = Fixture::new();
        fixture
            .workspace
            .copyholders
            .load(false, fixture.first, true, false);
        fixture
            .workspace
            .copyholders
            .load(false, fixture.second, true, false);
        fixture
            .workspace
            .copyholders
            .load(true, fixture.nested, true, false);
        assert_eq!(fixture.recent(false), [fixture.first]);
        assert!(fixture.recent(true).is_empty());

        let output = fixture.click("Second note", PointerButton::Secondary);
        assert!(label_position(&output, "Recent").is_some());
        let output = fixture.click("Recent", PointerButton::Primary);
        assert!(label_position(&output, "First note").is_some());
        fixture.click("First note", PointerButton::Primary);
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(false),
            Some(fixture.first)
        );
        assert_eq!(fixture.recent(false), [fixture.second]);
        let output = fixture.click("First note", PointerButton::Secondary);
        assert!(label_position(&output, "Recent").is_some());
        let output = fixture.click("Recent", PointerButton::Primary);
        assert!(label_position(&output, "Second note").is_some());

        fixture.workspace.copyholders.close(0);
        assert!(
            fixture
                .workspace
                .copyholders
                .reopen(&fixture.workspace.project, 0)
        );
        assert_eq!(fixture.recent(false), [fixture.second]);
        fixture
            .workspace
            .copyholders
            .step_history(&fixture.workspace.project, false, false)
            .unwrap();
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(false),
            Some(fixture.second)
        );
        assert_eq!(fixture.recent(false), [fixture.first]);
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(true),
            Some(fixture.nested)
        );
        fixture.assert_main_unchanged();

        let path = std::env::temp_dir().join(format!(
            "scribbler-copyholder-picker-{}.scbr",
            Uuid::new_v4()
        ));
        assert!(
            fixture
                .workspace
                .save_project_at(path.clone(), false, false)
        );
        fixture
            .workspace
            .request(crate::Action::CloseProject, &fixture.context);
        assert!(fixture.workspace.path.is_none());
        fixture.workspace.open_project_at(path.clone());
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(false),
            Some(fixture.second)
        );
        assert!(fixture.recent(false).is_empty());
        assert!(fixture.recent(true).is_empty());
        assert!(
            label_position(
                &fixture.click("Second note", PointerButton::Secondary),
                "Recent"
            )
            .is_none()
        );
        fixture.right = true;
        assert!(
            label_position(
                &fixture.click("Nested reference", PointerButton::Secondary),
                "Recent"
            )
            .is_none()
        );
        fixture
            .workspace
            .request(crate::Action::CloseProject, &fixture.context);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cip_02_header_bookmarks_only_use_the_owning_editor_and_keep_both_main_views() {
        let mut fixture = Fixture::new();
        fixture
            .workspace
            .copyholders
            .load(false, fixture.first, true, false);
        fixture
            .workspace
            .copyholders
            .load(true, fixture.second, true, false);
        let organization = fixture
            .workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default);
        for (owner, title, target) in [
            (
                Some(fixture.host),
                "Reference alias",
                ReferenceTarget::Item(fixture.nested),
            ),
            (
                Some(fixture.companion),
                "Companion bookmark",
                ReferenceTarget::Item(fixture.first),
            ),
            (
                None,
                "Project bookmark",
                ReferenceTarget::Item(fixture.second),
            ),
            (
                Some(fixture.host),
                "External bookmark",
                ReferenceTarget::External("https://example.com".into()),
            ),
        ] {
            organization.add_bookmark(owner, title, target).unwrap();
        }

        let output = fixture.click("First note", PointerButton::Secondary);
        assert!(label_position(&output, "Recent").is_none());
        let output = fixture.click("Host draft Bookmarks", PointerButton::Primary);
        assert!(label_position(&output, "Reference alias").is_some());
        for excluded in [
            "Companion bookmark",
            "Project bookmark",
            "External bookmark",
        ] {
            assert!(label_position(&output, excluded).is_none(), "{excluded}");
        }
        fixture.click("Reference alias", PointerButton::Primary);
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(false),
            Some(fixture.nested)
        );
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(true),
            Some(fixture.second)
        );
        fixture.assert_main_unchanged();
    }

    #[test]
    fn cip_03_deleted_recent_or_bookmark_target_is_omitted_and_cannot_replace_current() {
        let mut fixture = Fixture::new();
        fixture
            .workspace
            .copyholders
            .load(false, fixture.first, true, false);
        fixture
            .workspace
            .copyholders
            .load(false, fixture.second, true, false);
        fixture
            .workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .add_bookmark(
                Some(fixture.host),
                "Soon removed",
                ReferenceTarget::Item(fixture.first),
            )
            .unwrap();
        fixture.click("Second note", PointerButton::Secondary);
        let output = fixture.click("Recent", PointerButton::Primary);
        let stale = label_position(&output, "First note").unwrap();
        fixture.workspace.project.items[0]
            .children
            .retain(|item| item.id != fixture.first);
        fixture.click_position(stale, PointerButton::Primary);
        assert!(
            fixture
                .workspace
                .copyholders
                .navigate_to(&fixture.workspace.project, false, fixture.first)
                .is_none()
        );
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(false),
            Some(fixture.second)
        );
        let output = fixture.click("Second note", PointerButton::Secondary);
        assert!(label_position(&output, "Recent").is_none());
        assert!(label_position(&output, "Host draft Bookmarks").is_none());
        assert!(fixture.recent(false).is_empty());
        fixture.assert_main_unchanged();
    }

    #[test]
    fn cip_04_focused_copyholder_go_to_nested_item_replaces_that_pane() {
        let mut fixture = Fixture::new();
        fixture.right = true;
        fixture
            .workspace
            .copyholders
            .load(false, fixture.second, true, false);
        fixture
            .workspace
            .copyholders
            .load(true, fixture.first, true, false);
        fixture.click("First note manuscript", PointerButton::Primary);
        assert_eq!(
            fixture
                .workspace
                .copyholders
                .navigation_focus(&fixture.context),
            Some(true)
        );
        for label in ["Go To", "Research", "Field notes", "Nested reference"] {
            fixture.click(label, PointerButton::Primary);
        }
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(true),
            Some(fixture.nested)
        );
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(false),
            Some(fixture.second)
        );
        assert_eq!(
            fixture
                .workspace
                .copyholders
                .navigation_focus(&fixture.context),
            Some(true)
        );
        fixture.assert_main_unchanged();

        for label in ["Go To", "Research", "Field notes", "Open This Item"] {
            fixture.click(label, PointerButton::Primary);
        }
        assert_eq!(
            fixture.workspace.copyholders.navigation_item(true),
            Some(fixture.folder)
        );
        fixture.assert_main_unchanged();
    }
}
