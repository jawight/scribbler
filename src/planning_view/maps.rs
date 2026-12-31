use super::{Command, DocumentEdit, Page, PlanState, planning_modal};
use crate::{Workspace, editor_icon_menu, editor_menu, toolbar_icons::ToolbarIcon, tr, walk};
use eframe::egui::{self, Color32, Id, Pos2, Rect, Sense, Vec2, vec2};
use scribbler::{
    maps::{Map, MapPin, MapPosition, MapTarget},
    metadata::StoryType,
    project::{Item, Kind, Project},
};
use std::collections::VecDeque;
use uuid::Uuid;

const POSITION_MAX: f32 = MapPosition::SCALE as f32;

#[derive(Clone, Copy)]
struct Viewport {
    zoom: f32,
    pan: Vec2,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

impl Viewport {
    fn image_rect(self, canvas: Rect, size: Vec2) -> Rect {
        let fit = (canvas.width() / size.x).min(canvas.height() / size.y);
        Rect::from_center_size(canvas.center() + self.pan, size * (fit * self.zoom))
    }
}

fn point(image: Rect, position: MapPosition) -> Pos2 {
    image.min + image.size() * vec2(position.x as f32, position.y as f32) / POSITION_MAX
}

fn position(image: Rect, point: Pos2) -> Option<MapPosition> {
    image.contains(point).then(|| {
        let relative = (point - image.min) / image.size() * POSITION_MAX;
        MapPosition {
            x: relative.x.round() as u16,
            y: relative.y.round() as u16,
        }
    })
}

#[derive(Clone, Copy)]
struct ReturnTo {
    map: Uuid,
    pin: Uuid,
    link: Option<Uuid>,
    viewport: Viewport,
    origin: Option<Id>,
    show_items: bool,
}

#[derive(Clone, Copy)]
enum Placement {
    Add(MapPosition),
    Move(Uuid),
}

#[derive(Clone, Copy)]
enum ImageUse {
    Background(Option<Uuid>),
    LinkedImage(Uuid, Uuid, Option<Uuid>),
    Submap(Uuid, Uuid, Option<Uuid>),
}

pub(super) struct ImageDraft {
    use_for: ImageUse,
    title: String,
    background: Option<Uuid>,
    imported: Option<Item>,
    problem: Option<String>,
}

enum Dialog {
    Image(ImageDraft),
    Name {
        label: String,
        target: NameTarget,
        focus_name: bool,
    },
    Link {
        map: Uuid,
        pin: Uuid,
        link: Option<Uuid>,
        search: String,
    },
    Delete {
        map: Uuid,
        pin: Option<Uuid>,
    },
}

#[derive(Clone, Copy)]
pub(super) enum NameTarget {
    Map(Uuid),
    Pin(Uuid, Uuid),
    Document(Uuid, Uuid, Option<Uuid>, Option<StoryType>),
}

pub(super) enum MapCommand {
    Image(ImageDraft),
    Name(NameTarget, String),
    Delete(Uuid, Option<Uuid>),
    Place(Uuid, Option<Uuid>, MapPosition),
    MarkReviewed(Uuid),
    Link(Uuid, Uuid, Option<Uuid>, MapTarget),
    RemoveLink(Uuid, Uuid, Uuid),
    OrderLink(Uuid, Uuid, Uuid, isize),
    OpenEditor(Uuid),
    EditBesideMap(Uuid),
    RevealDocument(Uuid, egui::Context),
    Remember,
}

#[derive(Default)]
pub(super) struct MapsView {
    active: Option<Uuid>,
    remembered: Option<Uuid>,
    selected: Option<Uuid>,
    viewport: Viewport,
    trail: Vec<ReturnTo>,
    viewer: Option<Uuid>,
    show_items: bool,
    editing: bool,
    placement: Option<Placement>,
    dialog: Option<Dialog>,
    focus: Option<Id>,
    reveal_pin: Option<Uuid>,
    explanation: bool,
    textures: VecDeque<((Uuid, bool), Option<egui::TextureHandle>)>,
}

impl Workspace {
    pub(crate) fn maps_open(&mut self, map: Uuid) {
        self.planning_view.show_planning_page(Page::Maps);
        self.planning_view.maps.open_direct(map);
        self.remember_current_map();
    }

    pub(crate) fn maps_show_pin(&mut self, map: Uuid, pin: Uuid) {
        self.planning_view.show_planning_page(Page::Maps);
        self.planning_view.maps.open_direct(map);
        self.planning_view.maps.selected = Some(pin);
        self.planning_view.maps.show_items = true;
        self.planning_view.maps.focus = Some(pin_focus(map, pin));
        self.planning_view.maps.reveal_pin = Some(pin);
        self.remember_current_map();
    }

    fn maps_rename(&mut self, map: Uuid, pin: Option<Uuid>) {
        let Some(item) = self.project.map(map) else {
            return;
        };
        let (target, name) = if let Some(pin) = pin {
            let Some(pin) = item.pin(pin) else {
                return;
            };
            (
                NameTarget::Pin(map, pin.id),
                pin.display_label(&self.project.story_bible),
            )
        } else {
            (NameTarget::Map(map), item.title.as_str())
        };
        let name = name.to_owned();
        if self.planning_view.page != Page::Maps || !self.planning_view.open {
            self.maps_open(map);
        }
        self.planning_view.maps.begin_rename(target, &name);
    }

