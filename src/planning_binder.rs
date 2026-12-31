use std::collections::{HashMap, HashSet};

use eframe::egui::{self, RichText, Sense, StrokeKind};
use scribbler::{
    planning::{Scene, TimelineScope},
    project::{DocumentIcon, Kind, Project},
};
use uuid::Uuid;

use crate::{BinderDrag, ToolbarIcon, Workspace, walk};

pub(super) enum Action {
    Open(Uuid),
    Link(Vec<Uuid>, TimelineScope, Uuid, Uuid),
    Move(TimelineScope, Uuid, Uuid, Uuid),
    Promote(Uuid),
    Icon(Uuid, Option<DocumentIcon>),
}

struct PlacementDrag {
    viewport: egui::ViewportId,
    scope: TimelineScope,
    scene: Uuid,
}

pub(super) struct Projection {
    id: Uuid,
    scoped: bool,
    scopes: Vec<Scope>,
    unplaced: Vec<Placement>,
    selected: Option<Uuid>,
    reveal: Option<Uuid>,
    pub(super) action: Option<Action>,
}

struct Scope {
    scope: TimelineScope,
    title: String,
    plotlines: Vec<Plotline>,
}

struct Plotline {
    id: Uuid,
    title: String,
    columns: Vec<Column>,
}

struct Column {
    id: Uuid,
    title: String,
    scenes: Vec<Placement>,
}

struct Placement {
    id: Uuid,
    document: Option<Uuid>,
    title: String,
    owned: bool,
    icon: Option<DocumentIcon>,
}

