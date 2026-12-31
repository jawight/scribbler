use super::{Command, Page, PlanningView, Zoom};
use crate::{
    Workspace,
    text_group_navigation::{View, view_label},
    tr,
};
use eframe::egui::{self, RichText};
use scribbler::{
    planning::Timeline,
    project::{Item, Kind, Project},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum OutlineSource {
    #[default]
    Manuscript,
    Timeline,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum TimelineSource {
    #[default]
    Planning,
    Manuscript,
}

#[derive(Default)]
pub(super) struct WorkspacePages {
    outline_source: [OutlineSource; 2],
    outline_secondary: bool,
    pub(super) timeline_source: TimelineSource,
}

impl PlanningView {
    pub(crate) fn replaces_editor(&self) -> bool {
        self.open && self.page != Page::Outline
    }

    pub(crate) fn editor_secondary(&self, active: bool) -> bool {
        if self.open && self.page == Page::Outline {
            self.workspace_pages.outline_secondary
        } else {
            active
        }
    }

    pub(crate) fn shows_outline(&self, secondary: bool) -> bool {
        self.open
            && self.page == Page::Outline
            && self.workspace_pages.outline_secondary == secondary
    }

    pub(super) fn show_planning_page(&mut self, page: Page) {
        if page == Page::Timeline && (!self.open || self.page != page) {
            self.workspace_pages.timeline_source = TimelineSource::Planning;
        }
        self.open = true;
        self.page = page;
    }

    pub(crate) fn close_other_editor(&mut self) {
        if self.shows_outline(true) {
            self.open = false;
        }
    }

    pub(super) fn show_timeline_source(&mut self, ui: &mut egui::Ui) -> TimelineSource {
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.workspace_pages.timeline_source,
                TimelineSource::Planning,
                tr("Planning"),
            );
            ui.selectable_value(
                &mut self.workspace_pages.timeline_source,
                TimelineSource::Manuscript,
                tr("Manuscript"),
            );
        });
        self.workspace_pages.timeline_source
    }

    pub(super) fn show_manuscript_timeline(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        planning: Option<&Timeline>,
    ) -> Option<Command> {
        let draft = project.items.iter().find(|item| item.kind == Kind::Draft)?;
        if draft.children.is_empty() {
            ui.label(tr("Add Draft documents in the Binder to see them here."));
            return None;
        }

        let mut command = None;
        let mut place = None;
        ui.horizontal_wrapped(|ui| {
            if planning.is_none() && ui.button(tr("Create Planning Timeline")).clicked() {
                command = Some(Command::Create);
            }
            if ui
                .button(tr(if self.vertical {
                    "Chapters Across"
                } else {
                    "Chapters Down"
                }))
                .clicked()
            {
                self.vertical = !self.vertical;
            }
            egui::ComboBox::from_id_salt("manuscript timeline zoom")
                .selected_text(tr(self.zoom.name()))
                .show_ui(ui, |ui| {
                    for zoom in [Zoom::Compact, Zoom::Standard, Zoom::Large] {
                        ui.selectable_value(&mut self.zoom, zoom, tr(zoom.name()));
                    }
                });
        });
        ui.separator();

        egui::ScrollArea::both()
            .id_salt("manuscript timeline")
            .show(ui, |ui| {
                let layout = if self.vertical {
                    egui::Layout::top_down(egui::Align::Min)
                } else {
                    egui::Layout::left_to_right(egui::Align::Min)
                };
                ui.with_layout(layout, |ui| {
                    for (index, item) in draft.children.iter().enumerate() {
                        ui.push_id(item.id, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(self.zoom.width());
                                if item.kind == Kind::Folder {
                                    ui.label(RichText::new(&item.title).strong());
                                } else {
                                    ui.label(format!("{} {}", tr("Chapter"), index + 1));
                                }
                                for (depth, child) in manuscript_rows(item) {
                                    ui.push_id(child.id, |ui| {
                                        if child.kind == Kind::Folder {
                                            ui.horizontal(|ui| {
                                                ui.add_space(depth.min(6) as f32 * 8.0);
                                                ui.strong(&child.title);
                                            });
                                            return;
                                        }
                                        egui::Frame::group(ui.style()).show(ui, |ui| {
                                            ui.set_width(
                                                self.zoom.width()
                                                    - ui.spacing().item_spacing.x * 2.0,
                                            );
                                            ui.strong(&child.title);
                                            if let Some(synopsis) = &child.synopsis {
                                                ui.label(synopsis);
                                            }
                                            ui.horizontal_wrapped(|ui| {
                                                if ui.button(tr("Open Document")).clicked() {
                                                    command =
                                                        Some(Command::OpenManuscript(child.id));
                                                }
                                                if let Some(scene) = planning.and_then(|timeline| {
                                                    timeline.scenes.iter().find(|scene| {
                                                        scene.manuscript == Some(child.id)
                                                    })
                                                }) && ui.link(tr("Show in Planning")).clicked()
                                                {
                                                    self.reveal(scene.id);
                                                }
                                                let place_button = ui.add_enabled(
                                                    planning.is_some(),
                                                    egui::Button::new(tr(
                                                        "Place on Planning Timeline",
                                                    )),
                                                );
                                                if planning.is_none() {
                                                    let reason =
                                                        tr("Create a planning timeline first.");
                                                    crate::toolbar_icons::describe(
                                                        &place_button,
                                                        reason,
                                                    );
                                                    place_button
                                                        .clone()
                                                        .on_disabled_hover_text(reason);
                                                }
                                                if place_button.clicked() {
                                                    place = Some(child.id);
                                                }
                                            });
                                        });
                                    });
                                }
                            });
                        });
                    }
                });
            });
        if let Some(document) = place {
            self.begin_linked_scene(document, project);
        }
        command
    }
}

