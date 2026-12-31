use super::*;
use crate::{
    organization::ReferenceTarget,
    rich_text::{AnnotationKind, CharacterFormat, FormatChange, FormatSpan, LinkedNote, TextColor},
};
use std::ops::Range;

const MANUSCRIPT: &str = "écho, wait! écho foot link";
const COMMENT_COLOR: TextColor = TextColor::rgb(22, 64, 142);
const FOOTNOTE_COLOR: TextColor = TextColor::rgb(204, 91, 32);

fn note(range: Range<usize>, body: &str, kind: AnnotationKind) -> LinkedNote {
    LinkedNote {
        range,
        kind,
        body: body.to_owned(),
        color: None,
        author: None,
        emphasis: Vec::new(),
        body_links: Vec::new(),
        footnote_number: None,
    }
}

fn document(item: &mut Item) {
    use AnnotationKind::{Comment, Footnote};

    item.text = MANUSCRIPT.to_owned();
    let rich = item.rich_text.get_or_insert_with(Default::default);
    rich.apply(MANUSCRIPT, 0..12, FormatChange::Bold(true));
    rich.set_link(
        MANUSCRIPT,
        24..28,
        ReferenceTarget::External("https://example.com".to_owned()),
    );
    rich.attach_linked_note(
        MANUSCRIPT,
        LinkedNote {
            author: Some("Ada".into()),
            color: Some(COMMENT_COLOR),
            emphasis: vec![FormatSpan {
                range: 0..2,
                format: CharacterFormat {
                    italic: true,
                    ..Default::default()
                },
            }],
            ..note(0..12, "é\nSecond line", Comment)
        },
    )
    .unwrap();
    rich.attach_linked_note(MANUSCRIPT, note(13..18, "second occurrence", Comment))
        .unwrap();
    rich.attach_linked_note(
        MANUSCRIPT,
        LinkedNote {
            color: Some(FOOTNOTE_COLOR),
            footnote_number: Some(7),
            ..note(19..23, "Footnote body", Footnote)
        },
    )
    .unwrap();
}

#[test]
fn sln_t01_native_attachment_keeps_exact_anchors_and_link() {
    let mut item = Item::new("Manuscript", Kind::Text);
    document(&mut item);
    let rich = item.rich_text.unwrap();
    assert_eq!(item.text, MANUSCRIPT);
    let anchors: Vec<_> = rich
        .annotations()
        .iter()
        .map(|note| {
            (
                &item.text[note.range.clone()],
                note.range.clone(),
                note.kind,
            )
        })
        .collect();
    assert_eq!(
        anchors,
        [
            ("écho, wait!", 0..12, AnnotationKind::Comment),
            ("écho", 13..18, AnnotationKind::Comment),
            ("foot", 19..23, AnnotationKind::Footnote),
        ]
    );
    assert!(rich.format_at(11).bold);
    assert_eq!(&item.text[rich.links()[0].range.clone()], "link");
}

#[test]
fn sln_t02_native_reopen_preserves_optional_metadata_and_emphasis() {
    let mut project = Project::new("Source");
    document(&mut project.items[0].children[0]);
    let encoded = serde_json::to_vec(&StoredProject {
        version: FORMAT_VERSION,
        project: &project,
    })
    .unwrap();
    let (reopened, _) = Project::read_document(encoded.as_slice()).unwrap();
    let notes = reopened.items[0].children[0]
        .rich_text
        .as_ref()
        .unwrap()
        .annotations();
    let [comment, plain, footnote] = notes else {
        panic!("expected two comments and a footnote");
    };
    assert_eq!(comment.body, "é\nSecond line");
    assert_eq!(comment.color, Some(COMMENT_COLOR));
    let details = comment.comment_details.as_ref().unwrap();
    assert_eq!(details.author, "Ada");
    assert_eq!(details.emphasis[0].range, 0..2);
    assert!(details.emphasis[0].format.italic);
    assert_eq!(plain.color, None);
    assert_eq!(plain.comment_details, None);
    assert_eq!(footnote.color, Some(FOOTNOTE_COLOR));
    assert_eq!(footnote.footnote_number, Some(7));
    assert_eq!(
        notes,
        project.items[0].children[0]
            .rich_text
            .as_ref()
            .unwrap()
            .annotations()
    );
}

#[test]
fn sln_t03_native_whole_project_import_renews_note_identities() {
    let mut source = Project::new("Source");
    document(&mut source.items[0].children[0]);
    let mut second_document = Item::new("Second", Kind::Text);
    document(&mut second_document);
    source.items[0].children.push(second_document);
    let before_import = serde_json::to_vec(&source).unwrap();
    let mut destination = Project::new("Destination");
    document(&mut destination.items[0].children[0]);
    let first = destination.import_project(&source).unwrap();
    let second = destination.import_project(&source).unwrap();
    for index in 0..2 {
        let first_item = destination.get(first).unwrap().children[0].children[index].id;
        let second_item = destination.get(second).unwrap().children[0].children[index].id;
        let first_rich = destination
            .get_mut(first_item)
            .unwrap()
            .rich_text
            .as_mut()
            .unwrap();
        let first_id = first_rich.annotations()[0].id;
        first_rich
            .annotation_mut(first_id)
            .unwrap()
            .set_body("Edited".into());
        let first_rich = destination
            .get(first_item)
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap();
        let second_rich = destination
            .get(second_item)
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap();
        let original = source.items[0].children[index].rich_text.as_ref().unwrap();
        for ((first, second), original) in first_rich
            .annotations()
            .iter()
            .zip(second_rich.annotations())
            .zip(original.annotations())
        {
            assert_ne!(first.id, second.id);
            assert_ne!(first.id, original.id);
            assert_ne!(second.id, original.id);
            assert_eq!(second.range, original.range);
            assert_eq!(second.body, original.body);
            assert_eq!(second.kind, original.kind);
            assert_eq!(second.footnote_number, original.footnote_number);
        }
        assert_eq!(first_rich.annotations()[0].body, "Edited");
    }
    assert_eq!(
        destination.items[0].children[0]
            .rich_text
            .as_ref()
            .unwrap()
            .annotations()[0]
            .body,
        "é\nSecond line"
    );
    assert_eq!(serde_json::to_vec(&source).unwrap(), before_import);
}

#[test]
fn sln_t04_native_attachment_rejects_invalid_anchor_ranges() {
    let mut item = Item::new("Manuscript", Kind::Text);
    document(&mut item);
    let rich = item.rich_text.as_mut().unwrap();
    let existing = rich.clone();
    for range in [1..9, 0..0, 24..29] {
        assert_eq!(
            rich.attach_linked_note(&item.text, note(range, "wrong", AnnotationKind::Comment)),
            None
        );
    }
    assert_eq!(*rich, existing);
    assert_eq!(item.text, MANUSCRIPT);
}
