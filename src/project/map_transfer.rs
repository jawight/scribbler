use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use uuid::Uuid;

use super::{Attachment, Item, Kind, Project, ProjectError};
use crate::{
    maps::MapTarget,
    metadata::{Choice, FieldValue},
    planning::{BibleField, RecordKind},
    rich_text::{ImageSource, validate_image_data},
};

impl Project {
    pub(super) fn copy_maps_from(
        &mut self,
        source: &Self,
        items: BTreeMap<Uuid, Uuid>,
    ) -> Result<Vec<String>, ProjectError> {
        let mut warnings = Vec::new();
        let mut places = BTreeSet::new();
        let mut records = BTreeSet::new();
        for pin in source.maps.iter().flat_map(|map| &map.pins) {
            if let Some(id) = pin.place.filter(|id| places.insert(*id)) {
                let place = source
                    .story_bible
                    .record(id)
                    .filter(|record| record.kind == RecordKind::Place)
                    .ok_or(ProjectError::Invalid(
                        "a map pin's Place could not be copied",
                    ))?;
                records.insert(id);
                records.extend(&place.tags);
            }
        }

        let records: BTreeMap<_, _> = records.into_iter().map(|id| (id, Uuid::new_v4())).collect();
        let mut categories = BTreeMap::new();
        let mut fields = BTreeMap::new();
        let mut choices = BTreeMap::new();
        for mut record in source
            .story_bible
            .records
            .iter()
            .filter(|record| records.contains_key(&record.id))
            .cloned()
        {
            record.id = records[&record.id];
            for tag in &mut record.tags {
                *tag = records[tag];
            }
            record.books.retain(|id| {
                if self.planning_books().iter().any(|book| book.id == *id) {
                    return true;
                }
                warnings.push(format!(
                    "{}: omitted unavailable book association {id}.",
                    record.name
                ));
                false
            });
            if let Some(id) = &mut record.category {
                *id = *categories.entry(*id).or_insert_with(|| {
                    let category = source
                        .story_bible
                        .categories
                        .iter()
                        .find(|choice| choice.id == *id)
                        .expect("source category validated");
                    copy_category(category, &mut self.story_bible.categories, &mut warnings)
                });
            }
            record.values = std::mem::take(&mut record.values)
                .into_iter()
                .map(|(id, mut value)| {
                    let destination_id = *fields.entry(id).or_insert_with(|| {
                        let field = source
                            .story_bible
                            .fields
                            .iter()
                            .find(|field| field.definition.id == id)
                            .expect("source field validated");
                        copy_field(
                            field,
                            &mut self.story_bible.fields,
                            &mut choices,
                            &mut warnings,
                        )
                    });
                    if let FieldValue::List(choice) = &mut value {
                        *choice = choices[&(id, *choice)];
                    }
                    (destination_id, value)
                })
                .collect();
            if let Some(image) = &mut record.image {
                image.id = Uuid::new_v4();
                match &mut image.source {
                    ImageSource::Binder(reference) => {
                        if let Some(&id) = items.get(&reference.item_id)
                            && self.get(id).is_some_and(|item| !item.has_linked_media())
                            && self.binder_image_bytes(id).is_ok()
                        {
                            reference.item_id = id;
                        } else if let Ok(bytes) = source.binder_image_bytes(reference.item_id) {
                            image.source = ImageSource::Embedded(STANDARD.encode(bytes).into());
                        } else {
                            image.source = ImageSource::BinderUnavailable(reference.clone());
                            warnings.push(format!(
                                "{}: image {} is unavailable.",
                                record.name, image.name
                            ));
                        }
                    }
                    ImageSource::BinderUnavailable(_) => {
                        warnings.push(format!(
                            "{}: image {} is unavailable.",
                            record.name, image.name
                        ));
                    }
                    _ => {}
                }
            }
            self.story_bible.records.push(record);
        }

        let mut maps: BTreeMap<_, _> = source
            .maps
            .iter()
            .map(|map| (map.id, Uuid::new_v4()))
            .collect();
        let mut images = BTreeMap::new();
        let mut documents = items.clone();
        for mut map in source.maps.iter().cloned() {
            map.id = maps[&map.id];
            let image_title = format!("{} background", map.title);
            map.background = self.copy_map_image(
                source,
                &items,
                &mut images,
                map.background,
                &image_title,
                &mut warnings,
            );
            for pin in &mut map.pins {
                pin.id = Uuid::new_v4();
                pin.place = pin.place.map(|id| records[&id]);
                for link in &mut pin.links {
                    link.id = Uuid::new_v4();
                    let label = format!("{} / {}", map.title, pin.label);
                    match &mut link.target {
                        MapTarget::Document(id) => {
                            *id = remap_target(&mut documents, *id, &label, &mut warnings);
                        }
                        MapTarget::Image(id) => {
                            *id = self.copy_map_image(
                                source,
                                &items,
                                &mut images,
                                *id,
                                &label,
                                &mut warnings,
                            );
                        }
                        MapTarget::Map(id) => {
                            *id = remap_target(&mut maps, *id, &label, &mut warnings);
                        }
                    }
                }
            }
            self.maps.push(map);
        }
        Ok(warnings)
    }