    pub(crate) fn inspector_document_map_pins(&mut self, ui: &mut egui::Ui, document: Uuid) {
        let target = MapTarget::Document(document);
        if target_title(&self.project, target).is_none() {
            return;
        }
        let is_place = self
            .project
            .get(document)
            .and_then(|item| item.metadata.story_type)
            == Some(StoryType::Place);
        let project = &self.project;
        let pins = || {
            project
                .maps
                .iter()
                .flat_map(|map| map.pins.iter().map(move |pin| (map, pin)))
        };
        let is_linked = |pin: &MapPin| pin.links.iter().any(|link| link.target == target);
        if !is_place && !pins().any(|(_, pin)| is_linked(pin)) {
            return;
        }
        ui.separator();
        ui.strong(tr("Map pins"));
        let label = |map: &Map, pin: &MapPin| {
            format!(
                "{} · {}",
                map.title,
                pin.display_label(&project.story_bible)
            )
        };

        let mut show = None;
        let mut rename = None;
        for (map, pin) in pins().filter(|(_, pin)| is_linked(pin)) {
            ui.push_id((map.id, pin.id), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ToolbarIcon::MapPin
                        .action(ui, "Show on Map", true)
                        .clicked()
                    {
                        show = Some((map.id, pin.id));
                    }
                    let map_name = format!("{} ·", map.title);
                    if ui
                        .add(egui::Label::new(map_name).sense(Sense::click()))
                        .double_clicked()
                    {
                        rename = Some((map.id, None));
                    }
                    let pin_name = pin.display_label(&project.story_bible);
                    if ui
                        .add(egui::Label::new(pin_name).sense(Sense::click()))
                        .double_clicked()
                    {
                        rename = Some((map.id, Some(pin.id)));
                    }
                });
            });
        }

        let mut associate = None;
        if is_place {
            ui.add_enabled_ui(pins().any(|(_, pin)| !is_linked(pin)), |ui| {
                ui.menu_button(tr("Associate Map Pin"), |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(250.0)
                        .show(ui, |ui| {
                            for (map, pin) in pins().filter(|(_, pin)| !is_linked(pin)) {
                                ui.push_id((map.id, pin.id), |ui| {
                                    if ui.button(label(map, pin)).clicked() {
                                        associate = Some((map.id, pin.id));
                                        ui.close();
                                    }
                                });
                            }
                        });
                });
            });
        }
        if let Some((map, pin)) = associate {
            self.run_map_command(MapCommand::Link(map, pin, None, target));
        }
        if let Some((map, pin)) = show {
            self.maps_show_pin(map, pin);
        }
        if let Some((map, pin)) = rename {
            self.maps_rename(map, pin);
        }
    }

    pub(crate) fn maps_open_link(&mut self, map: Uuid, pin: Uuid, link: Uuid, origin: Option<Id>) {
        self.planning_view.show_planning_page(Page::Maps);
        let view = &mut self.planning_view.maps;
        if view.active != Some(map) || view.viewer.is_some() {
            view.open_direct(map);
        }
        let command = view.open_link(&self.project, map, pin, link, origin);
        self.run_map_command(command);
    }

    pub(crate) fn remember_current_map(&mut self) {
        if let (Some(path), Some(map)) = (&self.path, self.planning_view.maps.remembered) {
            let saved = scribbler::preferences::ProjectMapsSession {
                project: self.project.id,
                map,
            };
            let key = crate::reference_project_path(path);
            if self.preferences.project_maps_sessions.get(&key) != Some(&saved) {
                self.preferences.project_maps_sessions.insert(key, saved);
                self.persist_preferences();
            }
        }
    }

    pub(crate) fn restore_map_session(&mut self) {
        if let Some(saved) = self
            .path
            .as_ref()
            .map(|path| crate::reference_project_path(path))
            .and_then(|path| self.preferences.project_maps_sessions.get(&path))
            .filter(|saved| saved.project == self.project.id)
        {
            self.planning_view.show_planning_page(Page::Maps);
            self.planning_view.maps.remembered = Some(saved.map);
            if self.project.map(saved.map).is_some() {
                self.planning_view.maps.open_direct(saved.map);
            }
        }
    }

    pub(crate) fn invalidate_map_image(&mut self, id: Uuid) {
        self.planning_view
            .maps
            .textures
            .retain(|((item, _), _)| *item != id);
        self.rich_editor.invalidate_binder_image_preview(id);
    }

    pub(crate) fn invalidate_map_images(&mut self) {
        self.planning_view.maps.textures.clear();
        self.rich_editor.clear_image_previews();
    }

    pub(super) fn run_map_command(&mut self, command: MapCommand) {
        let mut state = PlanState::capture(&self.project);
        let mut research = None;
        let mut opening = None;
        match command {
            MapCommand::Remember => return self.remember_current_map(),
            MapCommand::EditBesideMap(id) => {
                if target_title(&self.project, MapTarget::Document(id)).is_some() {
                    self.open_binder_document_beside(id, self.active_secondary);
                }
                return;
            }
            MapCommand::RevealDocument(id, ctx) => {
                self.reveal_reference_in_binder(&ctx, ctx.viewport_id(), Some(id));
                return;
            }
            MapCommand::OpenEditor(id) => {
                if target_title(&self.project, MapTarget::Document(id)).is_some() {
                    self.remember_current_map();
                    self.planning_view.open = false;
                    self.open_in_pane(Some(id), self.active_secondary);
                }
                return;
            }
            MapCommand::Image(draft) => {
                let image = draft
                    .imported
                    .as_ref()
                    .map(|item| item.id)
                    .or(draft.background);
                let Some(image) = image else { return };
                if draft.imported.is_none()
                    && let Err(error) = self.project.map_background_bytes(image)
                {
                    self.problem = Some(format!("{} {error}", tr("Map image unavailable.")));
                    self.planning_view.maps.dialog = Some(Dialog::Image(draft));
                    return;
                }
                research = draft.imported;
                match draft.use_for {
                    ImageUse::Background(Some(id)) => {
                        let Some(map) = state.maps.iter_mut().find(|map| map.id == id) else {
                            return;
                        };
                        map.background = image;
                        map.needs_placement_review = true;
                    }
                    ImageUse::Background(None) => {
                        let map = Map::new(draft.title, image);
                        opening = Some(map.id);
                        state.maps.push(map);
                    }
                    ImageUse::LinkedImage(map, pin, link) => {
                        if !apply_link(&mut state.maps, map, pin, link, MapTarget::Image(image)) {
                            return;
                        }
                    }
                    ImageUse::Submap(map, pin, link) => {
                        let submap = Map::new(draft.title, image);
                        if !apply_link(&mut state.maps, map, pin, link, MapTarget::Map(submap.id)) {
                            return;
                        }
                        state.maps.push(submap);
                    }
                }
            }
            MapCommand::Name(target, label) => match target {
                NameTarget::Map(id) => {
                    let Some(map) = state.maps.iter_mut().find(|map| map.id == id) else {
                        return;
                    };
                    map.title = label;
                }
                NameTarget::Pin(map, pin) => {
                    let Some(pin) = pin_mut(&mut state.maps, map, pin) else {
                        return;
                    };
                    pin.rename(&mut state.bible, label);
                }
                NameTarget::Document(map, pin, link, kind) => {
                    let mut document = Item::new(label, Kind::Text);
                    document.metadata.story_type = kind;
                    if kind.is_some() {
                        document.included = false;
                    }
                    if !apply_link(
                        &mut state.maps,
                        map,
                        pin,
                        link,
                        MapTarget::Document(document.id),
                    ) {
                        return;
                    }
                    research = Some(document);
                }
            },
            MapCommand::Delete(map, Some(pin)) => {
                if let Some(map) = state.maps.iter_mut().find(|candidate| candidate.id == map) {
                    map.pins.retain(|candidate| candidate.id != pin);
                }
            }
            MapCommand::Delete(id, None) => state.maps.retain(|map| map.id != id),
            MapCommand::Place(map, pin, position) => {
                if let Some(pin) = pin {
                    let Some(pin) = pin_mut(&mut state.maps, map, pin) else {
                        return;
                    };
                    pin.position = position;
                } else {
                    let Some(map) = state.maps.iter_mut().find(|candidate| candidate.id == map)
                    else {
                        return;
                    };
                    let pin = MapPin::new(tr("New Pin"), position);
                    self.planning_view.maps.selected = Some(pin.id);
                    self.planning_view.maps.dialog = Some(Dialog::Name {
                        label: String::new(),
                        target: NameTarget::Pin(map.id, pin.id),
                        focus_name: true,
                    });
                    map.pins.push(pin);
                }
            }
            MapCommand::MarkReviewed(id) => {
                if let Some(map) = state.maps.iter_mut().find(|map| map.id == id) {
                    map.needs_placement_review = false;
                }
            }
            MapCommand::Link(map, pin, link, target) => {
                if !apply_link(&mut state.maps, map, pin, link, target) {
                    return;
                }
            }
            MapCommand::RemoveLink(map, pin, id) => {
                if let Some(pin) = pin_mut(&mut state.maps, map, pin) {
                    pin.links.retain(|link| link.id != id);
                }
            }
            MapCommand::OrderLink(map, pin, id, offset) => {
                if let Some(pin) = pin_mut(&mut state.maps, map, pin)
                    && let Some(index) = pin.links.iter().position(|link| link.id == id)
                    && let Some(next) = index.checked_add_signed(offset)
                    && next < pin.links.len()
                {
                    pin.links.swap(index, next);
                }
            }
        }
        if let Some(item) = research {
            let mut candidate = self.project.clone();
            let Some(parent) = candidate
                .items
                .iter()
                .find(|item| item.kind == Kind::Research)
                .map(|item| item.id)
            else {
                self.problem = Some(tr("Research folder is unavailable.").into());
                return;
            };
            if !candidate.insert(item.clone(), parent, None) {
                return;
            }
            let item = Box::new(item);
            self.commit_plan_and_documents(
                state,
                Some(candidate.items),
                vec![DocumentEdit::ResearchCreate { item, parent }],
            );
        } else {
            self.commit_plan(state);
        }
        if let Some(map) = opening {
            self.maps_open(map);
        }
    }
}

fn pin_mut(maps: &mut [Map], map: Uuid, pin: Uuid) -> Option<&mut MapPin> {
    maps.iter_mut()
        .find(|candidate| candidate.id == map)?
        .pins
        .iter_mut()
        .find(|candidate| candidate.id == pin)
}

fn apply_link(
    maps: &mut [Map],
    map: Uuid,
    pin: Uuid,
    link: Option<Uuid>,
    target: MapTarget,
) -> bool {
    let Some(pin) = pin_mut(maps, map, pin) else {
        return false;
    };
    if let Some(link) = link {
        pin.relink(link, target)
    } else {
        pin.add_link(target).is_some()
    }
}

fn pin_focus(map: Uuid, pin: Uuid) -> Id {
    Id::new(("map pin row", map, pin))
}

fn link_focus(map: Uuid, pin: Uuid, link: Uuid) -> Id {
    Id::new(("map link row", map, pin, link))
}

fn active_item(project: &Project, id: Uuid) -> Option<&Item> {
    let item = project.get(id)?;
    if project.item_is_trashed(id) {
        return None;
    }
    Some(item)
}

fn document_link_target(item: &Item) -> bool {
    item.kind == Kind::Text && !item.has_linked_media() && item.attachments.is_empty()
}

fn target_title(project: &Project, target: MapTarget) -> Option<&str> {
    match target {
        MapTarget::Map(id) => project.map(id).map(|map| map.title.as_str()),
        MapTarget::Image(id) => active_item(project, id)
            .filter(|_| project.binder_image_document(id).is_some())
            .map(|item| item.title.as_str()),
        MapTarget::Document(id) => active_item(project, id)
            .filter(|item| document_link_target(item))
            .map(|item| item.title.as_str()),
    }
}

fn target_type(target: MapTarget) -> &'static str {
    match target {
        MapTarget::Map(_) => "Submap",
        MapTarget::Image(_) => "Image",
        MapTarget::Document(_) => "Document",
    }
}

impl MapsView {
    pub(super) fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    fn open_direct(&mut self, map: Uuid) {
        if self.active != Some(map) {
            self.viewport = Viewport::default();
            self.trail.clear();
        }
        self.active = Some(map);
        self.remembered = Some(map);
        self.selected = None;
        self.viewer = None;
        self.show_items = false;
        self.dialog = None;
        self.placement = None;
        self.reveal_pin = None;
        self.explanation = false;
    }

    fn picker(&mut self, explanation: bool) {
        self.active = None;
        self.viewer = None;
        self.selected = None;
        self.placement = None;
        self.reveal_pin = None;
        self.trail.clear();
        self.explanation = explanation;
    }

    fn open_link(
        &mut self,
        project: &Project,
        map: Uuid,
        pin: Uuid,
        link: Uuid,
        origin: Option<Id>,
    ) -> MapCommand {
        let Some(link) = project
            .map(map)
            .and_then(|map| map.pin(pin))
            .and_then(|pin| pin.links.iter().find(|item| item.id == link))
        else {
            return MapCommand::Remember;
        };
        self.selected = Some(pin);
        if target_title(project, link.target).is_none()
            || matches!(link.target, MapTarget::Image(id) if project.binder_image_bytes(id).is_err())
        {
            self.show_items = true;
            return MapCommand::Remember;
        }
        if let MapTarget::Document(id) = link.target {
            return MapCommand::OpenEditor(id);
        }
        self.trail.push(ReturnTo {
            map,
            pin,
            link: Some(link.id),
            viewport: self.viewport,
            origin,
            show_items: self.show_items,
        });
        self.placement = None;
        if let MapTarget::Map(id) = link.target {
            self.active = Some(id);
            self.remembered = Some(id);
            self.viewport = Viewport::default();
            self.selected = None;
            self.show_items = false;
        } else if let MapTarget::Image(id) = link.target {
            self.viewer = Some(id);
        }
        MapCommand::Remember
    }

