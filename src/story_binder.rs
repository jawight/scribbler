use eframe::egui;
use scribbler::{
    metadata::{FieldValue, StoryType},
    project::{Item, Kind, Project},
};
use uuid::Uuid;

use crate::{ToolbarIcon, Workspace, editor_icon_menu, tr, walk};

#[derive(Default)]
pub(super) struct Controls {
    kind: Option<StoryType>,
    categories: Vec<String>,
    tags: Vec<Uuid>,
    book: Option<Uuid>,
    order: Order,
    descending: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Order {
    #[default]
    Binder,
    Name,
    Description,
    Field(Uuid),
}

impl Controls {
    pub(super) fn active(&self) -> bool {
        self.kind.is_some()
            || !self.categories.is_empty()
            || !self.tags.is_empty()
            || self.book.is_some()
            || self.order != Order::Binder
    }

    pub(super) fn items<'a>(&self, project: &'a Project, roots: &'a [Item]) -> Vec<&'a Item> {
        let filtered = self.kind.is_some()
            || !self.categories.is_empty()
            || !self.tags.is_empty()
            || self.book.is_some();
        let mut items: Vec<_> = walk(roots)
            .into_iter()
            .filter(|item| {
                matches!(item.kind, Kind::Text | Kind::Folder)
                    && !project.item_is_trashed(item.id)
                    && (!filtered || self.matches(project, item))
            })
            .collect();
        let field = match self.order {
            Order::Field(id) => project.metadata.fields.iter().find(|field| field.id == id),
            _ => None,
        };
        if self.order != Order::Binder {
            items.sort_by_cached_key(|item| {
                let value = match self.order {
                    Order::Binder | Order::Name => item.title.clone(),
                    Order::Description => item.text.clone(),
                    Order::Field(_) => field
                        .and_then(|field| {
                            Some(match item.metadata.custom.get(&field.id)? {
                                FieldValue::Text(value) | FieldValue::Date(value) => value.clone(),
                                FieldValue::Checkbox(value) => value.to_string(),
                                FieldValue::List(_) => field
                                    .assigned_caption(item.metadata.custom.get(&field.id))?
                                    .to_owned(),
                            })
                        })
                        .unwrap_or_default(),
                };
                (value.to_lowercase(), item.title.to_lowercase())
            });
            if self.descending {
                items.reverse();
            }
        }
        items
    }

    fn matches(&self, project: &Project, item: &Item) -> bool {
        self.kind
            .is_none_or(|kind| item.metadata.story_type == Some(kind))
            && self
                .book
                .is_none_or(|book| item.metadata.story_books.contains(&book))
            && (self.categories.is_empty() && self.tags.is_empty()
                || self.categories.contains(&item.metadata.story_category)
                || project
                    .organization_state
                    .as_ref()
                    .is_some_and(|organization| {
                        organization
                            .item_keywords(item.id)
                            .any(|tag| self.tags.contains(&tag.id))
                    }))
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, project: &Project) {
        let categories: std::collections::BTreeSet<_> = project
            .metadata
            .story_categories
            .iter()
            .map(|choice| choice.name.as_str())
            .chain(
                walk(&project.items)
                    .into_iter()
                    .map(|item| item.metadata.story_category.as_str()),
            )
            .filter(|name| !name.is_empty())
            .collect();
        let tags = project
            .organization_state
            .as_ref()
            .map_or(&[][..], |organization| organization.keywords());
        let books = project.planning_books();
        self.categories
            .retain(|category| categories.contains(category.as_str()));
        self.tags
            .retain(|tag| tags.iter().any(|keyword| keyword.id == *tag));
        self.book = self
            .book
            .filter(|id| books.iter().any(|book| book.id == *id));
        if matches!(self.order, Order::Field(id) if !project.metadata.fields.iter().any(|field| field.id == id))
        {
            self.order = Order::Binder;
        }

        let filter_count = usize::from(self.kind.is_some())
            + self.categories.len()
            + self.tags.len()
            + usize::from(self.book.is_some());
        let filter_label = if filter_count == 0 {
            tr("Filters").to_owned()
        } else {
            format!("{} ({filter_count})", tr("Filters"))
        };
        editor_icon_menu(ui, ToolbarIcon::ListFilter, &filter_label, |ui| {
            if ui.button(tr("Clear Filters")).clicked() {
                self.kind = None;
                self.categories.clear();
                self.tags.clear();
                self.book = None;
                ui.close();
            }
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    ui.strong(tr("Record Type"));
                    ui.selectable_value(&mut self.kind, None, tr("All Documents"));
                    for kind in StoryType::ALL {
                        ui.selectable_value(&mut self.kind, Some(kind), tr(kind.name()));
                    }
                    if !books.is_empty() {
                        ui.separator();
                        ui.strong(tr("Filter by book"));
                        ui.selectable_value(&mut self.book, None, tr("All Books"));
                        for book in books {
                            ui.selectable_value(&mut self.book, Some(book.id), &book.title);
                        }
                    }
                    if !categories.is_empty() || !tags.is_empty() {
                        ui.separator();
                        ui.weak(tr("Match any selected category or tag"));
                    }
                    if !categories.is_empty() {
                        ui.strong(tr("Categories"));
                        for category in categories {
                            crate::planning_view::filter_checkbox(
                                ui,
                                &mut self.categories,
                                category.to_owned(),
                                category,
                            );
                        }
                    }
                    if !tags.is_empty() {
                        ui.strong(tr("Tags"));
                        for tag in tags {
                            crate::planning_view::filter_checkbox(
                                ui,
                                &mut self.tags,
                                tag.id,
                                &tag.name,
                            );
                        }
                    }
                });
        });
        let order_name = match self.order {
            Order::Binder => tr("Binder Order"),
            Order::Name => tr("Name"),
            Order::Description => tr("Description"),
            Order::Field(id) => project
                .metadata
                .fields
                .iter()
                .find(|field| field.id == id)
                .map_or(tr("Binder Order"), |field| field.name.as_str()),
        };
        let sort_label = format!("{} · {order_name}", tr("Sort"));
        editor_icon_menu(ui, ToolbarIcon::List, &sort_label, |ui| {
            ui.selectable_value(&mut self.order, Order::Binder, tr("Binder Order"));
            ui.selectable_value(&mut self.order, Order::Name, tr("Name"));
            ui.selectable_value(&mut self.order, Order::Description, tr("Description"));
            for field in &project.metadata.fields {
                ui.selectable_value(&mut self.order, Order::Field(field.id), &field.name);
            }
            ui.add_enabled_ui(self.order != Order::Binder, |ui| {
                ui.checkbox(&mut self.descending, tr("Descending"));
            });
        });
    }
}

