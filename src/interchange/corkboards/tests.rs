use super::*;
use crate::{
    group_views::{CARD_SIZE, CardPosition},
    interchange::{import_scrivener, open_scrivener_with_warnings},
};
use std::{fs, path::PathBuf};

const DRAFT: Uuid = Uuid::from_u128(1);
const RESEARCH: Uuid = Uuid::from_u128(2);
const TRASH: Uuid = Uuid::from_u128(3);
const FIRST: Uuid = Uuid::from_u128(4);
const SECOND: Uuid = Uuid::from_u128(5);
const THIRD: Uuid = Uuid::from_u128(6);
const COLLECTION: Uuid = Uuid::from_u128(7);

struct Fixture {
    directory: PathBuf,
    package: PathBuf,
}

impl Fixture {
    fn new(legacy: bool, draft: &str, research: &str, collections: &str) -> Self {
        let directory = std::env::temp_dir().join(format!("scribbler-fci-{}", Uuid::new_v4()));
        let package = directory.join("Fixture.scriv");
        fs::create_dir_all(package.join(if legacy { "Files/Docs" } else { "Files/Data" })).unwrap();
        let (version, marker) = if legacy { ("1.5", "18") } else { ("2.0", "23") };
        fs::write(package.join("Files/version.txt"), marker).unwrap();
        fs::write(
            package.join("Fixture.scrivx"),
            format!(
                r#"<ScrivenerProject Version="{version}"><Binder>
                  <BinderItem UUID="{DRAFT}" ID="1" Type="DraftFolder">
                    <CorkboardAndOutliner>{draft}</CorkboardAndOutliner><Children>
                      <BinderItem UUID="{FIRST}" ID="4" Type="Text"><Title>Same Title</Title></BinderItem>
                      <BinderItem UUID="{SECOND}" ID="5" Type="Text"><Title>Second</Title></BinderItem>
                    </Children>
                  </BinderItem>
                  <BinderItem UUID="{RESEARCH}" ID="2" Type="ResearchFolder">
                    <CorkboardAndOutliner>{research}</CorkboardAndOutliner><Children>
                      <BinderItem UUID="{THIRD}" ID="6" Type="Text"><Title>Same Title</Title></BinderItem>
                    </Children>
                  </BinderItem>
                  <BinderItem UUID="{TRASH}" ID="3" Type="TrashFolder"/>
                </Binder><Collections>{collections}</Collections></ScrivenerProject>"#
            ),
        )
        .unwrap();
        Self { directory, package }
    }