    fn back(&mut self, project: &Project, ctx: &egui::Context) {
        let Some(source) = self.trail.pop() else {
            return;
        };
        let Some(pin) = project.map(source.map).and_then(|map| map.pin(source.pin)) else {
            self.picker(true);
            return;
        };
        self.active = Some(source.map);
        self.remembered = Some(source.map);
        self.selected = Some(source.pin);
        self.viewport = source.viewport;
        self.show_items = source.show_items;
        self.viewer = None;
        self.placement = None;
        self.focus = Some(pin_focus(source.map, source.pin));
        if let Some(link) = source
            .link
            .filter(|id| pin.links.iter().any(|link| link.id == *id))
        {
            if let Some(origin) = source.origin.filter(|id| {
                ctx.read_response(*id)
                    .is_some_and(|response| response.enabled())
            }) {
                ctx.memory_mut(|memory| memory.request_focus(origin));
                self.focus = None;
            } else if source.show_items && pin.links.len() > 1 {
                self.focus = Some(link_focus(source.map, source.pin, link));
            }
        }
    }

    fn begin_image(&mut self, use_for: ImageUse, title: String) {
        self.dialog = Some(Dialog::Image(ImageDraft {
            use_for,
            title,
            background: None,
            imported: None,
            problem: None,
        }));
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, project: &Project) -> Option<Command> {
        let mut command = None;
        let back_shortcut = !self.trail.is_empty()
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::ALT, egui::Key::ArrowLeft));
        if self.viewer.is_some() || self.active.is_some() || !self.trail.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if back_shortcut || (!self.trail.is_empty() && ui.button(tr("Back")).clicked()) {
                    self.back(project, ui.ctx());
                    command = Some(MapCommand::Remember);
                }
                if self.viewer.is_none()
                    && let Some(map) = self.active.and_then(|id| project.map(id))
                {
                    self.map_toolbar(ui, map);
                }
            });
        }

        if self.active.is_some_and(|id| project.map(id).is_none()) && self.trail.is_empty() {
            self.picker(false);
        }

        if let Some(image) = self.viewer {
            self.show_image(ui, project, image);
        } else if let Some(map) = self.active.and_then(|id| project.map(id)) {
            self.show_map(ui, project, map, &mut command);
        } else {
            ui.horizontal(|ui| {
                ui.heading(tr("Maps"));
                if ToolbarIcon::Plus.action(ui, "New Map", true).clicked() {
                    self.begin_image(ImageUse::Background(None), String::new());
                }
            });
            if self.explanation {
                ui.label(tr(
                    "Back could not return because the source pin or map was deleted.",
                ));
            }
            egui::ScrollArea::vertical()
                .id_salt("map picker")
                .show(ui, |ui| {
                    for map in &project.maps {
                        if ui.button(&map.title).clicked() {
                            self.open_direct(map.id);
                            command = Some(MapCommand::Remember);
                        }
                    }
                });
        }
        if let Some(command) = self.show_dialog(ui.ctx(), project) {
            return Some(Command::Maps(command));
        }
        command.map(Command::Maps)
    }

    fn begin_rename(&mut self, target: NameTarget, name: &str) {
        self.dialog = Some(Dialog::Name {
            label: name.to_owned(),
            target,
            focus_name: true,
        });
    }

    fn map_toolbar(&mut self, ui: &mut egui::Ui, map: &Map) {
        if ToolbarIcon::House.action(ui, "Map Picker", true).clicked() {
            self.picker(false);
            return;
        }
        if crate::toolbar_icon(ui, ToolbarIcon::Pencil, "Edit Map", Some(self.editing)).clicked() {
            self.editing = !self.editing;
        }
        if self.editing {
            editor_icon_menu(ui, ToolbarIcon::Gear, "Map Actions", |ui| {
                if ui.button(tr("Rename Map")).clicked() {
                    self.begin_rename(NameTarget::Map(map.id), &map.title);
                    ui.close();
                }
                if ui.button(tr("Replace Map Image")).clicked() {
                    self.begin_image(ImageUse::Background(Some(map.id)), map.title.clone());
                    ui.close();
                }
                if ui.button(tr("Delete Map")).clicked() {
                    self.dialog = Some(Dialog::Delete {
                        map: map.id,
                        pin: None,
                    });
                    ui.close();
                }
            });
        } else {
            self.placement = None;
        }
        editor_menu(ui, tr("Zoom"), "Zoom", |ui| {
            if ui.button(tr("Zoom Out")).clicked() {
                self.viewport.zoom = (self.viewport.zoom / 1.25).max(1.0);
                ui.close();
            }
            if ui.button(tr("Zoom In")).clicked() {
                self.viewport.zoom = (self.viewport.zoom * 1.25).min(16.0);
                ui.close();
            }
            if ui.button(tr("Fit Map")).clicked() {
                self.viewport = Viewport::default();
                ui.close();
            }
        });
        let title = egui::Label::new(egui::RichText::new(&map.title).heading());
        if ui.add(title.sense(Sense::click())).double_clicked() {
            self.begin_rename(NameTarget::Map(map.id), &map.title);
        }
    }

    fn show_map(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        map: &Map,
        command: &mut Option<MapCommand>,
    ) {
        if map.needs_placement_review {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Review pin positions after replacing the map image."));
                if self.editing && ui.button(tr("Mark Placement Review Complete")).clicked() {
                    *command = Some(MapCommand::MarkReviewed(map.id));
                }
            });
        }
        if self.placement.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Choose a position on the map."));
                if let Some(Placement::Add(mut position)) = self.placement {
                    let position_menu =
                        egui::containers::menu::MenuButton::new(tr("Enter Pin Coordinates"))
                            .config(
                                egui::containers::menu::MenuConfig::new()
                                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                            );
                    let (_, popup) = position_menu.ui(ui, |ui| {
                        position_fields(ui, &mut position);
                        if ui.button(tr("Place Pin")).clicked() {
                            ui.close();
                            true
                        } else {
                            false
                        }
                    });
                    if popup.is_some_and(|popup| popup.inner) {
                        self.placement = None;
                        *command = Some(MapCommand::Place(map.id, None, position));
                    } else {
                        self.placement = Some(Placement::Add(position));
                    }
                }
                if ui.button(tr("Cancel Placement")).clicked() {
                    self.placement = None;
                }
            });
        }

        let available = ui.available_size();
        if available.x >= 720.0 {
            let sidebar = 270.0;
            ui.horizontal_top(|ui| {
                self.show_canvas(
                    ui,
                    project,
                    map,
                    vec2(
                        available.x - sidebar - ui.spacing().item_spacing.x,
                        available.y,
                    ),
                    command,
                );
                ui.vertical(|ui| {
                    ui.set_width(sidebar);
                    self.show_pin_list(ui, project, map, available.y, command);
                });
            });
        } else {
            let canvas = (available.y * 0.58).max(60.0);
            self.show_canvas(ui, project, map, vec2(available.x, canvas), command);
            self.show_pin_list(
                ui,
                project,
                map,
                (available.y - canvas - 8.0).max(60.0),
                command,
            );
        }
    }

    fn show_canvas(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        map: &Map,
        size: Vec2,
        command: &mut Option<MapCommand>,
    ) {
        let Some(texture) = self.texture(ui.ctx(), project, map.background, false) else {
            ui.allocate_ui_with_layout(
                size.max(vec2(1.0, 1.0)),
                egui::Layout::centered_and_justified(egui::Direction::TopDown),
                |ui| {
                    ui.label(tr("Map image unavailable. Use the pin list to explore."));
                },
            );
            return;
        };
        let (canvas, response) =
            ui.allocate_exact_size(size.max(vec2(1.0, 1.0)), Sense::click_and_drag());
        let painter = ui
            .painter()
            .with_clip_rect(ui.clip_rect().intersect(canvas));
        if response.dragged() {
            self.viewport.pan += response.drag_delta();
        }
        if response.hovered() {
            let zoom = ui.input(|input| input.zoom_delta());
            if zoom != 1.0 {
                self.viewport.zoom = (self.viewport.zoom * zoom).clamp(1.0, 16.0);
            }
        }
        let texture_size = texture.size_vec2();
        let image = self.viewport.image_rect(canvas, texture_size);
        self.viewport.pan = self.viewport.pan.clamp(
            -(canvas.size() + image.size()) * 0.45,
            (canvas.size() + image.size()) * 0.45,
        );
        let mut image = self.viewport.image_rect(canvas, texture_size);
        if let Some(pin) = self.reveal_pin.take().and_then(|id| map.pin(id)) {
            let anchor = point(image, pin.position);
            if !canvas.contains(anchor) {
                self.viewport.pan += canvas.center() - anchor;
                image = self.viewport.image_rect(canvas, texture_size);
            }
        }
        painter.rect_filled(canvas, 0.0, ui.visuals().panel_fill);
        painter.image(
            texture.id(),
            image,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        let mut clicked_pin = None;
        for pin in &map.pins {
            let anchor = point(image, pin.position);
            if !canvas.contains(anchor) {
                continue;
            }
            let color = if self.selected == Some(pin.id) {
                Color32::from_rgb(166, 45, 33)
            } else {
                Color32::from_rgb(25, 78, 153)
            };
            painter.circle_filled(anchor, 8.0, color);
            painter.circle_stroke(anchor, 8.0, egui::Stroke::new(2.0_f32, Color32::WHITE));
            let label = pin.display_label(&project.story_bible);
            let label = painter.layout_no_wrap(
                label.to_owned(),
                egui::FontId::proportional(13.0),
                Color32::WHITE,
            );
            let label_rect =
                Rect::from_min_size(anchor + vec2(11.0, -label.size().y / 2.0), label.size())
                    .expand2(vec2(4.0, 2.0));
            painter.rect_filled(label_rect, 3.0, color);
            painter.galley(label_rect.min + vec2(4.0, 2.0), label, Color32::WHITE);
            if response.clicked()
                && self.placement.is_none()
                && response
                    .interact_pointer_pos()
                    .is_some_and(|p| p.distance(anchor) <= 12.0 || label_rect.contains(p))
            {
                clicked_pin = Some(pin.id);
            }
        }
        if let Some(pin) = clicked_pin.and_then(|id| map.pin(id)) {
            if response.double_clicked() && self.selected == Some(pin.id) {
                self.begin_rename(
                    NameTarget::Pin(map.id, pin.id),
                    pin.display_label(&project.story_bible),
                );
            }
            self.selected = Some(pin.id);
            self.show_items = true;
            self.focus = Some(pin_focus(map.id, pin.id));
        } else if response.clicked()
            && let Some(placement) = self.placement
            && let Some(position) = response
                .interact_pointer_pos()
                .and_then(|p| position(image, p))
        {
            self.placement = None;
            *command = Some(MapCommand::Place(
                map.id,
                match placement {
                    Placement::Add(_) => None,
                    Placement::Move(pin) => Some(pin),
                },
                position,
            ));
        }
    }
}