/// Draft items are projected in Binder preorder on each frame. No placement is stored.
fn manuscript_rows(heading: &Item) -> Vec<(usize, &Item)> {
    fn append<'a>(item: &'a Item, depth: usize, rows: &mut Vec<(usize, &'a Item)>) {
        if matches!(item.kind, Kind::Text | Kind::Folder) {
            rows.push((depth, item));
        }
        for child in &item.children {
            append(child, depth + 1, rows);
        }
    }
    let mut rows = Vec::new();
    if heading.kind == Kind::Folder {
        for child in &heading.children {
            append(child, 0, &mut rows);
        }
    } else {
        append(heading, 0, &mut rows);
    }
    rows
}

impl Workspace {
    pub(crate) fn workspace_view_buttons(&mut self, ui: &mut egui::Ui) {
        let secondary = self.active_secondary && self.secondary.is_some();
        let mode = self.editor_mode(secondary);
        let locked = self.locked_group_view(secondary);
        for (view, title) in [
            (View::Scrivenings, "Combined Editor"),
            (View::Corkboard, "Corkboard"),
            (View::Outline, "Outline"),
        ] {
            let planning_outline = self.planning_view.shows_outline(secondary);
            let manuscript = !self.planning_view.open
                || (self.planning_view.page == Page::Outline && !planning_outline);
            let selected =
                (manuscript && mode == Some(view)) || (planning_outline && view == View::Outline);
            if ui
                .add_enabled(
                    mode.is_some() || self.planning_view.open || view == View::Outline,
                    egui::Button::selectable(selected, view_label(title, locked == Some(view))),
                )
                .clicked()
            {
                let requested = if selected
                    && view == View::Scrivenings
                    && self.group_view_lock_target(secondary)
                        .is_some_and(|(_, collection)| !collection)
                {
                    View::Document
                } else {
                    view
                };
                self.choose_workspace_editor_view(secondary, requested);
            }
        }
        self.workspace_page_button(ui, Page::Timeline, "Timeline");
        self.workspace_page_button(ui, Page::Maps, "Maps");
    }

    pub(crate) fn workspace_page_commands(&mut self, ui: &mut egui::Ui) {
        for (page, title) in [(Page::Templates, "Templates"), (Page::Series, "Series")] {
            if self.workspace_page_button(ui, page, title) {
                ui.close();
            }
        }
    }

    fn workspace_page_button(&mut self, ui: &mut egui::Ui, page: Page, title: &str) -> bool {
        let clicked = ui
            .selectable_label(
                self.planning_view.open && self.planning_view.page == page,
                tr(title),
            )
            .clicked();
        if clicked {
            self.planning_view.show_planning_page(page);
        }
        clicked
    }

    pub(crate) fn choose_workspace_editor_view(&mut self, secondary: bool, view: View) {
        let leaving_plan =
            self.planning_view.replaces_editor() || self.planning_view.shows_outline(secondary);
        if view == View::Outline {
            if self.planning_view.workspace_pages.outline_source[usize::from(secondary)]
                == OutlineSource::Timeline
            {
                self.open_timeline_outline(secondary);
                return;
            }
        }

        if leaving_plan {
            self.planning_view.open = false;
            self.ensure_workspace_editor(secondary);
            if self.editor_mode(secondary) == Some(view) {
                return;
            }
        }
        self.choose_editor_view_tab(secondary, view);
    }

    fn ensure_workspace_editor(&mut self, secondary: bool) {
        if self.editor_mode(secondary).is_none()
            && let Some(draft) = self
                .project
                .items
                .iter()
                .find(|item| item.kind == Kind::Draft)
        {
            self.open_in_pane(Some(draft.id), secondary);
        }
    }

