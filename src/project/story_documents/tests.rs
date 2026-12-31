use super::*;
use crate::{
    metadata::{FieldDefinition, FieldKind, FieldValue},
    planning::{BibleField, BibleRecord, RecordKind, Scene, Timeline},
};

fn record(kind: RecordKind, title: &str) -> BibleRecord {
    let mut record = BibleRecord::new(kind);
    record.name = title.to_owned();
    record
}

fn character_field(name: &str, kind: FieldKind, paragraph: bool) -> BibleField {
    BibleField {
        record_kind: RecordKind::Character,
        definition: FieldDefinition::new(name, kind),
        paragraph,
    }
}

#[test]
fn story_bible_rejects_mismatched_field_values_and_unknown_scene_links() {
    let mut project = Project::new("Fixture");
    let field = character_field("Birthday", FieldKind::Date, false);
    let mut mira = record(RecordKind::Character, "Mira");
    mira.values
        .insert(field.definition.id, FieldValue::Date("2026-02-29".into()));
    project.story_bible.fields.push(field);
    project.story_bible.records.push(mira);
    assert!(project.validate().is_err());
    project.story_bible.records[0].values.clear();
    project.validate().unwrap();
    let mut timeline = Timeline::new();
    let mut scene = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
    scene.title = "Lock".into();
    scene.bible_links.push(Uuid::new_v4());
    timeline.scenes.push(scene);
    project.timeline = Some(timeline);
    assert!(project.validate().is_err());
}

#[test]
fn migrates_legacy_story_data_and_scene_links_into_reopenable_documents() {
    use crate::{
        maps::{Map, MapPin, MapPosition},
        metadata::Choice,
        planning::{Book, Series, TimelineScope},
        rich_text::{ImageSource, InlineImage},
    };
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use image::ImageEncoder as _;

    let mut project = Project::new("Fixture");
    let mut person = record(RecordKind::Character, "Mira");
    let mut place = record(RecordKind::Place, "Harbor");
    let tag = record(RecordKind::Tag, "Witness");
    let note = record(RecordKind::Note, "Alibi");
    let category = Choice::new("Coast");
    let field = character_field("Oath", FieldKind::Text, true);
    let mut book = Book::new("Book One".into());
    person.books.push(book.id);
    person.description = "Description".into();
    person.tags.push(tag.id);
    person.category = Some(category.id);
    person
        .values
        .insert(field.definition.id, FieldValue::Text("One\nTwo".into()));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&[20, 40, 80, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    person.image = Some(InlineImage {
        id: Uuid::new_v4(),
        anchor: 0,
        name: "Portrait.png".into(),
        source: ImageSource::Embedded(STANDARD.encode(&png).into()),
        equation: None,
    });
    let mut timeline = Timeline::new();
    let mut scene = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
    scene.title = "The meeting".into();
    scene.bible_links = vec![person.id, place.id, tag.id, note.id];
    timeline.scenes.push(scene);
    book.timeline = Some(timeline);
    let book_id = book.id;
    project.story_series = Some(Series {
        title: "Series".into(),
        books: vec![book],
        manuscript_book: Some(book_id),
    });
    let picture = Item::new("Map background", Kind::Text);
    let mut map = Map::new("Coast", picture.id);
    let mut pin = MapPin::new("Pin", MapPosition { x: 0, y: 0 });
    pin.place = Some(place.id);
    map.pins.push(pin);
    project.maps.push(map);
    // A Binder document can already use a legacy record UUID.
    let mut collision = Item::new("Existing document", Kind::Text);
    collision.id = place.id;
    project.items[1].children.extend([picture, collision]);
    place.description = "A quiet port".into();
    project.story_bible.records = vec![person.clone(), place.clone(), tag.clone(), note.clone()];
    project.story_bible.categories.push(category);
    project.story_bible.fields.push(field);
    project.validate().unwrap();

    assert!(project.migrate_story_documents());
    assert!(!project.migrate_story_documents());
    project.validate().unwrap();
    let path = std::env::temp_dir().join(format!("scribbler-story-{}.scbr", Uuid::new_v4()));
    project.write_new(&path).unwrap();
    let project = Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(project.story_bible.is_empty());
    let group = project.items[1].children.last().unwrap();
    assert_eq!(group.title, "Story Reference");
    assert!(!group.included);
    let person = &group.children[0];
    assert!(person.text.starts_with("Description"));
    assert_eq!(person.metadata.story_type, Some(StoryType::Person));
    assert_eq!(person.metadata.story_books, [book_id]);
    assert_eq!(person.metadata.story_category, "Coast");
    assert_eq!(
        person.metadata.custom[&project.metadata.fields[0].id],
        FieldValue::Text("One\nTwo".into())
    );
    assert!(project.metadata.fields[0].text_display.wraps);
    assert_eq!(
        project
            .inline_image_bytes(&person.rich_text.as_ref().unwrap().images()[0])
            .unwrap(),
        png
    );
    let organization = project.organization_state.as_ref().unwrap();
    assert_eq!(
        organization.item_keywords(person.id).next().unwrap().name,
        "Witness"
    );
    assert_eq!(project.get(place.id).unwrap().title, "Existing document");
    assert_eq!(
        group.children[1].metadata.story_type,
        Some(StoryType::Place)
    );
    assert_eq!(project.maps[0].pins[0].place, None);
    assert_eq!(project.maps[0].pins[0].label, "Harbor");
    assert_eq!(
        project.maps[0].pins[0].links[0].target,
        crate::maps::MapTarget::Document(group.children[1].id)
    );
    let scene = &project
        .planning_timeline(TimelineScope::Book(book_id))
        .unwrap()
        .scenes[0];
    assert!(scene.bible_links.is_empty());
    assert_eq!(
        scene.reference_documents,
        group
            .children
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>()
    );
}