impl MapsView {
    fn show_pin_list(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        map: &Map,
        height: f32,
        command: &mut Option<MapCommand>,
    ) {
        let top = ui.cursor().top();
        let pin_list_height = if self.selected.and_then(|id| map.pin(id)).is_some() {
            height * 0.42
        } else {
            height
        };
        egui::ScrollArea::vertical()
            .id_salt(("map pin list", map.id))
            .max_height(pin_list_height)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(tr("Pins"));
                    if self.editing && ToolbarIcon::Plus.action(ui, "Add Pin", true).clicked() {
                        self.placement = Some(Placement::Add(MapPosition { x: 0, y: 0 }));
                    }
                });
                if map.pins.is_empty() {
                    ui.label(tr("No pins on this map."));
                }
                let width = ui.available_width();
                let gap = ui.spacing().item_spacing.x;
                let columns = (((width + gap) / (96.0 + gap)) as usize).max(1);
                let cell_width = ((width + gap) / columns as f32 - gap).max(1.0);
                egui::Grid::new(("map pins", map.id))
                    .num_columns(columns)
                    .min_col_width(cell_width)
                    .max_col_width(cell_width)
                    .show(ui, |ui| {
                        for (index, pin) in map.pins.iter().enumerate() {
                            let label = pin.display_label(&project.story_bible);
                            let response = ui
                                .push_id(pin.id, |ui| {
                                    ui.add(
                                        egui::Button::selectable(
                                            self.selected == Some(pin.id),
                                            label,
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(label)
                                })
                                .inner;
                            self.focus_row(pin_focus(map.id, pin.id), &response);
                            if response.double_clicked() {
                                self.begin_rename(NameTarget::Pin(map.id, pin.id), label);
                            } else if response.clicked() {
                                self.selected = Some(pin.id);
                                self.show_items = true;
                            }
                            if (index + 1) % columns == 0 {
                                ui.end_row();
                            }
                        }
                    });
            });
        if self.active != Some(map.id) || self.viewer.is_some() {
            return;
        }
        let Some(pin) = self.selected.and_then(|id| map.pin(id)) else {
            return;
        };
        if !self.editing && !self.show_items && pin.links.len() != 1 {
            return;
        }
        ui.separator();
        let items_height = (height - (ui.cursor().top() - top)).max(45.0);
        egui::ScrollArea::vertical()
            .id_salt(("map pin items", map.id, pin.id))
            .max_height(items_height)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if self.editing {
                        self.pin_actions(ui, project, map, pin);
                        egui::containers::menu::MenuButton::new(tr("Pin Position"))
                            .config(
                                egui::containers::menu::MenuConfig::new()
                                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                            )
                            .ui(ui, |ui| self.pin_position(ui, map, pin, command));
                    }
                    if ToolbarIcon::LinkHorizontal
                        .action(ui, "Add Link", true)
                        .clicked()
                    {
                        self.dialog = Some(Dialog::Link {
                            map: map.id,
                            pin: pin.id,
                            link: None,
                            search: String::new(),
                        });
                    }
                });
                let pin_name = pin.display_label(&project.story_bible);
                let title = egui::Label::new(egui::RichText::new(pin_name).strong());
                if ui.add(title.sense(Sense::click())).double_clicked() {
                    self.begin_rename(NameTarget::Pin(map.id, pin.id), pin_name);
                }
                if pin.links.is_empty() {
                    ui.label(tr("No linked items."));
                }
                for (index, link) in pin.links.iter().enumerate() {
                    ui.push_id(link.id, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let title = target_title(project, link.target);
                            let document = match link.target {
                                MapTarget::Document(id) if title.is_some() => Some(id),
                                _ => None,
                            };
                            let label = format!(
                                "{} · {}",
                                tr(target_type(link.target)),
                                title.unwrap_or(tr("Unavailable target"))
                            );
                            let focus_id = link_focus(map.id, pin.id, link.id);
                            let response = ui
                                .scope_builder(egui::UiBuilder::new().id(focus_id), |ui| {
                                    if self.editing || document.is_some() {
                                        // Reserve the menu button and its gap beside long link names.
                                        let menu_space = 26.0 + ui.spacing().item_spacing.x;
                                        ui.set_max_width(
                                            (ui.available_width() - menu_space).max(0.0),
                                        );
                                    }
                                    match (link.target, title) {
                                        (MapTarget::Image(id), Some(title)) => {
                                            if let Some(texture) =
                                                self.texture(ui.ctx(), project, id, true)
                                            {
                                                let size = texture.size_vec2();
                                                let size =
                                                    size * (72.0 / size.x.max(size.y)).min(1.0);
                                                let thumbnail =
                                                    egui::Image::new((texture.id(), size))
                                                        .alt_text(title);
                                                ui.add(
                                                    egui::Button::new((thumbnail, label.as_str()))
                                                        .image_tint_follows_text_color(false),
                                                )
                                            } else {
                                                unavailable_row(ui, &label)
                                            }
                                        }
                                        (_, Some(_)) => ui.button(&label),
                                        (_, None) => unavailable_row(ui, &label),
                                    }
                                })
                                .inner;
                            self.focus_row(focus_id, &response);
                            let keyboard_open = title.is_some()
                                && response.has_focus()
                                && ui.input_mut(|input| {
                                    input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                });
                            if response.clicked() || keyboard_open {
                                *command = Some(self.open_link(
                                    project,
                                    map.id,
                                    pin.id,
                                    link.id,
                                    Some(response.id),
                                ));
                            }
                            if self.editing || document.is_some() {
                                let actions = format!("{} — {label}", tr("Linked Item Actions"));
                                editor_icon_menu(ui, ToolbarIcon::Menu, &actions, |ui| {
                                    if let Some(id) = document {
                                        if ui.button(tr("Edit Beside Map")).clicked() {
                                            *command = Some(MapCommand::EditBesideMap(id));
                                            ui.close();
                                        }
                                        if ui.button(tr("Reveal in Binder")).clicked() {
                                            *command = Some(MapCommand::RevealDocument(
                                                id,
                                                ui.ctx().clone(),
                                            ));
                                            ui.close();
                                        }
                                    }
                                    if !self.editing {
                                        return;
                                    }
                                    if ui
                                        .add_enabled(index > 0, egui::Button::new(tr("Move Up")))
                                        .clicked()
                                    {
                                        *command = Some(MapCommand::OrderLink(
                                            map.id, pin.id, link.id, -1,
                                        ));
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(
                                            index + 1 < pin.links.len(),
                                            egui::Button::new(tr("Move Down")),
                                        )
                                        .clicked()
                                    {
                                        *command =
                                            Some(MapCommand::OrderLink(map.id, pin.id, link.id, 1));
                                        ui.close();
                                    }
                                    if ui.button(tr("Relink")).clicked() {
                                        self.dialog = Some(Dialog::Link {
                                            map: map.id,
                                            pin: pin.id,
                                            link: Some(link.id),
                                            search: String::new(),
                                        });
                                        ui.close();
                                    }
                                    if ui.button(tr("Remove Link")).clicked() {
                                        *command =
                                            Some(MapCommand::RemoveLink(map.id, pin.id, link.id));
                                        ui.close();
                                    }
                                });
                            }
                        });
                    });
                }
            });
    }

    fn focus_row(&mut self, id: Id, response: &egui::Response) {
        if self.focus == Some(id) {
            response.request_focus();
            response.scroll_to_me(None);
            self.focus = None;
        }
    }

    fn pin_actions(&mut self, ui: &mut egui::Ui, project: &Project, map: &Map, pin: &MapPin) {
        editor_icon_menu(ui, ToolbarIcon::Gear, "Pin Actions", |ui| {
            if ui.button(tr("Rename Pin")).clicked() {
                self.begin_rename(
                    NameTarget::Pin(map.id, pin.id),
                    pin.display_label(&project.story_bible),
                );
                ui.close();
            }
            if ui.button(tr("Move Pin")).clicked() {
                self.placement = Some(Placement::Move(pin.id));
                ui.close();
            }
            if ui.button(tr("Delete Pin")).clicked() {
                self.dialog = Some(Dialog::Delete {
                    map: map.id,
                    pin: Some(pin.id),
                });
                ui.close();
            }
        });
    }

    fn pin_position(
        &mut self,
        ui: &mut egui::Ui,
        map: &Map,
        pin: &MapPin,
        command: &mut Option<MapCommand>,
    ) {
        let mut position = pin.position;
        position_fields(ui, &mut position);
        if position != pin.position {
            *command = Some(MapCommand::Place(map.id, Some(pin.id), position));
        }
    }

    fn show_image(&mut self, ui: &mut egui::Ui, project: &Project, id: Uuid) {
        let Some(title) = target_title(project, MapTarget::Image(id)) else {
            ui.label(tr("Unavailable target"));
            return;
        };
        ui.heading(title);
        if let Some(texture) = self.texture(ui.ctx(), project, id, false) {
            let natural = texture.size_vec2();
            let available = ui.available_size();
            let fit = (available.x / natural.x)
                .min(available.y / natural.y)
                .max(0.0);
            ui.add(egui::Image::new((texture.id(), natural * fit)).alt_text(title));
        } else {
            ui.label(tr("Image unavailable."));
        }
    }

    fn texture(
        &mut self,
        ctx: &egui::Context,
        project: &Project,
        id: Uuid,
        thumbnail: bool,
    ) -> Option<egui::TextureHandle> {
        active_item(project, id)?;
        let key = (id, thumbnail);
        if let Some(index) = self
            .textures
            .iter()
            .position(|(existing, _)| *existing == key)
        {
            let entry = self
                .textures
                .remove(index)
                .expect("checked texture position");
            let texture = entry.1.clone();
            self.textures.push_front(entry);
            return texture;
        }
        let texture = project
            .binder_image_bytes(id)
            .ok()
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
            .map(|image| {
                let limit = if thumbnail { 96 } else { 4096 };
                let image = if image.width().max(image.height()) > limit {
                    image.thumbnail(limit, limit)
                } else {
                    image
                };
                let size = [image.width() as usize, image.height() as usize];
                ctx.load_texture(
                    format!("map image {id}"),
                    egui::ColorImage::from_rgba_unmultiplied(size, image.to_rgba8().as_raw()),
                    egui::TextureOptions::LINEAR,
                )
            });
        self.textures.push_front((key, texture.clone()));
        while self
            .textures
            .iter()
            .filter(|((_, thumbnail), _)| !thumbnail)
            .count()
            > 3
            || self.textures.len() > 48
        {
            self.textures.pop_back();
        }
        texture
    }

    fn show_dialog(&mut self, ctx: &egui::Context, project: &Project) -> Option<MapCommand> {
        let dialog = self.dialog.as_mut()?;
        enum Result {
            Close,
            Save,
            Replace(Dialog),
            Command(MapCommand),
            None,
        }
        let response = planning_modal(ctx, Id::new("Maps edit dialog"), |ui| match dialog {
            Dialog::Delete { map, pin } => {
                ui.heading(tr(if pin.is_some() {
                    "Delete Pin"
                } else {
                    "Delete Map"
                }));
                ui.label(tr("Linked items and Places will be kept."));
                let (cancel, save) = modal_buttons(ui, true, "Delete");
                if save {
                    Result::Command(MapCommand::Delete(*map, *pin))
                } else if cancel {
                    Result::Close
                } else {
                    Result::None
                }
            }
            Dialog::Name {
                label,
                target,
                focus_name,
            } => {
                ui.heading(tr(match target {
                    NameTarget::Map(_) => "Rename Map",
                    NameTarget::Pin(..) => "Rename Pin",
                    NameTarget::Document(_, _, _, Some(StoryType::Place)) => "New Place Document…",
                    NameTarget::Document(..) => "New Document",
                }));
                if let NameTarget::Pin(map, pin) = target
                    && project
                        .map(*map)
                        .and_then(|map| map.pin(*pin))
                        .is_some_and(|pin| pin.place.is_some())
                {
                    ui.label(tr("Renaming this pin also renames its Place and every pin linked to that Place."));
                }
                let name = ui.add(egui::TextEdit::singleline(label).hint_text(tr("Name")));
                if std::mem::take(focus_name) {
                    crate::find_view::select_editor(ui.ctx(), name.id, label, 0..label.len());
                }
                let valid = !label.trim().is_empty();
                let (cancel, save) = modal_buttons(ui, valid, "Save");
                let confirm = valid
                    && name.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if save || confirm {
                    Result::Command(MapCommand::Name(*target, label.trim().to_owned()))
                } else if cancel {
                    Result::Close
                } else {
                    Result::None
                }
            }
            Dialog::Image(draft) => {
                if matches!(draft.use_for, ImageUse::Background(Some(_))) {
                    ui.heading(tr("Replace Map Image"));
                    ui.label(tr("Existing pins may no longer line up. Their positions and links will be kept for review."));
                } else if matches!(draft.use_for, ImageUse::LinkedImage(..)) {
                    ui.heading(tr("Import Image"));
                } else {
                    ui.heading(tr("New Map"));
                    ui.add(egui::TextEdit::singleline(&mut draft.title).hint_text(tr("Map Name")));
                }
                if ui.button(tr("Choose PNG or JPEG")).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter(tr("PNG or JPEG"), &["png", "jpg", "jpeg"])
                        .pick_file()
                {
                    match Map::import_image(&path) {
                        Ok(item) => {
                            if draft.title.trim().is_empty() {
                                draft.title.clone_from(&item.title);
                            }
                            draft.imported = Some(item);
                            draft.background = None;
                            draft.problem = None;
                        }
                        Err(error) => draft.problem = Some(error.to_string()),
                    }
                }
                if let Some(item) = &draft.imported {
                    ui.label(&item.title);
                }
                if let Some(error) = &draft.problem {
                    ui.label(error);
                }
                if !matches!(draft.use_for, ImageUse::LinkedImage(..)) {
                    let backgrounds = project.map_background_documents();
                    egui::ComboBox::from_id_salt("map image source")
                        .selected_text(
                            draft
                                .background
                                .and_then(|id| backgrounds.iter().find(|item| item.item_id == id))
                                .map_or(tr("Choose a Research Image"), |image| {
                                    image.title.as_str()
                                }),
                        )
                        .show_ui(ui, |ui| {
                            for image in backgrounds {
                                if ui
                                    .selectable_value(
                                        &mut draft.background,
                                        Some(image.item_id),
                                        &image.title,
                                    )
                                    .clicked()
                                {
                                    draft.imported = None;
                                    draft.problem = None;
                                    if draft.title.trim().is_empty() {
                                        draft.title.clone_from(&image.title);
                                    }
                                }
                            }
                        });
                }
                let valid = (draft.background.is_some() || draft.imported.is_some())
                    && (!matches!(
                        draft.use_for,
                        ImageUse::Background(None) | ImageUse::Submap(..)
                    ) || !draft.title.trim().is_empty());
                let (cancel, save) = modal_buttons(ui, valid, "Save");
                if save {
                    Result::Save
                } else if cancel {
                    Result::Close
                } else {
                    Result::None
                }
            }
            Dialog::Link {
                map,
                pin,
                link,
                search,
            } => {
                let Some(current) = project.map(*map).and_then(|map| map.pin(*pin)) else {
                    return Result::Close;
                };
                ui.heading(tr(if link.is_some() { "Relink" } else { "Add Link" }));
                let mut result = Result::None;
                ui.horizontal_wrapped(|ui| {
                    let query = ui.add(
                        egui::TextEdit::singleline(search)
                            .desired_width(180.0)
                            .hint_text(tr("Search")),
                    );
                    ui.ctx()
                        .accesskit_node_builder(query.id, |node| node.set_label(tr("Search")));
                    editor_icon_menu(ui, ToolbarIcon::Plus, "Create Linked Item", |ui| {
                        for (label, kind) in [
                            ("New Document", None),
                            ("New Place Document…", Some(StoryType::Place)),
                        ] {
                            if ui.button(tr(label)).clicked() {
                                result = Result::Replace(Dialog::Name {
                                    label: kind.map_or_else(String::new, |_| {
                                        current.display_label(&project.story_bible).to_owned()
                                    }),
                                    target: NameTarget::Document(*map, *pin, *link, kind),
                                    focus_name: false,
                                });
                                ui.close();
                            }
                        }
                        if ui.button(tr("Import Image")).clicked() {
                            result = Result::Replace(Dialog::Image(ImageDraft {
                                use_for: ImageUse::LinkedImage(*map, *pin, *link),
                                title: String::new(),
                                background: None,
                                imported: None,
                                problem: None,
                            }));
                            ui.close();
                        }
                        if ui.button(tr("New Submap")).clicked() {
                            result = Result::Replace(Dialog::Image(ImageDraft {
                                use_for: ImageUse::Submap(*map, *pin, *link),
                                title: String::new(),
                                background: None,
                                imported: None,
                                problem: None,
                            }));
                            ui.close();
                        }
                    });
                });
                let search = search.to_lowercase();
                let image_ids: std::collections::HashSet<_> = project
                    .binder_image_documents()
                    .into_iter()
                    .map(|image| image.item_id)
                    .collect();
                let targets = walk(&project.items)
                    .into_iter()
                    .filter(|item| item.kind == Kind::Text && !project.item_is_trashed(item.id))
                    .filter_map(|item| {
                        if image_ids.contains(&item.id) {
                            Some((MapTarget::Image(item.id), item.title.as_str()))
                        } else if document_link_target(item) {
                            Some((MapTarget::Document(item.id), item.title.as_str()))
                        } else {
                            None
                        }
                    })
                    .chain(
                        project
                            .maps
                            .iter()
                            .map(|map| (MapTarget::Map(map.id), map.title.as_str())),
                    );
                egui::ScrollArea::vertical()
                    .id_salt("map link targets")
                    .max_height(250.0)
                    .show(ui, |ui| {
                        for (target, name) in
                            targets.filter(|(_, name)| name.to_lowercase().contains(&search))
                        {
                            let label = format!("{} · {name}", tr(target_type(target)));
                            let used = current.links.iter().any(|link| link.target == target);
                            let button = if used {
                                let check = ToolbarIcon::Check.image(ui, ui.visuals().text_color());
                                egui::Button::new((check, label))
                            } else {
                                egui::Button::new(label)
                            };
                            if ui
                                .add_enabled(!used, button)
                                .on_disabled_hover_text(tr("Already linked to this pin."))
                                .clicked()
                            {
                                result =
                                    Result::Command(MapCommand::Link(*map, *pin, *link, target));
                            }
                        }
                    });
                if ui.button(tr("Cancel")).clicked() {
                    Result::Close
                } else {
                    result
                }
            }
        });
        match response.inner {
            Result::Close => {
                self.dialog = None;
                None
            }
            Result::Save => {
                if let Some(Dialog::Image(draft)) = self.dialog.take() {
                    Some(MapCommand::Image(draft))
                } else {
                    None
                }
            }
            Result::Replace(dialog) => {
                self.dialog = Some(dialog);
                None
            }
            Result::Command(command) => {
                self.dialog = None;
                Some(command)
            }
            Result::None => {
                if response.should_close() {
                    self.dialog = None;
                }
                None
            }
        }
    }
}