impl Projection {
    pub(super) fn capture(
        project: &Project,
        selected: Option<Uuid>,
        reveal: Option<Uuid>,
    ) -> Option<Self> {
        let mut timelines = project.planning_timelines().peekable();
        let owned = project
            .timeline_root()
            .map_or(&[][..], |root| root.children.as_slice());
        if timelines.peek().is_none() && owned.is_empty() {
            return None;
        }
        let documents: HashMap<_, _> = project
            .items
            .iter()
            .flat_map(|root| {
                walk(&root.children).into_iter().filter_map(move |item| {
                    (item.kind == Kind::Text).then_some((
                        item.id,
                        (
                            item.title.as_str(),
                            root.kind != Kind::Trash,
                            root.kind == Kind::Timeline,
                            item.icon,
                        ),
                    ))
                })
            })
            .collect();
        let mut placed_documents = HashSet::new();
        let scopes = timelines
            .map(|(scope, timeline)| {
                let mut stacks: HashMap<_, Vec<&Scene>> = HashMap::new();
                for scene in &timeline.scenes {
                    placed_documents.extend(scene.manuscript);
                    stacks
                        .entry((scene.plotline, scene.unit))
                        .or_default()
                        .push(scene);
                }
                Scope {
                    scope,
                    title: match scope {
                        TimelineScope::Main => "Series",
                        TimelineScope::Book(_) => {
                            project.planning_scope_title(scope).unwrap_or("Book")
                        }
                    }
                    .to_owned(),
                    plotlines: timeline
                        .plotlines
                        .iter()
                        .map(|line| Plotline {
                            id: line.id,
                            title: line.title.clone(),
                            columns: timeline
                                .units
                                .iter()
                                .enumerate()
                                .map(|(index, unit)| Column {
                                    id: unit.id,
                                    title: timeline.unit_title(index),
                                    scenes: stacks
                                        .remove(&(line.id, unit.id))
                                        .into_iter()
                                        .flatten()
                                        .map(|scene| {
                                            let metadata =
                                                scene.manuscript.and_then(|id| documents.get(&id));
                                            Placement {
                                                id: scene.id,
                                                document: scene.manuscript.filter(|_| {
                                                    metadata.is_some_and(|(_, live, _, _)| *live)
                                                }),
                                                title: metadata
                                                    .map_or(
                                                        scene.title.as_str(),
                                                        |(title, _, _, _)| *title,
                                                    )
                                                    .to_owned(),
                                                owned: metadata.is_some_and(
                                                    |(_, live, owned, _)| *live && *owned,
                                                ),
                                                icon: metadata.and_then(|(_, _, _, icon)| *icon),
                                            }
                                        })
                                        .collect(),
                                })
                                .collect(),
                        })
                        .collect(),
                }
            })
            .collect();
        let unplaced = owned
            .iter()
            .filter(|item| item.kind == Kind::Text && !placed_documents.contains(&item.id))
            .map(|item| Placement {
                id: item.id,
                document: Some(item.id),
                title: item.title.clone(),
                owned: true,
                icon: item.icon,
            })
            .collect();
        Some(Self {
            id: project.id,
            scoped: project.story_series.is_some(),
            scopes,
            unplaced,
            selected,
            reveal,
            action: None,
        })
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui) {
        let mut view = ProjectionView {
            selected: self.selected,
            reveal: self.reveal,
            action: &mut self.action,
        };
        let reveal_unplaced = self.reveal.is_some()
            && self
                .unplaced
                .iter()
                .any(|item| item.document == self.reveal);
        let reveal = reveal_unplaced || self.scopes.iter().any(|scope| scope.contains(self.reveal));
        let response = ToolbarIcon::ChartNoAxesGantt.collapsible_header(
            ui,
            ui.make_persistent_id(egui::Id::new(self.id)),
            RichText::new("Timeline").strong(),
            false,
            reveal,
            |ui| {
                for scope in &self.scopes {
                    // Keep empty destinations available while a compatible drag is active.
                    let show_drop_targets = scope.accepts_drag(ui.ctx());
                    if !show_drop_targets && !scope.plotlines.iter().any(Plotline::has_scenes) {
                        continue;
                    }
                    if self.scoped {
                        let key = match scope.scope {
                            TimelineScope::Main => self.id,
                            TimelineScope::Book(id) => id,
                        };
                        projection_header(
                            ui,
                            (key, "scope"),
                            &scope.title,
                            true,
                            scope.contains(self.reveal),
                            |ui| {
                                view.scope(ui, scope, show_drop_targets);
                            },
                        );
                    } else {
                        view.scope(ui, scope, show_drop_targets);
                    }
                }
                if !self.unplaced.is_empty() {
                    projection_header(
                        ui,
                        (self.id, "unplaced"),
                        "Unplaced Documents",
                        true,
                        reveal_unplaced,
                        |ui| {
                            for document in &self.unplaced {
                                view.scene(ui, None, document);
                            }
                        },
                    );
                }
            },
        );
        let hint = "Drop a Binder document on a column to add a shortcut";
        crate::toolbar_icons::describe(&response, hint);
        response.on_hover_text(hint);
    }
}

impl Scope {
    fn accepts_drag(&self, ctx: &egui::Context) -> bool {
        let viewport = ctx.viewport_id();
        egui::DragAndDrop::payload::<BinderDrag>(ctx).is_some_and(|drag| drag.source == viewport)
            || egui::DragAndDrop::payload::<PlacementDrag>(ctx)
                .is_some_and(|drag| drag.viewport == viewport && drag.scope == self.scope)
    }

    fn contains(&self, id: Option<Uuid>) -> bool {
        self.plotlines.iter().any(|line| line.contains(id))
    }
}

impl Plotline {
    fn has_scenes(&self) -> bool {
        self.columns.iter().any(|column| !column.scenes.is_empty())
    }

    fn contains(&self, id: Option<Uuid>) -> bool {
        self.columns.iter().any(|column| column.contains(id))
    }
}

impl Column {
    fn contains(&self, id: Option<Uuid>) -> bool {
        id.is_some() && self.scenes.iter().any(|scene| scene.document == id)
    }
}

struct ProjectionView<'a> {
    selected: Option<Uuid>,
    reveal: Option<Uuid>,
    action: &'a mut Option<Action>,
}