    fn copy_map_image(
        &mut self,
        source: &Self,
        items: &BTreeMap<Uuid, Uuid>,
        images: &mut BTreeMap<Uuid, Uuid>,
        id: Uuid,
        label: &str,
        warnings: &mut Vec<String>,
    ) -> Uuid {
        let copied = *images.entry(id).or_insert_with(|| {
            if let Some(&id) = items.get(&id)
                && self.get(id).is_some_and(|item| !item.has_linked_media())
                && self.binder_image_bytes(id).is_ok()
            {
                return id;
            }
            let missing = Uuid::new_v4();
            let Ok(bytes) = source.binder_image_bytes(id) else {
                return missing;
            };
            let Some(document) = source.binder_image_document(id) else {
                return missing;
            };
            let Ok((format, _, _)) = validate_image_data(&bytes) else {
                return missing;
            };
            let extension = if format == image::ImageFormat::Png {
                "png"
            } else {
                "jpg"
            };
            let Some(research) = self
                .items
                .iter_mut()
                .find(|item| item.kind == Kind::Research)
            else {
                return missing;
            };
            let mut image = Item::new(&document.title, Kind::Text);
            image.included = false;
            image.attachments.push(Attachment {
                name: format!("{}.{extension}", document.title),
                data_base64: STANDARD.encode(bytes),
            });
            let id = image.id;
            research.children.push(image);
            id
        });
        if self.get(copied).is_none() {
            warnings.push(format!("{label}: image {id} is unavailable."));
        }
        copied
    }
}

fn remap_target(
    ids: &mut BTreeMap<Uuid, Uuid>,
    id: Uuid,
    label: &str,
    warnings: &mut Vec<String>,
) -> Uuid {
    *ids.entry(id).or_insert_with(|| {
        warnings.push(format!("{label}: target {id} is unavailable."));
        Uuid::new_v4()
    })
}

