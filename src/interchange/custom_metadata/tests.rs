use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    interchange::open_scrivener_with_warnings,
    metadata::custom_date::{self, StoredDate},
    project::Project,
    project_search::{SearchField, SearchMatch, SearchOptions, SearchScope, search},
};

use super::*;

const CLUE: &str = "e2e86d7f-6f5b-4b45-a215-734e19aa0371";
const REVIEWED: &str = "31ad09db-0fc3-44f1-b66f-a2c5636cc3a1";
const FLOATING: &str = "2024-04-17 23:45:00.12345";
const OFFSET: &str = "2024-04-17 23:45:00.12345 -0200";

struct Fixture {
    directory: PathBuf,
    package: PathBuf,
    manifest: PathBuf,
    source_snapshot: BTreeMap<PathBuf, Option<Vec<u8>>>,
}

impl Fixture {
    fn new(version: &str, definitions: &str, values: &[&str], preserved: &str) -> Self {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("scrivener-metadata-{}", Uuid::new_v4()));
        let package = directory.join("Fixture.scriv");
        let manifest = package.join("Fixture.scrivx");
        let data = package.join(if version == "1.5" {
            "Files/Docs"
        } else {
            "Files/Data"
        });
        fs::create_dir_all(&data).unwrap();
        let binder_item = |kind: &str, id: usize, title: &str, payload: &str| {
            let uuid = Uuid::new_v4();
            if kind == "Text" {
                let body = if version == "1.5" {
                    data.join(format!("{id}.rtf"))
                } else {
                    let item = data.join(uuid.to_string().to_uppercase());
                    fs::create_dir(&item).unwrap();
                    item.join("content.rtf")
                };
                fs::write(body, br"{\rtf1\ansi Synthetic source.}").unwrap();
            }
            format!(
                r#"<BinderItem UUID="{uuid}" ID="{id}" Type="{kind}"><Title>{title}</Title>{payload}</BinderItem>"#
            )
        };
        let items: String = values
            .iter()
            .enumerate()
            .map(|(i, value)| {
                let title = char::from(b'A' + u8::try_from(i).unwrap()).to_string();
                binder_item(
                    "Text",
                    10 + i,
                    &title,
                    &format!("<MetaData><CustomMetaData>{value}</CustomMetaData></MetaData>"),
                )
            })
            .collect();
        let binder = [
            binder_item(
                "DraftFolder",
                1,
                "Draft",
                &format!("<Children>{items}</Children>"),
            ),
            binder_item("ResearchFolder", 2, "Research", ""),
            binder_item("TrashFolder", 3, "Trash", ""),
        ]
        .concat();
        fs::write(
            &manifest,
            format!(r#"<ScrivenerProject Version="{version}"><CustomMetaDataSettings>{definitions}</CustomMetaDataSettings>{preserved}<Binder>{binder}</Binder></ScrivenerProject>"#),
        ).unwrap();
        let source_snapshot = snapshot(&package);
        Self {
            directory,
            package,
            manifest,
            source_snapshot,
        }
    }

    fn import(&self, source: &Path) -> Project {
        open_scrivener_with_warnings(source).unwrap().project
    }