impl ProjectionView<'_> {
    fn scope(&mut self, ui: &mut egui::Ui, scope: &Scope, show_drop_targets: bool) {
        for line in &scope.plotlines {
            if !show_drop_targets && !line.has_scenes() {
                continue;
            }
            ToolbarIcon::LineDotLeftHorizontal.collapsible_header(
                ui,
                ui.make_persistent_id(egui::Id::new(line.id)),
                &line.title,
                true,
                line.contains(self.reveal),
                |ui| {
                    for column in &line.columns {
                        if !show_drop_targets && column.scenes.is_empty() {
                            continue;
                        }
                        let response = ToolbarIcon::LineDotTopVertical.collapsible_header(
                            ui,
                            ui.make_persistent_id(egui::Id::new((line.id, column.id))),
                            &column.title,
                            true,
                            column.contains(self.reveal),
                            |ui| {
                                for scene in &column.scenes {
                                    self.scene(ui, Some(scope.scope), scene);
                                }
                            },
                        );
                        self.drop_on_column(ui, &response, scope.scope, column.id, line.id);
                    }
                },
            );
        }
    }

    fn scene(&mut self, ui: &mut egui::Ui, scope: Option<TimelineScope>, scene: &Placement) {
        ui.push_id(scene.id, |ui| {
            let document = scene.document;
            let selected = document.is_some() && document == self.selected;
            let title = if scene.title.is_empty() {
                "Untitled Scene"
            } else {
                &scene.title
            };
            let response = ui
                .horizontal(|ui| {
                    if let Some(id) = document {
                        if let Some(icon) = crate::writing_utilities::pick_icon(
                            ui,
                            scene.icon,
                            ToolbarIcon::FileText,
                            false,
                            false,
                        ) {
                            *self.action = Some(Action::Icon(id, icon));
                        }
                    } else {
                        ui.add(ToolbarIcon::FileText.image(ui, ui.visuals().weak_text_color()));
                    }
                    let title = if document.is_some() {
                        RichText::new(title)
                    } else {
                        RichText::new(title).weak()
                    };
                    let button = egui::Button::selectable(selected, title);
                    if scope.is_some() {
                        ui.add(button.sense(Sense::click_and_drag()))
                    } else {
                        ui.add(button)
                    }
                })
                .inner;
            if self.reveal.is_some() && self.reveal == document {
                response.scroll_to_me(Some(egui::Align::Center));
                response.request_focus();
                self.reveal = None;
            }
            if let Some(id) = document {
                if response.clicked() {
                    *self.action = Some(Action::Open(id));
                }
                let description = if scene.owned {
                    "Timeline document"
                } else {
                    "Shortcut to Binder document"
                };
                crate::toolbar_icons::describe(&response, description);
                response.clone().on_hover_text(description);
                if scene.owned {
                    response.context_menu(|ui| {
                        if ui.button("Move to Draft").clicked() {
                            *self.action = Some(Action::Promote(id));
                            ui.close();
                        }
                    });
                }
            } else {
                let hint = "Linked document unavailable";
                crate::toolbar_icons::describe(&response, hint);
                response.clone().on_hover_text(hint);
            }
            if let Some(scope) = scope {
                response.dnd_set_drag_payload(PlacementDrag {
                    viewport: ui.ctx().viewport_id(),
                    scope,
                    scene: scene.id,
                });
            }
        });
    }

    fn drop_on_column(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        scope: TimelineScope,
        column: Uuid,
        plotline: Uuid,
    ) {
        let viewport = ui.ctx().viewport_id();
        let binder = response
            .dnd_hover_payload::<BinderDrag>()
            .filter(|drag| drag.source == viewport);
        let scene = response
            .dnd_hover_payload::<PlacementDrag>()
            .filter(|drag| drag.viewport == viewport && drag.scope == scope);
        if binder.is_none() && scene.is_none() {
            return;
        }
        ui.painter().rect_stroke(
            response.rect,
            2.0,
            ui.visuals().selection.stroke,
            StrokeKind::Inside,
        );
        if binder.is_some()
            && let Some(drag) = response.dnd_release_payload::<BinderDrag>()
        {
            *self.action = Some(Action::Link(drag.ids.clone(), scope, column, plotline));
        } else if scene.is_some()
            && let Some(drag) = response.dnd_release_payload::<PlacementDrag>()
        {
            *self.action = Some(Action::Move(scope, drag.scene, column, plotline));
        }
    }
}