pub(super) fn same_name(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

pub(super) fn available_name(name: &str, mut taken: impl FnMut(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_owned();
    }
    for number in 1.. {
        let candidate = if number == 1 {
            format!("{name} (imported)")
        } else {
            format!("{name} (imported {number})")
        };
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

fn copy_category(
    source: &Choice,
    destination: &mut Vec<Choice>,
    warnings: &mut Vec<String>,
) -> Uuid {
    if let Some(existing) = destination
        .iter()
        .find(|choice| same_name(&choice.name, &source.name) && choice.color == source.color)
    {
        return existing.id;
    }
    let mut copied = source.clone();
    copied.id = Uuid::new_v4();
    copied.name = available_name(&source.name, |name| {
        destination
            .iter()
            .any(|choice| same_name(&choice.name, name))
    });
    if copied.name != source.name {
        warnings.push(format!(
            "Category {} imported as {}.",
            source.name, copied.name
        ));
    }
    let id = copied.id;
    destination.push(copied);
    id
}

fn equivalent_fields(a: &BibleField, b: &BibleField) -> bool {
    let mut a = a.clone();
    a.definition.id = b.definition.id;
    a.definition.scrivener_id = b.definition.scrivener_id.clone();
    if !same_name(&a.definition.name, &b.definition.name) {
        return false;
    }
    a.definition.name = b.definition.name.clone();
    for (option, other) in a.definition.options.iter_mut().zip(&b.definition.options) {
        option.id = other.id;
    }
    a == *b
}

fn copy_field(
    source: &BibleField,
    destination: &mut Vec<BibleField>,
    choices: &mut BTreeMap<(Uuid, Uuid), Uuid>,
    warnings: &mut Vec<String>,
) -> Uuid {
    let existing = destination
        .iter()
        .find(|field| equivalent_fields(source, field));
    let field = if let Some(existing) = existing {
        existing
    } else {
        let mut copied = source.clone();
        let definition = &mut copied.definition;
        definition.id = Uuid::new_v4();
        definition.scrivener_id = None;
        definition.name = available_name(&definition.name, |name| {
            destination.iter().any(|field| {
                field.record_kind == source.record_kind && same_name(&field.definition.name, name)
            })
        });
        if definition.name != source.definition.name {
            warnings.push(format!(
                "Field {} imported as {}.",
                source.definition.name, definition.name
            ));
        }
        for option in &mut definition.options {
            option.id = Uuid::new_v4();
        }
        destination.push(copied);
        destination.last().expect("field just added")
    };
    for (old, new) in source
        .definition
        .options
        .iter()
        .zip(&field.definition.options)
    {
        choices.insert((source.definition.id, old.id), new.id);
    }
    field.definition.id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        maps::{Map, MapPin, MapPosition},
        metadata::FieldKind,
        planning::{BibleRecord, Book, Series},
    };

    #[test]
    fn import_copies_shared_places_tags_and_pins_with_independent_ids() {
        let mut source = Project::new("Source");
        let document = source.items[0].children[0].id;
        let mut place = BibleRecord::new(RecordKind::Place);
        place.name = "City".into();
        place.description = "History".into();
        let mut tag = BibleRecord::new(RecordKind::Tag);
        tag.name = "Coast".into();
        place.tags.push(tag.id);
        let mut category = Choice::new("Region");
        category.color = Some([2, 3, 4]);
        place.category = Some(category.id);
        let book = Book::new("Book".into());
        place.books.push(book.id);
        source.story_series = Some(Series {
            title: "Series".into(),
            books: vec![book],
            manuscript_book: None,
        });
        source.story_bible.categories.push(category.clone());
        source
            .story_bible
            .records
            .extend([place.clone(), tag.clone()]);

        let mut outer = Map::new("Country", Uuid::new_v4());
        let mut inner = Map::new("City", Uuid::new_v4());
        let mut pin = MapPin::new("Pin", MapPosition { x: 2500, y: 5000 });
        pin.set_place(&source.story_bible, Some(place.id));
        pin.add_link(MapTarget::Document(document));
        pin.add_link(MapTarget::Map(inner.id));
        outer.pins.push(pin.clone());
        inner.pins.push(MapPin::new("Second pin", pin.position));
        inner.pins[0].place = Some(place.id);
        inner.pins[0].add_link(MapTarget::Map(outer.id));
        source.maps.extend([outer, inner]);

        let mut destination = Project::new("Destination");
        let mut old_place = BibleRecord::new(RecordKind::Place);
        old_place.name = place.name.clone();
        let mut old_tag = BibleRecord::new(RecordKind::Tag);
        old_tag.name = tag.name.clone();
        destination.story_bible.records.extend([old_place, old_tag]);
        let mut existing = Choice::new("Region");
        existing.color = Some([8, 9, 10]);
        destination.story_bible.categories.push(existing.clone());

        let (_, warnings) = destination.import_project_with_warnings(&source).unwrap();
        assert!(
            warnings
                .iter()
                .any(|notice| notice.contains("Region (imported)"))
        );
        assert!(
            warnings
                .iter()
                .any(|notice| notice.contains("book association"))
        );
        assert!(warnings.iter().any(|notice| notice.contains("unavailable")));
        assert!(destination.story_series.is_none());
        assert_eq!(destination.story_bible.categories[0], existing);

        let outer = &destination.maps[0];
        let inner = &destination.maps[1];
        let imported = &outer.pins[0];
        assert_ne!(outer.id, source.maps[0].id);
        assert_ne!(imported.id, pin.id);
        assert_eq!(imported.position, pin.position);
        assert_eq!(imported.place, inner.pins[0].place);
        assert_ne!(imported.place, Some(place.id));
        assert_eq!(imported.links[1].target, MapTarget::Map(inner.id));
        assert_eq!(inner.pins[0].links[0].target, MapTarget::Map(outer.id));
        let MapTarget::Document(imported_document) = imported.links[0].target else {
            panic!("document link changed type");
        };
        assert_ne!(imported_document, document);
        assert!(destination.get(imported_document).is_some());
        let imported_place = destination
            .story_bible
            .record(imported.place.unwrap())
            .unwrap();
        assert_eq!(imported_place.description, "History");
        assert!(imported_place.books.is_empty());
        assert_ne!(imported_place.tags, [tag.id]);
        assert_eq!(
            destination
                .story_bible
                .records
                .iter()
                .filter(|record| record.name == "City")
                .count(),
            2
        );
        assert_eq!(
            destination
                .story_bible
                .records
                .iter()
                .filter(|record| record.name == "Coast")
                .count(),
            2
        );
    }

    #[test]
    fn copied_map_and_place_images_resolve_after_source_files_are_removed() {
        use crate::rich_text::{BinderImageSource, InlineImage};
        let directory =
            std::env::temp_dir().join(format!("scribbler-map-import-{}", Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let image_path = directory.join("Landmark.png");
        image::RgbImage::new(2, 2).save(&image_path).unwrap();
        let mut source = Project::new("Source");
        let managed = Map::import_image(&image_path).unwrap();
        let managed_id = managed.id;
        let mut linked = Item::new("Linked landmark", Kind::Text);
        linked.external_media = Some(image_path.clone());
        let linked_id = linked.id;
        let research = source
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        assert!(source.insert(managed, research, None));
        assert!(source.insert(linked, research, None));

        let mut place = BibleRecord::new(RecordKind::Place);
        place.name = "Landmark".into();
        place.image = Some(InlineImage {
            id: Uuid::new_v4(),
            anchor: 0,
            name: "Landmark".into(),
            source: ImageSource::Binder(BinderImageSource {
                item_id: linked_id,
                original_filename: "Landmark.png".into(),
                width: 2,
                height: 2,
            }),
            equation: None,
        });
        let mut map = Map::new("Region", managed_id);
        let mut pin = MapPin::new("Landmark", MapPosition { x: 3000, y: 4500 });
        pin.place = Some(place.id);
        pin.add_link(MapTarget::Image(linked_id));
        map.pins.push(pin);
        source.story_bible.records.push(place);
        source.maps.push(map);

        let mut destination = Project::new("Destination");
        let (_, warnings) = destination.import_project_with_warnings(&source).unwrap();
        std::fs::remove_dir_all(directory).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let copied = &destination.maps[0];
        assert_ne!(copied.background, managed_id);
        assert!(destination.map_background_bytes(copied.background).is_ok());
        let MapTarget::Image(id) = copied.pins[0].links[0].target else {
            panic!("expected map image");
        };
        assert_ne!(id, linked_id);
        assert!(!destination.get(id).unwrap().has_linked_media());
        assert!(destination.binder_image_bytes(id).is_ok());
        let place_image = destination
            .story_bible
            .record(copied.pins[0].place.unwrap())
            .unwrap()
            .image
            .as_ref()
            .unwrap();
        assert!(matches!(place_image.source, ImageSource::Embedded(_)));
        assert!(destination.inline_image_bytes(place_image).is_ok());
    }

    #[test]
    fn importing_equivalent_list_fields_reuses_definition_and_maps_choice() {
        let mut definition = crate::metadata::FieldDefinition::new("Climate", FieldKind::List);
        definition.options.push(Choice::new("Mild"));
        let source = BibleField {
            record_kind: RecordKind::Place,
            definition,
            paragraph: false,
        };
        let mut fields = Vec::new();
        let mut choices = BTreeMap::new();
        let mut warnings = Vec::new();
        let copied = copy_field(&source, &mut fields, &mut choices, &mut warnings);
        assert_ne!(copied, source.definition.id);
        let option = source.definition.options[0].id;
        assert_eq!(
            choices[&(source.definition.id, option)],
            fields[0].definition.options[0].id
        );
        assert_eq!(
            copy_field(&source, &mut fields, &mut choices, &mut warnings),
            copied
        );

        let mut divergent = source.clone();
        divergent.definition.options.push(Choice::new("Cold"));
        assert_ne!(
            copy_field(&divergent, &mut fields, &mut choices, &mut warnings),
            copied
        );
        assert_eq!(fields[1].definition.name, "Climate (imported)");
        assert_eq!(fields[1].definition.options.len(), 2);
        assert_eq!(warnings.len(), 1);
    }
}
