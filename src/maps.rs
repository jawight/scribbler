//! Image-relative maps, their pins, and links to project content.

use std::{collections::HashSet, io, path::Path};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    planning::{BibleRecord, RecordKind, StoryBible},
    project::{Attachment, BinderImageDocument, Item, Kind, Project, ResearchMediaKind},
    rich_text::{read_image_file, validate_image_data},
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Map {
    pub id: Uuid,
    pub title: String,
    pub background: Uuid,
    #[serde(default)]
    pub pins: Vec<MapPin>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_placement_review: bool,
}

impl Map {
    pub fn new(title: impl Into<String>, background: Uuid) -> Self {
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            background,
            pins: Vec::new(),
            needs_placement_review: false,
        }
    }

    pub fn import_image(source: &Path) -> io::Result<Item> {
        let bytes = read_image_file(source)?;
        let (format, _, _) = validate_image_data(&bytes)?;
        let title = source
            .file_stem()
            .map(|name| name.to_string_lossy())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or("Image".into());
        let extension = match format {
            image::ImageFormat::Png => "png",
            image::ImageFormat::Jpeg => "jpg",
            _ => unreachable!("only validated PNG and JPEG images"),
        };
        let mut item = Item::new(title.as_ref(), Kind::Text);
        item.included = false;
        item.attachments.push(Attachment {
            name: format!("{title}.{extension}"),
            data_base64: STANDARD.encode(bytes),
        });
        Ok(item)
    }

    pub fn pin(&self, id: Uuid) -> Option<&MapPin> {
        self.pins.iter().find(|pin| pin.id == id)
    }

    pub fn pin_mut(&mut self, id: Uuid) -> Option<&mut MapPin> {
        self.pins.iter_mut().find(|pin| pin.id == id)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MapPosition {
    pub x: u16,
    pub y: u16,
}

impl MapPosition {
    pub const SCALE: u16 = 10_000;
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MapPin {
    pub id: Uuid,
    pub label: String,
    pub position: MapPosition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Uuid>,
    #[serde(default)]
    pub links: Vec<MapLink>,
}

impl MapPin {
    pub fn new(label: impl Into<String>, position: MapPosition) -> Self {
        Self {
            id: Uuid::new_v4(),
            label: label.into(),
            position,
            place: None,
            links: Vec::new(),
        }
    }

    pub fn display_label<'a>(&'a self, bible: &'a StoryBible) -> &'a str {
        self.place
            .and_then(|id| place_record(bible, id))
            .map_or(self.label.as_str(), |place| place.name.as_str())
    }

    pub fn rename(&mut self, bible: &mut StoryBible, label: impl Into<String>) -> bool {
        let label = label.into();
        if label.trim().is_empty() || self.display_label(bible) == label {
            return false;
        }
        if let Some(place) = self.place {
            let Some(place) = bible
                .records
                .iter_mut()
                .find(|record| record.id == place && record.kind == RecordKind::Place)
            else {
                return false;
            };
            place.name = label;
        } else {
            self.label = label;
        }
        true
    }

    pub fn set_place(&mut self, bible: &StoryBible, place: Option<Uuid>) -> bool {
        if self.place == place || place.is_some_and(|id| place_record(bible, id).is_none()) {
            return false;
        }
        if place.is_none() {
            self.label = self.display_label(bible).to_owned();
        }
        self.place = place;
        true
    }

    pub fn add_link(&mut self, target: MapTarget) -> Option<Uuid> {
        if self.links.iter().any(|link| link.target == target) {
            return None;
        }
        let link = MapLink::new(target);
        let id = link.id;
        self.links.push(link);
        Some(id)
    }

    pub fn relink(&mut self, id: Uuid, target: MapTarget) -> bool {
        if self.links.iter().any(|link| link.target == target) {
            return false;
        }
        let Some(link) = self.links.iter_mut().find(|link| link.id == id) else {
            return false;
        };
        link.target = target;
        true
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MapLink {
    pub id: Uuid,
    pub target: MapTarget,
}

impl MapLink {
    pub fn new(target: MapTarget) -> Self {
        Self {
            id: Uuid::new_v4(),
            target,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapTarget {
    Document(Uuid),
    Image(Uuid),
    Map(Uuid),
}

fn place_record(bible: &StoryBible, id: Uuid) -> Option<&BibleRecord> {
    bible
        .record(id)
        .filter(|record| record.kind == RecordKind::Place)
}

pub fn detach_place(maps: &mut [Map], bible: &StoryBible, id: Uuid) {
    for pin in maps.iter_mut().flat_map(|map| &mut map.pins) {
        if pin.place == Some(id) {
            pin.set_place(bible, None);
        }
    }
}

pub(crate) fn validate(maps: &[Map], bible: &StoryBible) -> Result<(), &'static str> {
    let mut ids = HashSet::new();
    for map in maps {
        if !ids.insert(map.id) || map.title.trim().is_empty() {
            return Err("invalid map identifier or title");
        }
        for pin in &map.pins {
            if !ids.insert(pin.id)
                || pin.label.trim().is_empty()
                || pin.position.x > MapPosition::SCALE
                || pin.position.y > MapPosition::SCALE
                || pin
                    .place
                    .is_some_and(|id| place_record(bible, id).is_none())
            {
                return Err("invalid map pin identifier, label, coordinates or Place");
            }
            let mut targets = HashSet::new();
            if pin
                .links
                .iter()
                .any(|link| !ids.insert(link.id) || !targets.insert(link.target))
            {
                return Err("invalid map link identifier or duplicate pin target");
            }
        }
    }
    Ok(())
}

impl Project {
    pub fn map(&self, id: Uuid) -> Option<&Map> {
        self.maps.iter().find(|map| map.id == id)
    }

    pub fn map_mut(&mut self, id: Uuid) -> Option<&mut Map> {
        self.maps.iter_mut().find(|map| map.id == id)
    }

    fn is_map_background_candidate(&self, id: Uuid) -> bool {
        self.get(id)
            .is_some_and(|item| item.replaceable_media_kind() == Some(ResearchMediaKind::Image))
            && !self.item_is_trashed(id)
    }

    pub fn map_background_documents(&self) -> Vec<BinderImageDocument> {
        self.binder_image_documents()
            .into_iter()
            .filter(|image| self.is_map_background_candidate(image.item_id))
            .collect()
    }

    pub fn map_background_bytes(&self, image_id: Uuid) -> io::Result<Vec<u8>> {
        if !self.is_map_background_candidate(image_id) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Map image unavailable.",
            ));
        }
        self.binder_image_bytes(image_id)
    }

    pub fn mark_map_background_changed(&mut self, image_id: Uuid) -> bool {
        let mut changed = false;
        for map in self
            .maps
            .iter_mut()
            .filter(|map| map.background == image_id)
        {
            changed |= !map.needs_placement_review;
            map.needs_placement_review = true;
        }
        changed
    }

    pub(crate) fn review_changed_map_backgrounds(&mut self, before: &Self) {
        let affected: Vec<_> = self
            .maps
            .iter()
            .filter_map(|map| {
                let previous = before.map(map.id)?;
                if previous.background != map.background {
                    return Some(map.id);
                }
                let payload_changed = match (before.get(map.background), self.get(map.background)) {
                    (Some(old), Some(new)) => old.attachments != new.attachments,
                    _ => false,
                };
                payload_changed.then_some(map.id)
            })
            .collect();
        for id in affected {
            if let Some(map) = self.map_mut(id) {
                map.needs_placement_review = true;
            }
        }
    }

    pub(crate) fn remap_template_map_targets(&mut self, old_items: &[Item]) {
        if self.maps.is_empty() {
            return;
        }
        let mut ids = std::collections::HashMap::new();
        let mut pending: Vec<_> = old_items.iter().zip(&self.items).collect();
        while let Some((old, new)) = pending.pop() {
            ids.insert(old.id, new.id);
            pending.extend(old.children.iter().zip(&new.children));
        }

        let remap = |id: &mut Uuid| {
            if let Some(&replacement) = ids.get(id) {
                *id = replacement;
            }
        };
        let mut referenced_places = HashSet::new();
        for map in &mut self.maps {
            remap(&mut map.background);
            for pin in &mut map.pins {
                referenced_places.extend(pin.place);
                for link in &mut pin.links {
                    match &mut link.target {
                        MapTarget::Document(id) | MapTarget::Image(id) => remap(id),
                        MapTarget::Map(_) => {}
                    }
                }
            }
        }

        let referenced_tags: HashSet<_> = self
            .story_bible
            .records
            .iter()
            .filter(|record| referenced_places.contains(&record.id))
            .flat_map(|record| record.tags.iter().copied())
            .collect();
        for record in &mut self.story_bible.records {
            if (referenced_places.contains(&record.id) || referenced_tags.contains(&record.id))
                && let Some(image) = &mut record.image
                && let crate::rich_text::ImageSource::Binder(source) = &mut image.source
            {
                remap(&mut source.item_id);
            }
        }
    }

    pub fn replace_research_media(&mut self, id: Uuid, source: &Path) -> io::Result<bool> {
        if self.maps.iter().any(|map| map.background == id) {
            if !self.is_map_background_candidate(id) {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "Map image unavailable.",
                ));
            }
            let replacement = Map::import_image(source)?.attachments.remove(0);
            let item = self.get_mut(id).expect("active map background");
            let (index, _) = item.managed_media().expect("managed map background");
            if item.attachments[index] == replacement {
                return Ok(false);
            }
            item.attachments[index] = replacement;
            item.mark_modified();
            self.mark_map_background_changed(id);
            return Ok(true);
        }
        let Some(item) = self.get_mut(id) else {
            return Ok(false);
        };
        if !item.replace_research_media(source)? {
            return Ok(false);
        }
        item.mark_modified();
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Cursor};

    struct TestDirectory(std::path::PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("scribbler-maps-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn image(path: &Path, pixel: u8) {
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(2, 2, image::Luma([pixel])))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        fs::write(path, png.into_inner()).unwrap();
    }

    #[test]
    fn maps_and_pin_links_round_trip_without_requiring_available_targets() {
        let dir = TestDirectory::new();
        let path = dir.0.join("project.scrib");
        let mut project = Project::new("Maps");
        let mut parent = Map::new("Parent", Uuid::new_v4());
        let mut child = Map::new("Child", parent.background);
        let destination = MapTarget::Document(Uuid::new_v4());
        let (parent_id, child_id) = (parent.id, child.id);
        for (map, submap) in [(&mut parent, child_id), (&mut child, parent_id)] {
            let mut pin = MapPin::new("Town", MapPosition { x: 2500, y: 9900 });
            let first = pin.add_link(destination).unwrap();
            assert!(pin.add_link(destination).is_none());
            let second = pin.add_link(MapTarget::Map(submap)).unwrap();
            assert!(!pin.relink(second, destination));
            assert_eq!(pin.links[0].id, first);
            assert_eq!(pin.links[1].id, second);
            map.pins.push(pin);
        }
        project.maps.extend([parent, child]);
        project.write(&path).unwrap();
        assert_eq!(Project::read(&path).unwrap().maps, project.maps);

        project.maps[0].pins[0]
            .links
            .push(MapLink::new(destination));
        assert!(project.validate().is_err());
    }

    #[test]
    fn older_project_json_defaults_to_no_maps() {
        let project = Project::new("Older project");
        let json = serde_json::to_value(&project).unwrap();
        assert!(json.get("maps").is_none());
        assert!(
            serde_json::from_value::<Project>(json)
                .unwrap()
                .maps
                .is_empty()
        );
    }

    #[test]
    fn shared_places_rename_across_maps_and_unlink_with_the_latest_label() {
        let mut bible = StoryBible::default();
        let mut place = BibleRecord::new(RecordKind::Place);
        place.name = "Old City".to_owned();
        let place_id = place.id;
        bible.upsert_record(place);
        let mut maps = [
            Map::new("First", Uuid::new_v4()),
            Map::new("Second", Uuid::new_v4()),
        ];
        let position = MapPosition { x: 1000, y: 8000 };
        let target = MapTarget::Document(Uuid::new_v4());
        for map in &mut maps {
            let mut pin = MapPin::new("Original", position);
            assert_eq!(pin.display_label(&bible), "Original");
            assert!(pin.set_place(&bible, Some(place_id)));
            assert_eq!(pin.display_label(&bible), "Old City");
            assert!(pin.links.is_empty());
            pin.add_link(target).unwrap();
            map.pins.push(pin);
        }
        let linked = maps.clone();
        assert!(maps[0].pins[0].rename(&mut bible, "New City"));
        for (map, original) in maps.iter().zip(&linked) {
            assert_eq!(map.pins[0].display_label(&bible), "New City");
            assert_eq!(map.pins[0].id, original.pins[0].id);
            assert_eq!(map.pins[0].position, position);
            assert_eq!(map.pins[0].links, original.pins[0].links);
        }
        assert!(maps[0].pins[0].set_place(&bible, None));
        assert!(maps[0].pins[0].rename(&mut bible, "Local landmark"));
        assert_eq!(maps[1].pins[0].display_label(&bible), "New City");
        detach_place(&mut maps, &bible, place_id);
        bible.remove_record(place_id);
        assert_eq!(maps[0].pins[0].display_label(&bible), "Local landmark");
        assert_eq!(maps[1].pins[0].display_label(&bible), "New City");
        assert!(maps.iter().all(|map| map.pins[0].place.is_none()));
        assert!(validate(&maps, &bible).is_ok());
    }

    #[test]
    fn template_copy_resolves_map_targets_against_new_binder_ids() {
        let dir = TestDirectory::new();
        let source = dir.0.join("background.png");
        image(&source, 0);
        let mut original = Project::new("Maps");
        let document = original.items[0].children[0].id;
        let research = original
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        let background = Map::import_image(&source).unwrap();
        let background_id = background.id;
        assert!(original.insert(background, research, None));

        let mut place = BibleRecord::new(RecordKind::Place);
        place.name = "Town".into();
        place.image = Some(crate::rich_text::InlineImage {
            id: Uuid::new_v4(),
            anchor: 0,
            name: "Portrait".into(),
            source: crate::rich_text::ImageSource::Binder(crate::rich_text::BinderImageSource {
                item_id: background_id,
                original_filename: "background.png".into(),
                width: 2,
                height: 2,
            }),
            equation: None,
        });
        let place_id = place.id;
        original.story_bible.upsert_record(place);
        let mut map = Map::new("First", background_id);
        let mut pin = MapPin::new("Town", MapPosition { x: 1200, y: 7000 });
        assert!(pin.set_place(&original.story_bible, Some(place_id)));
        pin.add_link(MapTarget::Document(document)).unwrap();
        pin.add_link(MapTarget::Map(map.id)).unwrap();
        pin.add_link(MapTarget::Image(background_id)).unwrap();
        map.pins.push(pin);
        original.maps.push(map);

        let copy = Project::from_template("Copied", &original);
        let map = &copy.maps[0];
        assert_ne!(copy.id, original.id);
        assert_ne!(map.background, background_id);
        assert!(copy.map_background_bytes(map.background).is_ok());
        let pin = &map.pins[0];
        assert_eq!(pin.place, Some(place_id));
        assert_eq!(
            pin.links[0].target,
            MapTarget::Document(copy.items[0].children[0].id)
        );
        assert_eq!(pin.links[1].target, MapTarget::Map(map.id));
        assert_eq!(pin.links[2].target, MapTarget::Image(map.background));
        let portrait = copy
            .story_bible
            .record(place_id)
            .unwrap()
            .image
            .as_ref()
            .unwrap();
        assert!(copy.inline_image_bytes(portrait).is_ok());

        let mut installed_starter = original.clone();
        installed_starter.prepare_template_starter();
        assert_ne!(installed_starter.id, original.id);
        let path = dir.0.join("starter.scrib");
        installed_starter.write(&path).unwrap();
        let reopened = Project::read(path).unwrap();
        assert_eq!(reopened.maps, original.maps);
        assert!(reopened.map_background_bytes(background_id).is_ok());
    }

    #[test]
    fn replacing_a_shared_image_persists_review_and_preserves_pins() {
        let dir = TestDirectory::new();
        let first = dir.0.join("first.png");
        let second = dir.0.join("second.png");
        image(&first, 0);
        image(&second, 255);
        let mut project = Project::new("Maps");
        let research = project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        let background = Map::import_image(&first).unwrap();
        let background_id = background.id;
        assert!(project.insert(background, research, None));
        let mut town = MapPin::new("Town", MapPosition { x: 1100, y: 2800 });
        town.add_link(MapTarget::Document(project.items[0].children[0].id));
        town.add_link(MapTarget::Image(background_id));
        for title in ["First", "Second"] {
            let mut map = Map::new(title, background_id);
            map.pins.push(MapPin::new(&town.label, town.position));
            for link in &town.links {
                map.pins[0].add_link(link.target);
            }
            project.maps.push(map);
        }
        let original = project.maps.clone();
        assert!(
            project
                .replace_research_media(background_id, &second)
                .unwrap()
        );
        assert_eq!(
            project.map_background_bytes(background_id).unwrap(),
            fs::read(second).unwrap()
        );
        let path = dir.0.join("project.scrib");
        project.write(&path).unwrap();
        let mut reopened = Project::read(&path).unwrap();
        for (map, before) in reopened.maps.iter_mut().zip(original) {
            assert!(map.needs_placement_review);
            assert_eq!(map.pins, before.pins);
            map.pins[0].position = MapPosition { x: 3200, y: 6400 };
            map.needs_placement_review = false;
        }
        reopened.write(&path).unwrap();
        let mut reopened = Project::read(&path).unwrap();
        assert!(reopened.maps.iter().all(|map| {
            !map.needs_placement_review
                && map.pins[0].position == MapPosition { x: 3200, y: 6400 }
                && map.pins[0].links.len() == 2
        }));
        assert!(
            reopened
                .replace_research_media(background_id, &first)
                .unwrap()
        );
        assert!(reopened.maps.iter().all(|map| map.needs_placement_review));
    }
}