fn projection_header(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash,
    title: impl Into<egui::WidgetText>,
    default_open: bool,
    reveal: bool,
    body: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    egui::CollapsingHeader::new(title)
        .id_salt(key)
        .default_open(default_open)
        .open(reveal.then_some(true))
        .show(ui, body)
        .header_response
}

#[derive(Clone, Copy)]
pub(super) struct TrashFlash {
    started: f64,
    reduced_motion: bool,
}

impl TrashFlash {
    pub(super) fn paint(self, ui: &egui::Ui, rect: egui::Rect) {
        let elapsed = ui.input(|input| input.time - self.started);
        if !(0.0..1.6).contains(&elapsed) {
            return;
        }
        let strength = if self.reduced_motion {
            1.0
        } else {
            (0.55 + 0.45 * (elapsed as f32 * std::f32::consts::TAU * 1.5).cos())
                * (1.0 - elapsed as f32 / 1.6)
        };
        let mut stroke = ui.visuals().selection.stroke;
        stroke.color = stroke.color.gamma_multiply(strength);
        stroke.width = 2.0;
        ui.painter()
            .rect_stroke(rect.expand(2.0), 4.0, stroke, StrokeKind::Inside);
        ui.ctx().request_repaint_after(if self.reduced_motion {
            std::time::Duration::from_secs_f64(1.6 - elapsed)
        } else {
            std::time::Duration::from_millis(33)
        });
    }
}