    fn open(&self) -> Project {
        open_scrivener_with_warnings(&self.package).unwrap().project
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn settings(arrangement: &str, records: &str) -> String {
    format!(
        "<CorkboardSettings>{arrangement}<FreeformCorkboardDocuments>{records}</FreeformCorkboardDocuments></CorkboardSettings>"
    )
}

fn modern_position(card: Uuid, attributes: &str) -> String {
    format!("<IndexCardBinderUUID {attributes}>{card}</IndexCardBinderUUID>")
}

fn collection(kind: &str, members: &str, settings: &str) -> String {
    format!(
        r#"<Collection ID="{COLLECTION}" Type="{kind}"><Title>Selected</Title>{members}{settings}</Collection>"#
    )
}

fn assert_position(project: &Project, owner: Uuid, card: Uuid, expected: [f64; 2]) {
    assert_eq!(
        project
            .group_views
            .saved_position(owner, card)
            .unwrap()
            .coordinates(),
        expected
    );
}

#[test]
fn e_fci_01_modern_positions_are_board_local_and_keyed_by_identity() {
    let draft = settings(
        "<Arrangement>Freeform</Arrangement>",
        &format!(
            "{}{}",
            modern_position(SECOND, r#"Position="0.25,0.5""#),
            modern_position(FIRST, r#"Position="1.25,1""#),
        ),
    );
    let research = settings("", &modern_position(THIRD, r#"Position="2,3""#));
    let regular = collection(
        "Arbitrary",
        &format!("<BinderUUIDs>{THIRD}, {FIRST}</BinderUUIDs>"),
        &settings("", &modern_position(FIRST, r#"Position="4,5""#)),
    );
    let fixture = Fixture::new(false, &draft, &research, &regular);
    let source = fixture.open();
    assert_eq!(
        source
            .get(DRAFT)
            .unwrap()
            .children
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        [FIRST, SECOND],
    );
    assert_position(&source, DRAFT, FIRST, [1.25, 1.0]);
    assert_position(&source, DRAFT, SECOND, [0.25, 0.5]);
    assert_position(&source, RESEARCH, THIRD, [2.0, 3.0]);
    assert_position(&source, COLLECTION, FIRST, [4.0, 5.0]);
    let regular = source
        .organization_state
        .as_ref()
        .unwrap()
        .collection(COLLECTION)
        .unwrap();
    assert_eq!(
        regular.kind,
        CollectionKind::Standard {
            items: vec![THIRD, FIRST]
        }
    );

    let mut destination = Project::new("Destination");
    let base = destination.import_project(&source).unwrap();
    let documents = &destination.get(base).unwrap().children;
    let first = documents[0].children[0].id;
    let third = documents[1].children[0].id;
    let copied_collection = &destination
        .organization_state
        .as_ref()
        .unwrap()
        .collections()[0];
    assert_eq!(
        copied_collection.kind,
        CollectionKind::Standard {
            items: vec![third, first]
        }
    );
    assert_position(&destination, documents[0].id, first, [1.25, 1.0]);
    assert_position(&destination, copied_collection.id, first, [4.0, 5.0]);
}

#[test]
fn e_fci_02_legacy_numeric_ids_resolve_to_existing_items() {
    let legacy = settings(
        "<FreeformMode>Yes</FreeformMode>",
        r#"<IndexCardBinderID Position="1.25,2">004</IndexCardBinderID>
           <IndexCardBinderID Position="500,500">999</IndexCardBinderID>"#,
    );
    let regular = collection(
        "Arbitrary",
        "<BinderIDs><BinderID>6</BinderID><BinderID>004</BinderID><BinderID>999</BinderID></BinderIDs>",
        &legacy,
    );
    let fixture = Fixture::new(true, &legacy, "", &regular);
    let project = import_scrivener(&fixture.package).unwrap();
    assert_eq!(fixture.open().group_views, project.group_views);
    assert_eq!(
        project.group_views.arrangement(DRAFT),
        Some(CardArrangement::Freeform)
    );
    assert_position(&project, DRAFT, FIRST, [1.25, 2.0]);
    assert_position(&project, COLLECTION, FIRST, [1.25, 2.0]);
    let regular = project
        .organization_state
        .as_ref()
        .unwrap()
        .collection(COLLECTION)
        .unwrap();
    assert_eq!(
        regular.kind,
        CollectionKind::Standard {
            items: vec![THIRD, FIRST]
        }
    );
    assert_eq!(
        project.group_views.position(DRAFT, SECOND, 1),
        CardPosition::new(196, 0)
    );

    let modern = settings(
        "<Arrangement>Freeform</Arrangement>",
        &modern_position(FIRST, r#"Position="1.25,2""#),
    );
    let modern_project = Fixture::new(false, &modern, "", "").open();
    assert_eq!(
        project.group_views.position(DRAFT, FIRST, 0),
        modern_project.group_views.position(DRAFT, FIRST, 0),
    );
}

#[test]
fn e_fci_03_positions_use_width_on_both_axes() {
    let records = [
        modern_position(FIRST, r#"Position="1.156667,0.033333""#),
        modern_position(SECOND, r#"Position="0.166667,0.123333""#),
        modern_position(THIRD, r#"Position="-1.0,-2.0""#),
    ];
    let draft = settings(
        "<Arrangement>Freeform</Arrangement>",
        &records[..2].concat(),
    );
    let research = settings("", &records[2]);
    let regular = collection(
        "Arbitrary",
        &format!("<BinderUUIDs>{FIRST}, {SECOND}</BinderUUIDs>"),
        &settings(
            "",
            &format!(
                "{}{}",
                modern_position(FIRST, r#"Position="0,0""#),
                modern_position(SECOND, r#"Position="0.125,0.125""#),
            ),
        ),
    );
    let project = Fixture::new(false, &draft, &research, &regular).open();
    let views = &project.group_views;
    for (width, first, second) in [
        (300, CardPosition::new(347, 10), CardPosition::new(50, 37)),
        (150, CardPosition::new(174, 5), CardPosition::new(25, 18)),
    ] {
        assert_eq!(views.position_at_width(DRAFT, FIRST, 0, width), first);
        assert_eq!(views.position_at_width(DRAFT, SECOND, 1, width), second);
        assert_eq!(
            views.position_at_width(RESEARCH, THIRD, 0, width),
            CardPosition::new(0, 0)
        );
        assert_eq!(
            views.position_at_width(COLLECTION, FIRST, 0, width),
            CardPosition::new(0, 0)
        );
    }
    assert_eq!(
        views.position_at_width(COLLECTION, SECOND, 1, 300),
        CardPosition::new(38, 38)
    );
    assert_position(&project, DRAFT, FIRST, [1.156667, 0.033333]);
    assert_position(&project, DRAFT, SECOND, [0.166667, 0.123333]);
    assert_position(&project, COLLECTION, FIRST, [0.0, 0.0]);
}

#[test]
fn e_fci_04_arrangement_precedence() {
    use CardArrangement::{Freeform, LabelLanes, Linear};
    for (explicit, legacy, expected) in [
        (Some("fReEfOrM"), Some("No"), Freeform),
        (Some("lInEaR"), Some("Yes"), Linear),
        (Some("bYtHrEaD"), Some("Yes"), LabelLanes),
        (Some("unrecognized"), Some("Yes"), Linear),
        (Some(""), Some("Yes"), Freeform),
        (None, Some("yEs"), Freeform),
        (None, Some("No"), Linear),
        (None, None, Linear),
    ] {
        let explicit = explicit.map_or_else(String::new, |value| {
            format!("<Arrangement>{value}</Arrangement>")
        });
        let legacy = legacy.map_or_else(String::new, |value| {
            format!("<FreeformMode>{value}</FreeformMode>")
        });
        let settings = settings(
            &format!("{explicit}{legacy}"),
            &modern_position(FIRST, r#"Position="3,3""#),
        );
        let search = collection(
            "SavedSearch",
            r#"<SearchSettings Operator="Exact" Type="Title" CaseSensitive="No" IgnoreDiacritics="No">Same Title</SearchSettings>"#,
            &settings,
        );
        let project = Fixture::new(false, &settings, "", &search).open();
        assert_eq!(project.group_views.arrangement(DRAFT), Some(expected));
        let search = &project.organization_state.as_ref().unwrap().collections()[0];
        assert!(
            matches!(&search.kind, CollectionKind::Search { query, .. } if query == "Same Title")
        );
        assert_eq!(
            search.view.arrangement,
            if expected == LabelLanes {
                LabelLanes
            } else {
                Linear
            }
        );
        assert!(
            project
                .group_views
                .saved_position(search.id, FIRST)
                .is_none()
        );
    }
}

#[test]
fn e_fci_05_project_roundtrip_keeps_arrangements_and_positions() {
    let draft = settings(
        "<Arrangement>Linear</Arrangement>",
        &modern_position(
            FIRST,
            r#"Position="1.156667,0.033333" TimeStamp="2025-01-02 03:04:05 +0000""#,
        ),
    );
    let research = settings(
        "<Arrangement>Freeform</Arrangement>",
        &modern_position(THIRD, r#"Position="2.25,1.25""#),
    );
    let regular = collection(
        "Arbitrary",
        &format!("<BinderUUIDs>{FIRST}</BinderUUIDs>"),
        &settings(
            "<Arrangement>ByThread</Arrangement>",
            &modern_position(FIRST, r#"Position="4,5""#),
        ),
    );
    let fixture = Fixture::new(false, &draft, &research, &regular);
    let mut project = fixture.open();
    let views = &mut project.group_views;
    assert_eq!(views.arrangement(DRAFT), Some(CardArrangement::Linear));
    assert!(views.set_arrangement(DRAFT, CardArrangement::Freeform));
    let original = views.position(DRAFT, FIRST, 0);
    assert!(views.set_arrangement(DRAFT, CardArrangement::Linear));
    // Old integer positions keep their values and remain independent of imported positions.
    assert!(views.move_card(DRAFT, SECOND, CardPosition::new(314, 159)));
    let path = fixture.directory.join("Imported.scbr");
    project.write_new_verified(&path).unwrap();
    drop(project);
    let mut reopened = Project::read(&path).unwrap();
    let views = &mut reopened.group_views;
    assert_eq!(views.arrangement(DRAFT), Some(CardArrangement::Linear));
    assert!(views.set_arrangement(DRAFT, CardArrangement::Freeform));
    assert_eq!(views.position(DRAFT, FIRST, 0), original);
    assert_eq!(
        views.position_at_width(DRAFT, SECOND, 1, CARD_SIZE[0]),
        CardPosition::new(314, 159)
    );
    assert_eq!(
        views.saved_position(DRAFT, FIRST).unwrap().timestamp,
        Some(ItemTimestamp::Imported("2025-01-02 03:04:05 +0000".into()))
    );
    assert_eq!(views.arrangement(RESEARCH), Some(CardArrangement::Freeform));
    let regular = reopened
        .organization_state
        .as_ref()
        .unwrap()
        .collection(COLLECTION)
        .unwrap();
    assert_eq!(regular.view.arrangement, CardArrangement::LabelLanes);
    assert_position(&reopened, DRAFT, FIRST, [1.156667, 0.033333]);
    assert_position(&reopened, RESEARCH, THIRD, [2.25, 1.25]);
    assert_position(&reopened, COLLECTION, FIRST, [4.0, 5.0]);
}

#[test]
fn e_fci_06_duplicate_and_malformed_records_are_isolated() {
    let valid = modern_position(
        FIRST,
        r#"Position="4,5" TimeStamp="2025-01-02 03:04:05 +0000""#,
    );
    let unaffected = settings("", &modern_position(THIRD, r#"Position="1,2""#));
    let nonchild = modern_position(THIRD, r#"Position="1000,1000""#);
    for (last, expected) in [
        (r#"Position="3,2""#, Some([3.0, 2.0])),
        (r#"Position="3,2" TimeStamp="invalid""#, Some([3.0, 2.0])),
        ("", None),
        (r#"Position="1,2,3""#, Some([0.0, 0.0])),
        (r#"Position="1,""#, None),
        (r#"Position="NaN,2""#, None),
        (r#"Position="10000000000000,0""#, None),
    ] {
        let draft = settings(
            "",
            &format!("{valid}{nonchild}{}", modern_position(FIRST, last)),
        );
        let project = Fixture::new(false, &draft, &unaffected, "").open();
        let views = &project.group_views;
        let saved = views.saved_position(DRAFT, FIRST);
        assert_eq!(saved.map(SavedCardPosition::coordinates), expected);
        if let Some(saved) = saved {
            assert!(saved.timestamp.is_none());
        } else {
            assert_eq!(views.position(DRAFT, FIRST, 0), CardPosition::new(0, 0));
        }
        assert_eq!(views.position(DRAFT, SECOND, 1), CardPosition::new(196, 0));
        assert!(views.saved_position(DRAFT, THIRD).is_none());
        assert_position(&project, RESEARCH, THIRD, [1.0, 2.0]);
        assert_eq!(project.get(FIRST).unwrap().title, "Same Title");
    }
}
