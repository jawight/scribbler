use eframe::egui::{self, Id};
use scribbler::{
    maps::{MapPin, MapTarget},
    project::{Kind, Project},
};
use uuid::Uuid;

use crate::{toolbar_icons::ToolbarIcon, ui_language::tr, walk};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    Open(Uuid),
    ShowPin(Uuid, Uuid),
    Activate {
        map: Uuid,
        pin: Uuid,
        link: Uuid,
        origin: Id,
    },
}

pub(super) struct Projection {
    project: Uuid,
    maps: Vec<MapRow>,
    pub(super) action: Option<Action>,
}

struct MapRow {
    id: Uuid,
    title: String,
    pins: Vec<PinRow>,
}

struct PinRow {
    id: Uuid,
    label: String,
    links: Vec<LinkRow>,
}

struct LinkRow {
    id: Uuid,
    title: String,
    target: MapTarget,
    unavailable: bool,
}

impl Projection {
    pub(super) fn capture(project: &Project) -> Option<Self> {
        if project.maps.is_empty() {
            return None;
        }
        let trashed = project
            .items
            .iter()
            .find(|item| item.kind == Kind::Trash)
            .map(|trash| {
                walk(&trash.children)
                    .into_iter()
                    .map(|item| item.id)
                    .collect()
            })
            .unwrap_or_default();
        let maps = project
            .maps
            .iter()
            .map(|map| MapRow {
                id: map.id,
                title: map.title.clone(),
                pins: map
                    .pins
                    .iter()
                    .map(|pin| PinRow::capture(project, &trashed, pin))
                    .collect(),
            })
            .collect();
        Some(Self {
            project: project.id,
            maps,
            action: None,
        })
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui) {
        ToolbarIcon::MapPlus.collapsible_header(
            ui,
            ui.make_persistent_id(Id::new(("maps binder", self.project))),
            tr("Maps"),
            false,
            false,
            |ui| {
                for map in &self.maps {
                    let header = egui::collapsing_header::CollapsingState::load_with_default_open(
                        ui.ctx(),
                        ui.make_persistent_id(map.id),
                        true,
                    );
                    header
                        .show_header(ui, |ui| {
                            ui.add(ToolbarIcon::Map.image(ui, ui.visuals().text_color()));
                            if ui.button(&map.title).clicked() {
                                self.action = Some(Action::Open(map.id));
                            }
                        })
                        .body(|ui| {
                            for pin in &map.pins {
                                ui.push_id(pin.id, |ui| {
                                    let caption = |ui: &mut egui::Ui| {
                                        ui.add(ToolbarIcon::MapPin.image(ui, ui.visuals().text_color()));
                                        ui.button(&pin.label).clicked()
                                    };
                                    if pin.links.is_empty() {
                                        if ui.horizontal(caption).inner {
                                            self.action = Some(Action::ShowPin(map.id, pin.id));
                                        }
                                    } else {
                                        let id = ui.make_persistent_id(("map pin links", pin.id));
                                        let state = egui::collapsing_header::CollapsingState::load_with_default_open(
                                            ui.ctx(), id, false,
                                        );
                                        let mut clicked = false;
                                        let mut header = state.show_header(ui, |ui| {
                                            clicked = caption(ui);
                                        });
                                        if clicked {
                                            self.action = Some(Action::ShowPin(map.id, pin.id));
                                            header.set_open(true);
                                        }
                                        header.body(|ui| {
                                            for link in &pin.links {
                                                ui.push_id(link.id, |ui| {
                                                    let origin = item_button(ui, &link.title, link);
                                                    if origin.clicked() {
                                                        self.action = Some(activate(
                                                            map.id,
                                                            pin.id,
                                                            link.id,
                                                            origin.id,
                                                        ));
                                                    }
                                                });
                                            }
                                        });
                                    }
                                });
                            }
                        });
                }
            },
        );
    }
}