impl Workspace {
    pub(super) fn flash_planning_trash(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        let system_reduce_motion =
            objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        #[cfg(not(target_os = "macos"))]
        let system_reduce_motion = false;
        self.planning_trash_flash = Some(TrashFlash {
            started: ctx.input(|input| input.time),
            reduced_motion: system_reduce_motion || ctx.global_style().animation_time == 0.0,
        });
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::planning::{Book, DropPosition, PlanColor, Plotline, Series, Timeline, Unit};

    #[test]
    fn binder_timeline_projects_ordered_cells_and_shared_document_titles() {
        let mut project = Project::new("Book");
        let draft = project.items[0].children[0].id;
        let document = project.create_timeline_document("Draft scene".into(), String::new());
        let mut timeline = Timeline::new();
        timeline.units.push(Unit {
            title: "Aftermath".into(),
            ..Unit::default()
        });
        timeline.plotlines.push(Plotline {
            id: Uuid::new_v4(),
            title: "Investigation".into(),
            color: PlanColor::Teal,
        });
        let mut scene = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
        scene.manuscript = Some(document);
        let placement = scene.id;
        timeline.scenes.push(scene);
        let mut shortcut = Scene::new(timeline.units[1].id, timeline.plotlines[1].id);
        shortcut.manuscript = Some(draft);
        timeline.scenes.push(shortcut);
        assert!(timeline.move_scene(
            placement,
            timeline.units[1].id,
            timeline.plotlines[1].id,
            DropPosition::End,
        ));
        project.timeline = Some(timeline);

        let mut book = Book::new("Second book".into());
        let book_timeline = book.timeline.insert(Timeline::new());
        let mut shared = Scene::new(book_timeline.units[0].id, book_timeline.plotlines[0].id);
        shared.manuscript = Some(document);
        book_timeline.scenes.push(shared);
        project.story_series = Some(Series {
            title: "Series title".into(),
            books: vec![book],
            manuscript_book: None,
        });
        project.get_mut(document).unwrap().title = "Renamed scene".into();

        let projection = Projection::capture(&project, Some(draft), Some(document)).unwrap();
        assert!(projection.scoped);
        let [series, book] = projection.scopes.as_slice() else {
            panic!("expected series and book");
        };
        assert_eq!(book.title, "Second book");
        assert_eq!(series.plotlines[1].title, "Investigation");
        assert!(series.plotlines[0].columns[0].scenes.is_empty());
        let column = &series.plotlines[1].columns[1];
        assert_eq!(column.title, "Aftermath");
        assert_eq!(column.scenes[0].document, Some(draft));
        assert!(!column.scenes[0].owned);
        assert_eq!(column.scenes[1].document, Some(document));
        assert_eq!(column.scenes[1].id, placement);
        assert!(column.scenes[1].owned);
        assert_eq!(column.scenes[1].title, "Renamed scene");
        assert_eq!(
            book.plotlines[0].columns[0].scenes[0].title,
            "Renamed scene"
        );
        assert!(book.contains(Some(document)));
    }
    #[test]
    fn binder_timeline_keeps_unplaced_owned_documents_accessible() {
        let mut project = Project::new("Book");
        let document = project.create_timeline_document("Unplaced prose".into(), String::new());
        let projection = Projection::capture(&project, Some(document), Some(document)).unwrap();
        assert!(projection.scopes.is_empty());
        assert_eq!(projection.unplaced.len(), 1);
        assert_eq!(projection.unplaced[0].title, "Unplaced prose");
        assert_eq!(projection.unplaced[0].document, Some(document));

        let mut timeline = Timeline::new();
        let mut scene = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
        scene.manuscript = Some(document);
        timeline.scenes.push(scene);
        project.timeline = Some(timeline);
        let projection = Projection::capture(&project, None, None).unwrap();
        assert!(projection.unplaced.is_empty());
        assert!(projection.scopes[0].contains(Some(document)));
    }

    #[test]
    fn binder_timeline_hides_chapter_when_its_last_scene_is_removed() {
        let mut project = Project::new("Book");
        let mut timeline = Timeline::new();
        timeline.units[0].title = "Opening chapter".into();
        let unit = timeline.units[0].id;
        let line = timeline.plotlines[0].id;
        timeline
            .scenes
            .extend([Scene::new(unit, line), Scene::new(unit, line)]);
        project.timeline = Some(timeline);

        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let frame = |project: &Project, events| {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                Projection::capture(project, None, None).unwrap().show(ui);
            })
        };
        frame(&project, vec![]);
        let pos = frame(&project, vec![]).shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Timeline" => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        }).unwrap();
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&project, vec![egui::Event::PointerMoved(pos), pointer(true)]);
        frame(&project, vec![pointer(false)]);
        let chapter_visible = |project: &Project| {
            frame(project, vec![]).shapes.iter().any(|shape| {
                matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text() == "Opening chapter")
            })
        };
        assert!(chapter_visible(&project));
        project.timeline.as_mut().unwrap().scenes.pop();
        assert!(chapter_visible(&project));
        let last = project.timeline.as_mut().unwrap().scenes.pop().unwrap();
        assert!(!chapter_visible(&project));
        project.timeline.as_mut().unwrap().scenes.push(last);
        assert!(chapter_visible(&project));
    }

    #[test]
    fn binder_pointer_drag_onto_timeline_column_creates_link_action() {
        let mut project = Project::new("Book");
        let document = project.items[0].children[0].id;
        let mut timeline = Timeline::new();
        timeline.units[0].title = "Destination".into();
        let column = timeline.units[0].id;
        let plotline = timeline.plotlines[0].id;
        project.timeline = Some(timeline);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut source = egui::Pos2::ZERO;
        let mut frame = |events| {
            let mut projection = Projection::capture(&project, None, None).unwrap();
            let output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let drag = ui.add(egui::Button::new("Source").sense(Sense::click_and_drag()));
                    source = drag.rect.center();
                    drag.dnd_set_drag_payload(BinderDrag {
                        source: ctx.viewport_id(),
                        ids: vec![document],
                    });
                    projection.show(ui);
                },
            );
            let position = |label| {
                output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
            };
            (source, position("Destination"), position("Timeline").unwrap(), projection.action)
        };
        let click = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![]);
        let (_, _, timeline, _) = frame(vec![]);
        frame(vec![egui::Event::PointerMoved(timeline), click(timeline, true)]);
        frame(vec![click(timeline, false)]);
        let (source, destination, _, _) = frame(vec![]);
        assert!(destination.is_none(), "empty chapters are hidden at rest");
        frame(vec![egui::Event::PointerMoved(source), click(source, true)]);
        let (_, destination, _, _) = frame(vec![egui::Event::PointerMoved(
            source + egui::vec2(20.0, 0.0),
        )]);
        let destination = destination.expect("empty chapter appears as a drop target");
        let (_, _, _, action) = frame(vec![egui::Event::PointerMoved(destination)]);
        assert!(action.is_none());
        let (_, _, _, action) = frame(vec![click(destination, false)]);
        assert!(matches!(
            action,
            Some(Action::Link(ids, TimelineScope::Main, unit, line))
                if ids == [document] && unit == column && line == plotline
        ));
    }
    #[test]
    fn binder_timeline_shortcut_opens_original_document_in_active_split() {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        let research = workspace.project.items[1].id;
        let document = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(document).unwrap().title = "Original prose".into();
        workspace.project.get_mut(draft).unwrap().expanded = false;
        workspace.open_in_pane(Some(research), false);
        workspace.open_in_pane(Some(draft), true);
        let mut timeline = Timeline::new();
        let mut scene = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
        scene.manuscript = Some(document);
        timeline.scenes.push(scene);
        workspace.project.timeline = Some(timeline);

        workspace.project.maps.push(scribbler::maps::Map::new("World map", Uuid::new_v4()));

        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| workspace.navigator(ui),
            )
        };
        let position = |output: &egui::FullOutput, label| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
        };
        let click = |frame: &mut dyn FnMut(Vec<egui::Event>) -> egui::FullOutput, pos| {
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(pos), pointer(true)]);
            frame(vec![pointer(false)]);
        };

        frame(vec![]);
        let initial = frame(vec![]);
        assert!(position(&initial, "Original prose").is_none());
        assert!(position(&initial, "World map").is_none());
        click(&mut frame, position(&initial, "Maps").unwrap());
        let output = frame(vec![]);
        assert!(position(&output, "World map").is_some());
        click(&mut frame, position(&output, "Timeline").unwrap());
        let output = frame(vec![]);
        click(&mut frame, position(&output, "Original prose").unwrap());
        assert_eq!(workspace.selected, Some(research));
        assert_eq!(workspace.secondary, Some(document));
        assert!(workspace.active_secondary);
        assert_eq!(workspace.project.items[0].children[0].id, document);
    }

    #[test]
    fn open_owned_document_requires_explicit_draft_promotion() {
        let mut workspace = Workspace::blank();
        let document = workspace
            .project
            .create_timeline_document("Scene prose".into(), String::new());
        let draft = workspace.project.items[0].id;
        workspace.open_in_pane(Some(document), false);

        workspace.file_binder_selection(draft, false);
        workspace.apply_tree_action(crate::TreeAction::ChangeIndent(document, false));
        workspace.apply_tree_action(crate::TreeAction::DropItems(
            vec![document],
            draft,
            crate::BinderDrop::Into,
            false,
        ));
        assert!(workspace.project.owns_timeline_document(document));
        assert_eq!(workspace.project.get(document).unwrap().kind, Kind::Text);
        assert!(workspace.move_planned_document_to_draft(document));
        assert_eq!(
            workspace.project.items[0].children.last().unwrap().id,
            document
        );
    }
    #[test]
    fn adding_binder_child_to_draft_while_scene_editor_is_active() {
        let mut workspace = Workspace::blank();
        let document = workspace
            .project
            .create_timeline_document("Scene prose".into(), String::new());
        workspace.open_in_pane(Some(document), false);
        let draft = workspace.project.items[0].id;
        workspace.apply_tree_action(crate::TreeAction::CreateChild(draft));

        let folder = workspace.project.items[0].children.last().unwrap();
        assert_eq!(folder.kind, Kind::Text);
        assert_eq!(workspace.selected, Some(folder.id));
        assert!(workspace.project.owns_timeline_document(document));
        assert_eq!(workspace.project.timeline_root().unwrap().children.len(), 1);
    }
}