    fn open_timeline_outline(&mut self, secondary: bool) {
        self.planning_view.workspace_pages.outline_secondary = secondary;
        self.planning_view.workspace_pages.outline_source[usize::from(secondary)] =
            OutlineSource::Timeline;
        self.planning_view.show_planning_page(Page::Outline);
    }

    pub(crate) fn has_outline_source(&self, secondary: bool) -> bool {
        self.planning_view.shows_outline(secondary)
            || self.editor_mode(secondary) == Some(View::Outline)
    }

    /// Returns whether the planning outline should occupy this editor pane.
    pub(crate) fn workspace_outline_source(&mut self, ui: &mut egui::Ui, secondary: bool) -> bool {
        let previous = if self.planning_view.shows_outline(secondary) {
            OutlineSource::Timeline
        } else {
            OutlineSource::Manuscript
        };
        let label = |source| tr(match source {
            OutlineSource::Manuscript => "Manuscript",
            OutlineSource::Timeline => "Timeline",
        });
        let mut source = previous;
        crate::compact_dropdown(ui, ("outline source", secondary), label(previous), "Outline Source", |ui| {
            for option in [OutlineSource::Manuscript, OutlineSource::Timeline] {
                ui.selectable_value(&mut source, option, label(option));
            }
        });
        if source != previous {
            self.planning_view.workspace_pages.outline_source[usize::from(secondary)] = source;
            match source {
                OutlineSource::Timeline => self.open_timeline_outline(secondary),
                OutlineSource::Manuscript => {
                    self.planning_view.open = false;
                    self.ensure_workspace_editor(secondary);
                    if self.editor_mode(secondary) != Some(View::Outline) {
                        self.choose_editor_view(secondary, View::Outline);
                    }
                }
            }
        }
        source == OutlineSource::Timeline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manuscript_timeline_projects_draft_order_and_folder_depth() {
        let mut chapter = Item::new("Second chapter", Kind::Folder);
        let mut nested = Item::new("Subfolder", Kind::Folder);
        nested.children = vec![Item::new("Apple", Kind::Text)];
        chapter.children = vec![Item::new("Zebra", Kind::Text), nested];
        let standalone = Item::new("First chapter", Kind::Text);
        assert_eq!(
            manuscript_rows(&chapter)
                .into_iter()
                .map(|(depth, item)| (depth, item.title.as_str()))
                .collect::<Vec<_>>(),
            [(0, "Zebra"), (0, "Subfolder"), (1, "Apple")]
        );
        assert_eq!(manuscript_rows(&standalone)[0].1.id, standalone.id);

        let apple = chapter.children[1].children.remove(0);
        chapter.children.insert(0, apple);
        assert_eq!(manuscript_rows(&chapter)[0].1.title, "Apple");
    }

    #[test]
    fn combined_editor_button_toggles_container_text() {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        use scribbler::project::Item;

        for kind in [Kind::Folder, Kind::Text] {
            let mut workspace = Workspace::blank();
            let mut container = Item::new("Places", kind);
            container.text = "Container prose".into();
            container.children.push(Item::new("Scene", Kind::Text));
            let id = container.id;
            workspace.project.items[0].children.push(container);
            workspace.open_in_pane(Some(id), false);
            workspace.choose_workspace_editor_view(false, View::Scrivenings);
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let frame = |workspace: &mut Workspace, events| {
                ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                    workspace.workspace_view_buttons(ui);
                })
                .platform_output.accesskit_update.unwrap()
            };
            for view in [View::Document, View::Scrivenings] {
                let tree = frame(&mut workspace, vec![]);
                let (button, _) = tree.nodes.iter().find(|(_, node)| {
                    node.label() == Some("Combined Editor")
                }).unwrap();
                frame(&mut workspace, vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click,
                    target_tree: TreeId::ROOT,
                    target_node: *button,
                    data: None,
                })]);
                assert_eq!(workspace.editor_mode(false), Some(view));
                assert_eq!(workspace.selected, Some(id));
            }
        }
    }

    #[test]
    fn outline_source_is_independent_in_split_panes() {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        workspace.open_in_pane(Some(draft), false);
        workspace.open_in_pane(Some(draft), true);
        workspace.open_timeline_outline(true);
        assert!(workspace.planning_view.shows_outline(true));
        assert!(!workspace.planning_view.shows_outline(false));
        assert!(!workspace.planning_view.replaces_editor());
        assert_eq!(
            workspace.planning_view.workspace_pages.outline_source,
            [OutlineSource::Manuscript, OutlineSource::Timeline]
        );
        workspace.choose_workspace_editor_view(true, View::Corkboard);
        assert!(!workspace.planning_view.open);
        workspace.choose_workspace_editor_view(true, View::Outline);
        assert!(workspace.planning_view.shows_outline(true));
    }
}