impl PinRow {
    fn capture(project: &Project, trashed: &std::collections::HashSet<Uuid>, pin: &MapPin) -> Self {
        Self {
            id: pin.id,
            label: pin.display_label(&project.story_bible).to_owned(),
            links: pin
                .links
                .iter()
                .map(|link| {
                    let (title, available) = match link.target {
                        MapTarget::Map(id) => {
                            let map = project.maps.iter().find(|map| map.id == id);
                            (map.map(|map| map.title.as_str()), map.is_some())
                        }
                        MapTarget::Document(id) | MapTarget::Image(id) => {
                            let item = project.get(id);
                            let image = matches!(link.target, MapTarget::Image(_));
                            let available = !trashed.contains(&id)
                                && item.is_some_and(|item| {
                                    if image {
                                        project.binder_image_document(id).is_some()
                                    } else {
                                        item.kind == Kind::Text
                                            && !item.has_linked_media()
                                            && item.replaceable_media_kind().is_none()
                                    }
                                });
                            (item.map(|item| item.title.as_str()), available)
                        }
                    };
                    LinkRow {
                        id: link.id,
                        title: title.unwrap_or_else(|| tr("Unavailable target")).to_owned(),
                        target: link.target,
                        unavailable: !available,
                    }
                })
                .collect(),
        }
    }
}

fn activate(map: Uuid, pin: Uuid, link: Uuid, origin: Id) -> Action {
    Action::Activate {
        map,
        pin,
        link,
        origin,
    }
}

fn item_button(ui: &mut egui::Ui, label: &str, link: &LinkRow) -> egui::Response {
    let (kind, icon) = match link.target {
        MapTarget::Document(_) => (tr("Document"), ToolbarIcon::FileText),
        MapTarget::Image(_) => (tr("Image"), ToolbarIcon::Image),
        MapTarget::Map(_) => (tr("Submap"), ToolbarIcon::Map),
    };
    let label = if link.unavailable {
        format!("{label} · {kind} · {}", tr("Unavailable"))
    } else {
        format!("{label} · {kind}")
    };
    let icon = icon.image(ui, ui.visuals().text_color());
    ui.add(egui::Button::new((icon, label)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::maps::{Map, MapPosition};

    #[test]
    fn maps_binder_preserves_pin_and_link_identity_without_recursing_through_submaps() {
        let mut project = Project::new("Map graph");
        let mut first = Map::new("World", Uuid::new_v4());
        let mut second = Map::new("City", Uuid::new_v4());
        let point = MapPosition { x: 5000, y: 5000 };
        let empty = MapPin::new("River", point);
        let mut sole = MapPin::new("City gates", point);
        let mut multi = MapPin::new("Town square", point);
        let mut cycle = MapPin::new("Outside city", point);
        let submap = sole.add_link(MapTarget::Map(second.id)).unwrap();
        let document = multi.add_link(MapTarget::Document(Uuid::new_v4())).unwrap();
        let shared_submap = multi.add_link(MapTarget::Map(second.id)).unwrap();
        let image = multi.add_link(MapTarget::Image(Uuid::new_v4())).unwrap();
        let back = cycle.add_link(MapTarget::Map(first.id)).unwrap();
        first
            .pins
            .extend([empty.clone(), sole.clone(), multi.clone()]);
        second.pins.push(cycle.clone());
        project.maps.extend([first.clone(), second.clone()]);

        let projection = Projection::capture(&project).unwrap();
        assert_eq!(projection.maps.len(), 2);
        let rows = &projection.maps[0].pins;
        assert_eq!(
            rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            [empty.id, sole.id, multi.id]
        );
        assert!(rows[0].links.is_empty());
        assert_eq!(rows[1].links.len(), 1);
        assert_eq!(rows[1].links[0].id, submap);
        assert_eq!(rows[1].links[0].title, "City");
        assert_eq!(
            rows[2].links.iter().map(|row| row.id).collect::<Vec<_>>(),
            [document, shared_submap, image]
        );
        assert_eq!(
            rows[2]
                .links
                .iter()
                .map(|row| row.unavailable)
                .collect::<Vec<_>>(),
            [true, false, true]
        );
        assert_eq!(projection.maps[1].pins[0].links[0].id, back);

        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut projection = projection;
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| projection.show(ui),
            )
        };
        let mut click = |title| {
            let _ = frame(vec![]);
            let position = frame(vec![])
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == title => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing Binder row {title}"));
            let pointer = |pressed| egui::Event::PointerButton {
                pos: position,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = frame(vec![egui::Event::PointerMoved(position), pointer(true)]);
            let _ = frame(vec![pointer(false)]);
        };
        click("Maps");
        click("Town square");
        click("City · Submap");
        assert!(matches!(
            projection.action,
            Some(Action::Activate { map, pin, link, .. })
                if map == first.id && pin == multi.id && link == shared_submap
        ));
    }
}