impl Workspace {
    pub(super) fn inspector_story_books(&mut self, ui: &mut egui::Ui, document: Uuid) -> bool {
        let books: Vec<_> = self
            .project
            .planning_books()
            .iter()
            .map(|book| (book.id, book.title.clone()))
            .collect();
        let Some(item) = self
            .project
            .get_mut(document)
            .filter(|item| item.metadata.story_type.is_some())
        else {
            return false;
        };
        if books.is_empty() {
            return false;
        }
        let before = item.metadata.story_books.clone();
        ui.menu_button(tr("Books"), |ui| {
            for (id, title) in &books {
                crate::planning_view::filter_checkbox(
                    ui,
                    &mut item.metadata.story_books,
                    *id,
                    title,
                );
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (id, title) in &books {
                if item.metadata.story_books.contains(id) {
                    ui.label(title);
                }
            }
        });
        if before != item.metadata.story_books {
            item.mark_modified();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::metadata::{FieldDefinition, FieldKind};

    #[test]
    fn binder_filters_and_sorts_documents_without_reordering_the_project() {
        let mut project = Project::new("Fixture");
        let field = FieldDefinition::new("Rank", FieldKind::Text);
        let mut east = Item::new("East", Kind::Text);
        let mut west = Item::new("West", Kind::Text);
        let mut note = Item::new("Note", Kind::Text);
        east.metadata.story_type = Some(StoryType::Place);
        west.metadata.story_type = Some(StoryType::Place);
        note.metadata.story_type = Some(StoryType::Note);
        east.metadata.story_category = "Coast".into();
        note.metadata.story_category = "Coast".into();
        east.metadata
            .custom
            .insert(field.id, FieldValue::Text("Z".into()));
        west.metadata
            .custom
            .insert(field.id, FieldValue::Text("A".into()));
        let organization = project
            .organization_state
            .get_or_insert_with(Default::default);
        let tag = organization.create_keyword("Port");
        organization.assign_keyword(west.id, tag).unwrap();
        let controls = Controls {
            kind: Some(StoryType::Place),
            categories: vec!["Coast".into()],
            tags: vec![tag],
            order: Order::Field(field.id),
            ..Default::default()
        };
        project.items[1].children = vec![east, west, note];
        project.metadata.fields.push(field);
        let results = controls.items(&project, &project.items);
        assert_eq!(
            results
                .iter()
                .map(|item| item.title.as_str())
                .collect::<Vec<_>>(),
            ["West", "East"]
        );
        assert_eq!(project.items[1].children[0].title, "East");
    }
}

#[cfg(test)]
#[test]
fn story_controls_are_available_from_the_binder_without_a_story_reference_page() {
    use egui::accesskit::{Action, ActionRequest, TreeId, TreeUpdate};

    let mut workspace = Workspace::blank();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let frame = |workspace: &mut Workspace, events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440.0, 720.0),
                )),
                ..Default::default()
            },
            |ui| {
                workspace.toolbar(ui);
                workspace.draw_binder(ui);
            },
        )
        .platform_output
        .accesskit_update
        .unwrap()
    };
    let node = |tree: &TreeUpdate, label| {
        tree.nodes
            .iter()
            .find_map(|(id, node)| (node.label() == Some(label)).then_some(*id))
    };
    let click = |workspace: &mut Workspace, tree: &TreeUpdate, label| {
        frame(
            workspace,
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: node(tree, label).unwrap_or_else(|| panic!("missing {label}")),
                data: None,
            })],
        )
    };
    let binder = frame(&mut workspace, vec![]);
    assert!(node(&binder, "Story Reference").is_none());
    assert!(node(&binder, "Sort · Binder Order").is_some());
    assert!(node(&binder, "Filters").is_some());
    let menu = click(&mut workspace, &binder, "More Binder actions");
    click(&mut workspace, &menu, "Categories and Fields…");
    assert!(workspace.project_settings.is_open());
    assert!(!workspace.planning_view.open);
}