fn position_fields(ui: &mut egui::Ui, position: &mut MapPosition) {
    for (label, axis) in [
        ("Horizontal Position", &mut position.x),
        ("Vertical Position", &mut position.y),
    ] {
        let label = tr(label);
        let response = ui.add(
            egui::DragValue::new(axis)
                .range(0..=MapPosition::SCALE)
                .prefix(format!("{label} ")),
        );
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_label(label));
    }
}

fn unavailable_row(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add_enabled(
        false,
        egui::Button::new(format!("{label} · {}", tr("Unavailable"))),
    )
}

fn modal_buttons(ui: &mut egui::Ui, enabled: bool, action: &str) -> (bool, bool) {
    ui.horizontal(|ui| {
        (
            ui.button(tr("Cancel")).clicked(),
            ui.add_enabled(enabled, egui::Button::new(tr(action)))
                .clicked(),
        )
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use image::ImageEncoder as _;
    use scribbler::planning::{BibleRecord, RecordKind};
    use scribbler::project::Attachment;

    fn fixture() -> (Workspace, Uuid, Uuid) {
        let mut workspace = Workspace::blank();
        let root = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[10, 31, 120, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let mut image = Item::new("Atlas", Kind::Text);
        image.attachments.push(Attachment {
            name: "Atlas.png".into(),
            data_base64: STANDARD.encode(png),
        });
        let mut document = Item::new("Notes", Kind::Text);
        document.text = "Weathered stone".into();
        let ids = (image.id, document.id);
        assert!(workspace.project.insert(image, root, None));
        assert!(workspace.project.insert(document, root, None));
        (workspace, ids.0, ids.1)
    }

    #[test]
    fn place_inspector_associates_a_pin_and_reveals_it_on_the_map() {
        use egui::accesskit::{Action, ActionRequest, TreeId, TreeUpdate};

        let (mut workspace, image, document) = fixture();
        let mut map = Map::new("Coast", image);
        let pin = MapPin::new("Harbor", MapPosition { x: 0, y: 0 });
        let (map_id, pin_id) = (map.id, pin.id);
        map.pins.push(pin);
        workspace.project.maps.push(map);

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.inspector_document_map_pins(ui, document);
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

        assert!(node(&frame(&mut workspace, vec![]), "Associate Map Pin").is_none());
        workspace
            .project
            .get_mut(document)
            .unwrap()
            .metadata
            .story_type = Some(StoryType::Place);
        let inspector = frame(&mut workspace, vec![]);
        let picker = click(&mut workspace, &inspector, "Associate Map Pin");
        click(&mut workspace, &picker, "Coast · Harbor");
        let pin = workspace.project.map(map_id).unwrap().pin(pin_id).unwrap();
        assert_eq!(pin.links.len(), 1);
        assert_eq!(pin.links[0].target, MapTarget::Document(document));

        let inspector = frame(&mut workspace, vec![]);
        click(&mut workspace, &inspector, "Show on Map");
        assert_eq!(workspace.planning_view.maps.active, Some(map_id));
        assert_eq!(workspace.planning_view.maps.selected, Some(pin_id));
    }

    #[test]
    fn editing_a_map_document_beside_the_map_keeps_its_pin_and_binder_identity() {
        let (mut workspace, image, document) = fixture();
        let mut map = Map::new("Coast", image);
        let mut pin = MapPin::new("Harbor", MapPosition { x: 2500, y: 3000 });
        let link = pin.add_link(MapTarget::Document(document)).unwrap();
        let pin_id = pin.id;
        let map_id = map.id;
        map.pins.push(pin);
        workspace.project.maps.push(map);
        workspace.maps_open(map_id);
        workspace.maps_show_pin(map_id, pin_id);

        workspace.run_map_command(MapCommand::EditBesideMap(document));
        assert!(workspace.planning_view.open);
        assert_eq!(workspace.planning_view.maps.selected, Some(pin_id));
        assert_eq!(workspace.copyholders.navigation_item(false), Some(document));
        workspace.project.get_mut(document).unwrap().text = "New harbor notes".into();
        workspace.maps_open_link(map_id, pin_id, link, None);
        assert_eq!(workspace.selected, Some(document));
        assert_eq!(
            workspace.project.get(document).unwrap().text,
            "New harbor notes"
        );
    }

    #[test]
    fn image_positions_round_trip_through_fit_zoom_and_pan() {
        let location = MapPosition { x: 3700, y: 8400 };
        let size = vec2(800.0, 400.0);
        let wide = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0));
        let narrow = Rect::from_min_size(Pos2::new(25.0, 9.0), vec2(315.0, 420.0));
        let fit = Viewport::default().image_rect(wide, size);
        assert_eq!(position(fit, wide.min), None);
        assert_eq!(position(fit, point(fit, location)), Some(location));
        let transformed = Viewport {
            zoom: 2.4,
            pan: vec2(-70.0, 28.0),
        }
        .image_rect(narrow, size);
        assert_eq!(
            position(transformed, point(transformed, location)),
            Some(location)
        );
    }

    #[test]
    fn pin_selection_stays_on_map_and_explicit_links_open_each_target_type() {
        let (mut workspace, image, document) = fixture();
        let root = Map::new("World", image);
        let sub = Map::new("Town", image);
        let map_id = root.id;
        let place = BibleRecord::new(RecordKind::Place);
        let place_id = place.id;
        workspace.project.story_bible.records.push(place);
        workspace.project.maps.extend([root, sub.clone()]);
        let targets = [
            MapTarget::Document(document),
            MapTarget::Image(image),
            MapTarget::Map(sub.id),
        ];
        let map = workspace.project.map_mut(map_id).unwrap();
        let mut place_only = MapPin::new("Landmark", MapPosition { x: 0, y: 0 });
        place_only.place = Some(place_id);
        let place_pin = place_only.id;
        map.pins.push(place_only);
        let pins: Vec<_> = targets
            .into_iter()
            .map(|target| {
                let mut pin = MapPin::new("Landmark", MapPosition { x: 0, y: 0 });
                pin.place = Some(place_id);
                let link = pin.add_link(target).unwrap();
                let id = pin.id;
                map.pins.push(pin);
                (id, link)
            })
            .collect();
        let mut multi = MapPin::new("Crossroads", MapPosition { x: 5000, y: 5000 });
        let links: Vec<_> = targets
            .into_iter()
            .map(|target| multi.add_link(target).unwrap())
            .collect();
        let multi_id = multi.id;
        map.pins.push(multi);

        workspace.maps_show_pin(map_id, place_pin);
        assert!(workspace.planning_view.maps.viewer.is_none());
        assert!(workspace.planning_view.maps.trail.is_empty());
        for ((pin, link), target) in pins.into_iter().zip(targets) {
            workspace.maps_show_pin(map_id, pin);
            assert_eq!(workspace.planning_view.maps.active, Some(map_id));
            assert_eq!(workspace.planning_view.maps.selected, Some(pin));
            assert!(workspace.planning_view.maps.viewer.is_none());
            assert!(workspace.planning_view.maps.trail.is_empty());
            workspace.maps_open_link(map_id, pin, link, None);
            match target {
                MapTarget::Map(id) => assert_eq!(workspace.planning_view.maps.active, Some(id)),
                MapTarget::Image(id) => assert_eq!(workspace.planning_view.maps.viewer, Some(id)),
                MapTarget::Document(id) => {
                    assert!(!workspace.planning_view.open);
                    assert_eq!(workspace.pane_location(false).unwrap().primary, id);
                    assert!(workspace.planning_view.maps.viewer.is_none());
                    assert!(workspace.planning_view.maps.trail.is_empty());
                    continue;
                }
            }
            assert_eq!(workspace.planning_view.maps.trail.last().unwrap().pin, pin);
            workspace
                .planning_view
                .maps
                .back(&workspace.project, &egui::Context::default());
        }
        workspace.maps_show_pin(map_id, multi_id);
        assert_eq!(workspace.planning_view.maps.selected, Some(multi_id));
        assert!(workspace.planning_view.maps.show_items);
        assert!(workspace.planning_view.maps.viewer.is_none());
        workspace.maps_open_link(map_id, multi_id, links[1], None);
        assert_eq!(workspace.planning_view.maps.viewer, Some(image));
    }

    #[test]
    fn nested_and_cyclic_back_restores_viewport_and_falls_back_for_deleted_source() {
        let (mut workspace, image, _) = fixture();
        let mut outer = Map::new("World", image);
        let mut inner = Map::new("Town", image);
        let mut outer_pin = MapPin::new("Town gate", MapPosition { x: 3000, y: 4000 });
        let mut inner_pin = MapPin::new("World view", MapPosition { x: 4500, y: 7000 });
        outer_pin.add_link(MapTarget::Map(inner.id));
        inner_pin.add_link(MapTarget::Map(outer.id));
        let first_link = outer_pin.links[0].id;
        let second_link = inner_pin.links[0].id;
        let (outer_id, first, inner_id, second) = (outer.id, outer_pin.id, inner.id, inner_pin.id);
        outer.pins.push(outer_pin);
        inner.pins.push(inner_pin);
        workspace
            .project
            .maps
            .extend([outer.clone(), inner.clone()]);
        let ctx = egui::Context::default();
        for delete_map in [false, true] {
            let view = &mut workspace.planning_view.maps;
            view.open_direct(outer_id);
            view.viewport = Viewport {
                zoom: 2.0,
                pan: vec2(25.0, 16.0),
            };
            view.open_link(&workspace.project, outer_id, first, first_link, None);
            view.viewport = Viewport {
                zoom: 3.0,
                pan: vec2(-40.0, 12.0),
            };
            view.open_link(&workspace.project, inner_id, second, second_link, None);
            assert_eq!(view.trail.len(), 2);
            view.back(&workspace.project, &ctx);
            assert_eq!(view.active, Some(inner_id));
            assert_eq!(view.viewport.zoom, 3.0);
            assert_eq!(view.viewport.pan, vec2(-40.0, 12.0));
            assert_eq!(view.focus, Some(pin_focus(inner_id, second)));
            view.back(&workspace.project, &ctx);
            assert_eq!(view.active, Some(outer_id));
            assert_eq!(view.viewport.zoom, 2.0);
            assert_eq!(view.viewport.pan, vec2(25.0, 16.0));
            assert_eq!(view.selected, Some(first));

            view.open_link(&workspace.project, outer_id, first, first_link, None);
            view.open_link(&workspace.project, inner_id, second, second_link, None);
            if delete_map {
                workspace.project.maps.retain(|map| map.id != inner_id);
            } else {
                workspace.project.map_mut(inner_id).unwrap().pins.clear();
            }
            view.back(&workspace.project, &ctx);
            assert!(view.active.is_none());
            assert!(view.explanation);
            assert!(view.trail.is_empty());
            workspace.project.maps = vec![outer.clone(), inner.clone()];
        }
    }

    #[test]
    fn reopening_restores_last_map_without_navigation_history() {
        let (mut workspace, image, _) = fixture();
        let map = Map::new("World", image);
        let map_id = map.id;
        workspace.project.maps.push(map);
        let path =
            std::env::temp_dir().join(format!("Maps session {}.scbr", Uuid::new_v4()));
        workspace.path = Some(path);
        workspace.maps_open(map_id);
        workspace.planning_view = Default::default();
        workspace.restore_map_session();
        assert_eq!(workspace.planning_view.maps.active, Some(map_id));
        assert!(workspace.planning_view.maps.trail.is_empty());
        workspace.project.maps.clear();
        workspace.planning_view = Default::default();
        workspace.restore_map_session();
        assert!(workspace.planning_view.page == Page::Maps);
        assert!(workspace.planning_view.maps.active.is_none());
    }

    #[test]
    fn maps_open_immediately_and_pin_selection_keeps_rename_and_explicit_navigation() {
        let (mut workspace, image, document) = fixture();
        let mut map = Map::new("Coast", image);
        let mut pin = MapPin::new("Harbor", MapPosition { x: 5000, y: 5000 });
        pin.add_link(MapTarget::Document(document));
        let (map_id, pin_id) = (map.id, pin.id);
        map.pins.push(pin);
        workspace.project.maps.push(map);
        workspace.planning_view.show_planning_page(Page::Maps);

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let time = std::cell::Cell::new(0.0);
        let frame = |workspace: &mut Workspace, events| {
            time.set(time.get() + 0.02);
            ctx.run_ui(
                egui::RawInput {
                    events,
                    time: Some(time.get()),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 800.0))),
                    ..Default::default()
                },
                |ui| workspace.draw_story_plan(ui),
            )
        };
        let click = |workspace: &mut Workspace, pos| {
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(
                workspace,
                vec![egui::Event::PointerMoved(pos), pointer(true)],
            );
            frame(workspace, vec![pointer(false)]);
        };
        let name_position = |workspace: &mut Workspace, name| {
            let output = frame(workspace, vec![]);
            crate::toolbar_icons::control_position(&output, name)
                .or_else(|| {
                    output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == name => {
                            Some(text.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                })
                .unwrap_or_else(|| panic!("Missing {name}"))
        };
        let save = |workspace: &mut Workspace, name: &str| {
            assert!(workspace.planning_view.maps.dialog_open());
            frame(workspace, vec![]);
            frame(workspace, vec![egui::Event::Text(name.into())]);
            frame(
                workspace,
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: Some(egui::Key::Enter),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(!workspace.planning_view.maps.dialog_open());
            time.set(time.get() + 1.0);
        };

        let picker_name = name_position(&mut workspace, "Coast");
        click(&mut workspace, picker_name);
        assert_eq!(workspace.planning_view.maps.active, Some(map_id));
        time.set(time.get() + 1.0);
        let map_title = name_position(&mut workspace, "Coast");
        click(&mut workspace, map_title);
        click(&mut workspace, map_title);
        save(&mut workspace, "Shore");
        assert_eq!(workspace.project.map(map_id).unwrap().title, "Shore");

        let output = frame(&mut workspace, vec![]);
        let canvas_label = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Harbor" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        click(&mut workspace, canvas_label);
        assert_eq!(workspace.planning_view.maps.selected, Some(pin_id));
        assert!(workspace.planning_view.open);
        click(&mut workspace, canvas_label);
        save(&mut workspace, "Port");
        assert_eq!(
            workspace
                .project
                .map(map_id)
                .unwrap()
                .pin(pin_id)
                .unwrap()
                .label,
            "Port"
        );

        let pin_name = name_position(&mut workspace, "Port");
        click(&mut workspace, pin_name);
        assert!(workspace.planning_view.open);
        let linked_document = name_position(&mut workspace, "Document · Notes");
        click(&mut workspace, linked_document);
        assert!(!workspace.planning_view.open);
        assert_eq!(workspace.selected, Some(document));
    }

    #[test]
    fn binder_pin_opens_link_controls_without_entering_map_edit_mode() {
        use egui::accesskit::{Action, ActionRequest, TreeId};

        let (mut workspace, image, document) = fixture();
        let mut map = Map::new("Coast", image);
        let pin = MapPin::new("Harbor", MapPosition { x: 5000, y: 5000 });
        let (map_id, pin_id) = (map.id, pin.id);
        map.pins.push(pin);
        workspace.project.maps.push(map);

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let frame = |workspace: &mut Workspace, binder, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 800.0))),
                    ..Default::default()
                },
                |ui| {
                    if binder {
                        workspace.navigator(ui);
                    } else {
                        workspace.draw_story_plan(ui);
                    }
                },
            )
            .platform_output
            .accesskit_update
            .unwrap()
        };
        let click = |tree: &egui::accesskit::TreeUpdate, label| {
            let (target_node, _) = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    (node.label() == Some(label) || node.value() == Some(label))
                        && node.supports_action(Action::Click)
                })
                .unwrap_or_else(|| panic!("Missing control {label}"));
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: *target_node,
                data: None,
            })]
        };
        frame(&mut workspace, true, vec![]);
        let binder = frame(&mut workspace, true, vec![]);
        frame(&mut workspace, true, click(&binder, "Maps"));
        let binder = frame(&mut workspace, true, vec![]);
        frame(&mut workspace, true, click(&binder, "Harbor"));
        assert_eq!(workspace.planning_view.maps.selected, Some(pin_id));
        assert!(!workspace.planning_view.maps.editing);

        let map = frame(&mut workspace, false, vec![]);
        assert!(
            !map.nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Link Binder Document"))
        );
        let dialog = frame(&mut workspace, false, click(&map, "Add Link"));
        frame(&mut workspace, false, click(&dialog, "Document · Notes"));
        assert!(
            workspace
                .project
                .map(map_id)
                .unwrap()
                .pin(pin_id)
                .unwrap()
                .links
                .iter()
                .any(|link| link.target == MapTarget::Document(document))
        );
    }

    #[test]
    fn wide_and_narrow_map_panels_support_accessible_activation_menus_and_keyboard_back() {
        use egui::accesskit::{Action, ActionRequest, NodeId, Role, TreeId, TreeUpdate};

        fn node(tree: &TreeUpdate, label: &str) -> NodeId {
            tree.nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .or_else(|| {
                    tree.nodes
                        .iter()
                        .find(|(_, node)| node.label().is_some_and(|name| name.contains(label)))
                })
                .unwrap_or_else(|| panic!("Missing accessible control {label}: {:?}", tree.nodes))
                .0
        }

        fn action(action: Action, target_node: NodeId) -> egui::Event {
            egui::Event::AccessKitActionRequest(ActionRequest {
                action,
                target_tree: TreeId::ROOT,
                target_node,
                data: None,
            })
        }

        fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
            egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }
        }

        for width in [1024.0, 550.0] {
            let (mut workspace, image, document) = fixture();
            let mut map = Map::new("Coast", image);
            let mut pin = MapPin::new("Harbor", MapPosition { x: 5000, y: 5000 });
            assert!(pin.add_link(MapTarget::Document(document)).is_some());
            assert!(pin.add_link(MapTarget::Image(image)).is_some());
            map.pins.push(pin);
            for name in ["Beacon", "Jetty", "Pier", "Dunes", "Bluff", "Marsh"] {
                map.pins.push(MapPin::new(name, MapPosition { x: 0, y: 0 }));
            }

            let map_id = map.id;
            workspace.project.maps.push(map);
            workspace.maps_open(map_id);

            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let frame = |workspace: &mut Workspace, events, modifiers| {
                ctx.run_ui(
                    egui::RawInput {
                        events,
                        modifiers,
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 820.0))),
                        ..Default::default()
                    },
                    |ui| workspace.draw_story_plan(ui),
                )
                .platform_output
                .accesskit_update
                .unwrap()
            };
            let map_tree = frame(&mut workspace, vec![], egui::Modifiers::NONE);
            let pin_row = node(&map_tree, "Harbor");
            let pin_bounds = |label| {
                let id = node(&map_tree, label);
                map_tree
                    .nodes
                    .iter()
                    .find(|(node, _)| *node == id)
                    .unwrap()
                    .1
                    .bounds()
                    .unwrap()
            };
            let first = pin_bounds("Harbor");
            let second = pin_bounds("Beacon");
            let last = pin_bounds("Marsh");
            assert!(second.x0 > first.x0 && second.y0 == first.y0);
            assert!(last.y0 > first.y0);

            let panel = frame(
                &mut workspace,
                vec![action(Action::Click, pin_row)],
                egui::Modifiers::NONE,
            );
            let document_row = node(&panel, "Document · Notes");
            let image_row = node(&panel, "Image · Atlas");
            let link_node = |id| {
                panel
                    .nodes
                    .iter()
                    .find(|(node, _)| *node == id)
                    .unwrap()
                    .1
                    .clone()
            };
            assert_eq!(link_node(document_row).role(), Role::Button);
            assert_eq!(link_node(image_row).role(), Role::Button);
            let document_bounds = link_node(document_row).bounds().unwrap();
            let image_bounds = link_node(image_row).bounds().unwrap();
            assert!(document_bounds.y0 < image_bounds.y0);
            if width > 720.0 {
                assert!(document_bounds.x0 > width as f64 / 2.0);
            } else {
                assert!(document_bounds.x0 < width as f64 / 2.0);
                assert!(document_bounds.y0 > 350.0);
            }
            let focused = frame(
                &mut workspace,
                vec![action(Action::Focus, document_row)],
                egui::Modifiers::NONE,
            );
            assert_eq!(focused.focus, document_row);
            frame(
                &mut workspace,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            assert!(
                !workspace.planning_view.open,
                "width={width} focus={:?} document_row={document_row:?} map={:?} pin={:?}",
                ctx.memory(|m| m.focused()),
                workspace.planning_view.maps.active,
                workspace.planning_view.maps.selected
            );
            assert_eq!(workspace.pane_location(false).unwrap().primary, document);
            assert!(workspace.planning_view.maps.viewer.is_none());
            assert!(workspace.planning_view.maps.trail.is_empty());

            workspace.planning_view.show_planning_page(Page::Maps);
            frame(
                &mut workspace,
                vec![action(Action::Click, image_row)],
                egui::Modifiers::NONE,
            );
            assert_eq!(workspace.planning_view.maps.viewer, Some(image));
            let viewer = frame(&mut workspace, vec![], egui::Modifiers::NONE);
            assert_ne!(node(&viewer, "Back"), document_row);
            let returned = frame(
                &mut workspace,
                vec![key(egui::Key::ArrowLeft, egui::Modifiers::ALT)],
                egui::Modifiers::ALT,
            );
            assert!(workspace.planning_view.maps.viewer.is_none());
            assert_eq!(returned.focus, node(&returned, "Image · Atlas"));

            let click = |workspace: &mut Workspace, tree: &TreeUpdate, label: &str| {
                frame(
                    workspace,
                    vec![action(Action::Click, node(tree, label))],
                    egui::Modifiers::NONE,
                )
            };
            let zoom = click(&mut workspace, &returned, "Zoom");
            let zoomed = click(&mut workspace, &zoom, "Zoom In");
            assert_eq!(workspace.planning_view.maps.viewport.zoom, 1.25);

            let editing = click(&mut workspace, &zoomed, "Edit Map");
            let bounds = |label| {
                editing
                    .nodes
                    .iter()
                    .find(|(_, node)| node.label() == Some(label))
                    .unwrap_or_else(|| panic!("Missing control {label}"))
                    .1
                    .bounds()
                    .unwrap()
            };
            let position = bounds("Pin Position");
            let settings = bounds("Pin Actions");
            assert!(position.y0 < settings.y1 && settings.y0 < position.y1);
            let document = bounds("Document · Notes");
            let actions = bounds("Linked Item Actions — Document · Notes");
            assert!(actions.x0 >= document.x1);
            assert!(actions.y0 < document.y1 && document.y0 < actions.y1);

            let map_actions = node(&editing, "Map Actions");
            let focused = frame(
                &mut workspace,
                vec![action(Action::Focus, map_actions)],
                egui::Modifiers::NONE,
            );
            assert_eq!(focused.focus, map_actions);
            let menu = frame(
                &mut workspace,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            for label in ["Rename Map", "Replace Map Image", "Delete Map"] {
                node(&menu, label);
            }
            assert!(!menu.nodes.iter().any(|(_, node)| matches!(
                node.label(),
                Some("Undo Plan Edit" | "Redo Plan Edit")
            )));
            let closed = frame(
                &mut workspace,
                vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );

            let position_menu = click(&mut workspace, &closed, "Pin Position");
            node(&position_menu, "Horizontal Position");
            node(&position_menu, "Vertical Position");
            let closed = frame(
                &mut workspace,
                vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            let pin_menu = click(&mut workspace, &closed, "Pin Actions");
            node(&pin_menu, "Rename Pin");
            node(&pin_menu, "Delete Pin");
            click(&mut workspace, &pin_menu, "Move Pin");
            assert!(matches!(
                workspace.planning_view.maps.placement,
                Some(Placement::Move(_))
            ));
            let placing = frame(&mut workspace, vec![], egui::Modifiers::NONE);
            click(&mut workspace, &placing, "Cancel Placement");
            assert!(workspace.planning_view.maps.placement.is_none());

            let edit_panel = frame(&mut workspace, vec![], egui::Modifiers::NONE);
            let link_menu = click(
                &mut workspace,
                &edit_panel,
                "Linked Item Actions — Document · Notes",
            );
            node(&link_menu, "Relink");
            node(&link_menu, "Remove Link");
            click(&mut workspace, &link_menu, "Move Down");
            assert_eq!(
                workspace.project.map(map_id).unwrap().pins[0].links[0].target,
                MapTarget::Image(image)
            );

            let edit_panel = frame(&mut workspace, vec![], egui::Modifiers::NONE);
            let link_dialog = click(&mut workspace, &edit_panel, "Add Link");
            let create = node(&link_dialog, "Create Linked Item");
            let focused = frame(
                &mut workspace,
                vec![action(Action::Focus, create)],
                egui::Modifiers::NONE,
            );
            assert_eq!(focused.focus, create);
            let create_menu = frame(
                &mut workspace,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            for label in ["New Document", "Import Image", "New Submap"] {
                node(&create_menu, label);
            }
            let link_dialog = frame(
                &mut workspace,
                vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            click(&mut workspace, &link_dialog, "Cancel");
            let edit_panel = frame(&mut workspace, vec![], egui::Modifiers::NONE);
            click(&mut workspace, &edit_panel, "Add Pin");
            assert!(matches!(
                workspace.planning_view.maps.placement,
                Some(Placement::Add(_))
            ));
            assert_eq!(workspace.project.map(map_id).unwrap().pins.len(), 7);
            let placing = frame(&mut workspace, vec![], egui::Modifiers::NONE);
            let coordinate_menu = click(&mut workspace, &placing, "Enter Pin Coordinates");
            node(&coordinate_menu, "Horizontal Position");
            node(&coordinate_menu, "Vertical Position");
            click(&mut workspace, &coordinate_menu, "Place Pin");
            assert!(workspace.planning_view.maps.placement.is_none());
            assert_eq!(workspace.project.map(map_id).unwrap().pins.len(), 8);
            assert!(
                matches!(&workspace.planning_view.maps.dialog, Some(Dialog::Name { label, .. }) if label.is_empty())
            );
            frame(&mut workspace, vec![], egui::Modifiers::NONE);
            frame(
                &mut workspace,
                vec![egui::Event::Text("Lookout".into())],
                egui::Modifiers::NONE,
            );
            assert!(
                matches!(&workspace.planning_view.maps.dialog, Some(Dialog::Name { label, .. }) if label == "Lookout")
            );
        }
    }

    #[test]
    fn staged_map_import_and_research_asset_share_undo() {
        let (mut workspace, image, _) = fixture();
        let item = workspace.project.get(image).unwrap().clone();
        let mut new_image = item;
        new_image.id = Uuid::new_v4();
        let image_id = new_image.id;
        workspace.run_map_command(MapCommand::Image(ImageDraft {
            use_for: ImageUse::Background(None),
            title: "Atlas".into(),
            background: None,
            imported: Some(new_image),
            problem: None,
        }));
        assert_eq!(workspace.project.maps[0].background, image_id);
        assert!(!workspace.project.item_is_trashed(image_id));
        workspace.replay_timeline(false);
        assert!(workspace.project.maps.is_empty());
        assert!(workspace.project.item_is_trashed(image_id));
        workspace.replay_timeline(true);
        assert_eq!(workspace.project.maps[0].background, image_id);
        assert!(!workspace.project.item_is_trashed(image_id));
    }
}