    fn reopen(&self, project: &Project) -> Project {
        let output = self
            .directory
            .join(format!("{}.scbr", Uuid::new_v4()));
        project.write(&output).unwrap();
        let reopened = Project::read(&output).unwrap();
        assert_eq!(snapshot(&self.package), self.source_snapshot);
        reopened
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn snapshot(package: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(root: &Path, path: &Path, snapshot: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            if entry.file_type().unwrap().is_dir() {
                snapshot.insert(relative, None);
                walk(root, &path, snapshot);
            } else {
                snapshot.insert(relative, Some(fs::read(&path).unwrap()));
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(package, package, &mut files);
    files
}

fn entry(id: &str, value: &str) -> String {
    format!("<MetaDataItem><FieldID>{id}</FieldID><Value>{value}</Value></MetaDataItem>")
}

fn stored(project: &Project, item: usize, field: usize) -> Option<&FieldValue> {
    project.items[0].children[item]
        .metadata
        .custom
        .get(&project.metadata.fields[field].id)
}

fn hits<'a>(project: &'a Project, field: usize, query: &str) -> Vec<&'a str> {
    search(
        project,
        query,
        SearchOptions {
            field: SearchField::Custom(project.metadata.fields[field].id),
            scope: SearchScope::Draft,
            mode: SearchMatch::ExactPhrase,
            ..Default::default()
        },
    )
    .iter()
    .map(|item| item.title.as_str())
    .collect()
}

const LIST: &str = r#"<MetaDataField ID="2" Type="List"><Title>Stage</Title><ListOptions None="Unscheduled"><Option ID="0">Ready</Option><Option ID="3">Later</Option></ListOptions></MetaDataField>"#;
const DATES: &str = r#"<MetaDataField ID="3" Type="Date"><Title>Floating</Title><DateType>Short+Time</DateType><Absolute>Yes</Absolute></MetaDataField><MetaDataField ID="4" Type="Date"><Title>Instant</Title><DateType>Custom</DateType><DateFormat>yyyy-MM-dd HH:mm</DateFormat></MetaDataField>"#;

#[test]
fn scmi_t01_current_package_and_manifest_native_round_trip() {
    let definitions = format!(
        r#"<MetaDataField ID="{CLUE}" Type="Text"><Title>Clue</Title><Wraps>yEs</Wraps><Align>RIGHT</Align><Color>0.5 0.25 1</Color></MetaDataField><MetaDataField ID="{REVIEWED}" Type="Checkbox"><Title>Reviewed</Title><Default>Yes</Default></MetaDataField>{LIST}{DATES}"#
    );
    let values = [
        entry(CLUE, "Ébauche &amp; notes"),
        entry(REVIEWED, "No"),
        entry("2", "0"),
        entry("3", FLOATING),
        entry("4", OFFSET),
    ]
    .concat();
    let fixture = Fixture::new("2.0", &definitions, &[&values, ""], "");
    let mut previous = None;
    for path in [&fixture.package, &fixture.manifest] {
        let imported = fixture.import(path);
        let reopened = fixture.reopen(&imported);
        if let Some(previous) = previous {
            assert_eq!(reopened.metadata, previous);
        }
        for project in [imported, reopened.clone()] {
            let fields = &project.metadata.fields;
            assert_eq!(
                fields
                    .iter()
                    .map(|field| (field.name.as_str(), field.kind))
                    .collect::<Vec<_>>(),
                [
                    ("Clue", FieldKind::Text),
                    ("Reviewed", FieldKind::Checkbox),
                    ("Stage", FieldKind::List),
                    ("Floating", FieldKind::Date),
                    ("Instant", FieldKind::Date),
                ]
            );
            assert_eq!(fields[0].id, Uuid::parse_str(CLUE).unwrap());
            assert_eq!(
                fields[0].text_display,
                CustomTextDisplay {
                    wraps: true,
                    alignment: CustomTextAlignment::Right,
                    color: Some([128, 64, 255]),
                }
            );
            assert_eq!(
                stored(&project, 0, 0),
                Some(&FieldValue::Text("Ébauche & notes".into()))
            );
            assert_eq!(stored(&project, 0, 1), Some(&FieldValue::Checkbox(false)));
            assert!(fields[1].checked(stored(&project, 1, 1)));
            assert_eq!(
                fields[2].assigned_caption(stored(&project, 0, 2)),
                Some("Ready")
            );
            assert_eq!(fields[2].none_caption.as_deref(), Some("Unscheduled"));
            assert_eq!(
                stored(&project, 0, 3),
                Some(&FieldValue::Date(FLOATING.into()))
            );
            assert_eq!(
                stored(&project, 0, 4),
                Some(&FieldValue::Date(OFFSET.into()))
            );
            assert!((0..5).all(|field| stored(&project, 1, field).is_none()));
            for (field, query, title) in [
                (0, "Ébauche & notes", "A"),
                (1, "no", "A"),
                (1, "yes", "B"),
                (2, "Ready", "A"),
                (2, "Unscheduled", "B"),
                (3, "2024/04/17", "A"),
            ] {
                assert_eq!(hits(&project, field, query), [title]);
            }
        }
        previous = Some(reopened.metadata);
    }
}

#[test]
fn scmi_t02_checkbox_aliases_follow_default_only_when_missing() {
    let definitions = r#"<MetaDataField ID="1" Type="Checkbox"><Title>Reviewed</Title><Default>Yes</Default></MetaDataField><MetaDataField ID="2" Type="Checkbox"><Title>Accepted</Title></MetaDataField>"#;
    let values = ["Yes", "No", "true", "on", "1", "maybe", "yEs"].map(|value| entry("1", value));
    let mut entries = vec![""];
    entries.extend(values.iter().map(String::as_str));
    let fixture = Fixture::new("2.0", definitions, &entries, "");
    let mut project = fixture.import(&fixture.package);
    assert_eq!(stored(&project, 0, 0), None);
    assert_eq!(stored(&project, 2, 0), Some(&FieldValue::Checkbox(false)));
    assert_eq!(stored(&project, 6, 0), Some(&FieldValue::Checkbox(false)));
    assert!(!project.metadata.fields[1].checked(stored(&project, 0, 1)));
    assert_eq!(hits(&project, 0, "yes"), ["A", "B", "D", "E", "F", "H"]);
    assert_eq!(hits(&project, 0, "no"), ["C", "G"]);
    project.metadata.fields[0].tick_by_default = false;
    let reopened = fixture.reopen(&project);
    for query in ["yes", "true", "on", "1"] {
        assert_eq!(hits(&reopened, 0, query), ["B", "D", "E", "F", "H"]);
    }
    for query in ["no", "false", "off", "0"] {
        assert_eq!(hits(&reopened, 0, query), ["A", "C", "G"]);
    }
}

#[test]
fn scmi_t03_list_choices_follow_identity_through_native_edits() {
    let fixture = Fixture::new("2.0", LIST, &[&entry("2", "0"), "", &entry("2", "9")], "");
    let mut project = fixture.import(&fixture.package);
    assert_eq!(hits(&project, 0, "Ready"), ["A"]);
    assert_eq!(hits(&project, 0, "Unscheduled"), ["B", "C"]);
    let field = &mut project.metadata.fields[0];
    let ready = field.options[0].id;
    field.options[0].name = "Queued".into();
    field.options.swap(0, 1);
    project = fixture.reopen(&project);
    assert_eq!(stored(&project, 0, 0), Some(&FieldValue::List(ready)));
    assert_eq!(hits(&project, 0, "Queued"), ["A"]);
    assert!(hits(&project, 0, "Ready").is_empty());
    assert_eq!(hits(&project, 0, "Unscheduled"), ["B", "C"]);
    project.metadata.fields[0]
        .options
        .retain(|option| option.id != ready);
    project = fixture.reopen(&project);
    assert_eq!(hits(&project, 0, "Unscheduled"), ["A", "B", "C"]);
}

#[test]
fn scmi_t04_dates_preserve_wall_clock_and_offset_instant() {
    let values = [entry("3", FLOATING), entry("4", OFFSET)].concat();
    let mixed = [entry("3", OFFSET), entry("4", FLOATING)].concat();
    let fixture = Fixture::new("2.0", DATES, &[&values, &mixed], "");
    for mut project in [
        fixture.import(&fixture.package),
        fixture.reopen(&fixture.import(&fixture.package)),
    ] {
        assert_eq!(
            project.metadata.fields[0].date_settings,
            Some(CustomDateSettings {
                preset: CustomDatePreset::ShortWithTime,
                floating: true,
                format: String::new(),
            })
        );
        assert_eq!(
            project.metadata.fields[1].date_settings,
            Some(CustomDateSettings {
                preset: CustomDatePreset::Custom,
                floating: false,
                format: "yyyy-MM-dd HH:mm".into(),
            })
        );
        assert_eq!(
            stored(&project, 0, 0),
            Some(&FieldValue::Date(FLOATING.into()))
        );
        assert_eq!(
            stored(&project, 0, 1),
            Some(&FieldValue::Date(OFFSET.into()))
        );
        assert_eq!(
            stored(&project, 1, 0),
            Some(&FieldValue::Date(OFFSET.into()))
        );
        assert_eq!(
            stored(&project, 1, 1),
            Some(&FieldValue::Date(FLOATING.into()))
        );
        let Some(StoredDate::Civil(civil)) = custom_date::parse(FLOATING) else {
            panic!("floating date did not parse as civil time");
        };
        let Some(StoredDate::Offset(instant)) = custom_date::parse(OFFSET) else {
            panic!("offset date did not parse as an instant");
        };
        assert_eq!(
            (
                civil.day(),
                civil.hour(),
                civil.minute(),
                civil.nanosecond()
            ),
            (17, 23, 45, 123_450_000)
        );
        let utc = time::UtcOffset::UTC;
        let west = time::UtcOffset::from_hms(-7, 0, 0).unwrap();
        assert_eq!(instant.to_offset(utc).day(), 18);
        assert_eq!(instant.to_offset(west).day(), 17);
        assert_eq!(
            instant.to_offset(utc).unix_timestamp_nanos(),
            instant.to_offset(west).unix_timestamp_nanos()
        );
        assert!(hits(&project, 0, "2024/04/17").contains(&"A"));
        let civil_display = project.metadata.fields[0].formatted_date(FLOATING);
        project.metadata.fields[0].date_timezone = crate::metadata::CustomDateTimezone::Utc;
        assert_eq!(
            project.metadata.fields[0].formatted_date(FLOATING),
            civil_display
        );
        assert_eq!(hits(&project, 0, "2024/04/17"), ["A"]);
        assert_eq!(hits(&project, 0, "2024/04/18"), ["B"]);
        project.metadata.fields[1].date_timezone = crate::metadata::CustomDateTimezone::Utc;
        assert_eq!(hits(&project, 1, "2024/04/18"), ["A"]);
        assert_eq!(hits(&project, 1, "2024/04/17"), ["B"]);
        #[cfg(target_os = "macos")]
        assert_eq!(
            project.metadata.fields[1].formatted_date(OFFSET).as_deref(),
            Some("2024-04-18 01:45")
        );
    }
}

#[test]
fn scmi_t05_incomplete_duplicate_empty_and_orphan_values() {
    let definitions = r#"<MetaDataField ID="1" Type="FutureType">Clue</MetaDataField>"#;
    let repeated = [
        entry("1", "first"),
        "<MetaDataItem><FieldID>1</FieldID></MetaDataItem>".to_owned(),
        entry("1", "last"),
        "<MetaDataItem><Value>no reference</Value></MetaDataItem>".to_owned(),
        entry("42", "orphan"),
    ]
    .concat();
    let fixture = Fixture::new(
        "2.0",
        definitions,
        &[&repeated, &entry("1", ""), &entry("1", "   "), ""],
        "",
    );
    let project = fixture.import(&fixture.package);
    let reopened = fixture.reopen(&project);
    for project in [project, reopened] {
        assert_eq!(project.metadata.fields[0].name, "Clue");
        assert_eq!(project.metadata.fields[0].kind, FieldKind::Text);
        assert_eq!(project.items[0].children[0].metadata.custom.len(), 1);
        assert_eq!(
            stored(&project, 0, 0),
            Some(&FieldValue::Text("last".into()))
        );
        assert_eq!(
            stored(&project, 1, 0),
            Some(&FieldValue::Text(String::new()))
        );
        assert_eq!(
            stored(&project, 2, 0),
            Some(&FieldValue::Text("   ".into()))
        );
        assert_eq!(stored(&project, 3, 0), None);
        assert_eq!(hits(&project, 0, "last"), ["A"]);
        assert!(hits(&project, 0, "first").is_empty());
        assert!(hits(&project, 0, "orphan").is_empty());
    }
}

#[test]
fn scmi_t06_malformed_choices_and_civil_dates_resolve_to_unset() {
    for zero in [true, false] {
        let list = if zero {
            LIST.to_owned()
        } else {
            LIST.replace(r#"<Option ID="0">Ready</Option>"#, "")
        };
        let definitions = format!("{list}{DATES}");
        let negative = entry("2", "-1");
        let malformed = [entry("2", "maybe"), entry("3", "2024-02-30 23:45:00")].concat();
        let fixture = Fixture::new("2.0", &definitions, &[&negative, &malformed], "");
        let project = fixture.import(&fixture.package);
        let reopened = fixture.reopen(&project);
        for project in [project, reopened] {
            assert_eq!(hits(&project, 0, "Unscheduled"), ["A", "B"]);
            assert!(hits(&project, 0, "Ready").is_empty());
            assert!(hits(&project, 1, "2024-02-30").is_empty());
            assert_eq!(stored(&project, 1, 1), None);
        }
    }
}

#[test]
fn scmi_t07_preserved_legacy_checkbox_supplies_original_identity_and_default() {
    const OPAQUE: &str = "probeflag";
    let untyped = format!(r#"<MetaDataField ID="{OPAQUE}">Original</MetaDataField>"#);
    let typed = format!(
        r#"<MetaDataField ID="{OPAQUE}" Type="Checkbox"><Title>Reviewed</Title><Default>YES</Default></MetaDataField>"#
    );
    let preserved = format!(
        "<UserProjectData><Scrivener3><CustomMetaDataSettings>{typed}</CustomMetaDataSettings></Scrivener3></UserProjectData>"
    );
    let val = entry(OPAQUE, "No");
    let control = Fixture::new("2.0", &typed, &[&val, ""], "");
    let fixture = Fixture::new("1.5", &untyped, &[&val, ""], &preserved);
    let imported = fixture.import(&fixture.package);
    let expected = control.import(&control.package).metadata;
    let reopened = fixture.reopen(&imported);
    for project in [imported, reopened] {
        assert_eq!(project.metadata, expected);
        assert_eq!(
            project.metadata.fields[0].scrivener_id.as_deref(),
            Some(OPAQUE)
        );
        assert_eq!(stored(&project, 0, 0), Some(&FieldValue::Checkbox(false)));
        assert_eq!(hits(&project, 0, "no"), ["A"]);
        assert_eq!(hits(&project, 0, "on"), ["B"]);
    }
}

#[test]
fn scmi_t08_detached_manifest_returns_missing_companion_error() {
    let fixture = Fixture::new("2.0", LIST, &[&entry("2", "0")], "");
    let detached = fixture.directory.join("Detached.scrivx");
    fs::copy(&fixture.manifest, &detached).unwrap();
    let Err(error) = open_scrivener_with_warnings(&detached) else {
        panic!("detached manifest imported without companions");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("accompanying Files directory"));
    let project = fixture.import(&fixture.package);
    assert_eq!(hits(&fixture.reopen(&project), 0, "Ready"), ["A"]);
}

#[test]
fn scmi_t01_opaque_field_ids_stay_distinct_and_keep_their_values() {
    const COLLISION: &str = "73637269-766d-6574-0000-000000000007";
    let ids = ["probeflag", "ProbeFlag", "7", "07", COLLISION, CLUE];
    let definitions: String = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            format!(r#"<MetaDataField ID="{id}"><Title>Field {index}</Title></MetaDataField>"#)
        })
        .collect();
    let values: String = ids
        .iter()
        .enumerate()
        .map(|(index, id)| entry(id, &format!("Value {index}")))
        .collect();
    let fixture = Fixture::new("2.0", &definitions, &[&values], "");
    let package = fixture.import(&fixture.package);
    let manifest = fixture.import(&fixture.manifest);
    let reopened = fixture.reopen(&package);
    assert_eq!(package.metadata, manifest.metadata);
    assert_eq!(package.metadata, reopened.metadata);
    let fields = &reopened.metadata.fields;
    assert_eq!(
        fields
            .iter()
            .map(|field| field.id)
            .collect::<HashSet<_>>()
            .len(),
        ids.len()
    );
    assert_eq!(fields[4].id, Uuid::parse_str(COLLISION).unwrap());
    assert_eq!(fields[5].id, Uuid::parse_str(CLUE).unwrap());
    for (index, source) in ids.iter().enumerate() {
        let value = format!("Value {index}");
        assert_eq!(fields[index].scrivener_id.as_deref(), Some(*source));
        assert_eq!(
            stored(&reopened, 0, index),
            Some(&FieldValue::Text(value.clone()))
        );
        assert_eq!(hits(&reopened, index, &value), ["A"]);
    }
}
