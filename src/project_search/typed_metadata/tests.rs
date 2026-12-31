use super::*;
use crate::{
    metadata::{Choice, CustomDateDisplay},
    project::{ItemTimestamp, Kind, Project},
    project_search::{SearchField, SearchMatch, SearchOptions, SearchScope, search},
};

const REVIEWED: usize = 0;
const STAGE: usize = 1;
const CLUE: usize = 2;
const DUE: usize = 3;
const FOLLOW_UP: usize = 4;

fn fixture() -> Project {
    let mut project = Project::new("Typed metadata");
    project.items[0].children = ["A", "B", "C", "D", "E", "F"]
        .into_iter()
        .map(|title| Item::new(title, Kind::Text))
        .collect();
    project.metadata.fields = [
        ("Reviewed", FieldKind::Checkbox),
        ("Stage", FieldKind::List),
        ("Clue", FieldKind::Text),
        ("Due", FieldKind::Date),
        ("Follow-up", FieldKind::Date),
    ]
    .into_iter()
    .map(|(name, kind)| FieldDefinition::new(name, kind))
    .collect();
    project
}

fn set(project: &mut Project, row: usize, field: usize, value: FieldValue) {
    assert!(
        project.items[0].children[row]
            .metadata
            .set(&project.metadata.fields[field], Some(value))
    );
}

fn field(project: &Project, index: usize) -> SearchField {
    SearchField::Custom(project.metadata.fields[index].id)
}

fn options(project: &Project, field_index: usize) -> SearchOptions {
    SearchOptions {
        scope: SearchScope::Draft,
        mode: SearchMatch::ExactPhrase,
        field: field(project, field_index),
        ..Default::default()
    }
}

fn titles<'a>(project: &'a Project, query: &str, options: &SearchOptions) -> Vec<&'a str> {
    search(project, query, options.clone())
        .into_iter()
        .map(|item| item.title.as_str())
        .collect()
}

#[test]
fn pstm_t01_checkbox_default_and_explicit_values() {
    let mut project = fixture();
    project.items[0].children.truncate(3);
    set(&mut project, 1, REVIEWED, FieldValue::Checkbox(true));
    set(&mut project, 2, REVIEWED, FieldValue::Checkbox(true));
    set(&mut project, 2, REVIEWED, FieldValue::Checkbox(false));
    let options = options(&project, REVIEWED);

    for (default, positive, negative) in [
        (false, &["B"][..], &["A", "C"][..]),
        (true, &["A", "B"][..], &["C"][..]),
    ] {
        project.metadata.fields[REVIEWED].tick_by_default = default;
        let serialized = serde_json::to_vec(&project).unwrap();
        let (reopened, _) = Project::read_document(serialized.as_slice()).unwrap();
        for query in ["yes", "true", "on", "1"] {
            assert_eq!(titles(&reopened, query, &options), positive, "{query}");
        }
        for query in ["no", "false", "off", "0"] {
            assert_eq!(titles(&reopened, query, &options), negative, "{query}");
        }
    }
}

#[test]
fn pstm_t02_checkbox_case_forms_and_whole_word() {
    let mut project = fixture();
    set(&mut project, 0, REVIEWED, FieldValue::Checkbox(true));
    let mut options = options(&project, REVIEWED);
    for sensitive in [true, false] {
        options.case_sensitive = sensitive;
        for query in ["Yes", "YES", "yes", "yEs"] {
            let expected = if sensitive && query == "yEs" {
                &[][..]
            } else {
                &["A"][..]
            };
            assert_eq!(titles(&project, query, &options), expected, "{query}");
        }
    }
    assert_eq!(titles(&project, "es", &options), ["A"]);
    options.mode = SearchMatch::WholeWords;
    assert!(titles(&project, "es", &options).is_empty());
}

#[test]
fn pstm_t03_list_uses_live_captions_and_tracks_removed_options() {
    let mut project = fixture();
    project.items[0].children.truncate(2);
    let option = Choice::new("Révision");
    let id = option.id;
    project.metadata.fields[STAGE].options.push(option);
    project.metadata.fields[STAGE].none_caption = Some("Unscheduled".into());
    set(&mut project, 0, STAGE, FieldValue::List(id));
    let options = options(&project, STAGE);
    assert_eq!(titles(&project, "Révision", &options), ["A"]);
    assert_eq!(titles(&project, "Unscheduled", &options), ["B"]);
    assert_eq!(titles(&project, "*", &options), ["A"]);
    project.metadata.fields[STAGE].options[0].name = "Ready".into();
    assert!(titles(&project, "Révision", &options).is_empty());
    assert_eq!(titles(&project, "Ready", &options), ["A"]);
    project.metadata.fields[STAGE].options.clear();
    assert_eq!(titles(&project, "Unscheduled", &options), ["A", "B"]);
    assert!(titles(&project, "*", &options).is_empty());
}

#[test]
fn pstm_t04_case_and_diacritics_for_text_and_list() {
    let mut project = fixture();
    set(&mut project, 0, CLUE, FieldValue::Text("Ébauche".into()));
    let option = Choice::new("Ébauche");
    let id = option.id;
    project.metadata.fields[STAGE].options.push(option);
    set(&mut project, 1, STAGE, FieldValue::List(id));

    for (index, expected) in [(CLUE, ["A"]), (STAGE, ["B"])] {
        let mut options = options(&project, index);
        for case in [false, true] {
            options.case_sensitive = case;
            for diacritics in [false, true] {
                options.ignore_diacritics = diacritics;
                let hits = titles(&project, "ebauche", &options);
                assert_eq!(
                    hits,
                    if !case && diacritics {
                        &expected[..]
                    } else {
                        &[][..]
                    }
                );
            }
        }
        assert_eq!(titles(&project, "Ebauche", &options), expected);
        options.case_sensitive = false;
        options.mode = SearchMatch::WholeWords;
        assert_eq!(titles(&project, "Ebauche", &options), expected);
        options.mode = SearchMatch::AllWords;
        assert_eq!(titles(&project, "Ebauche", &options), expected);
        options.mode = SearchMatch::Regex;
        assert!(titles(&project, "^ebauche$", &options).is_empty());
    }
}

#[test]
fn pstm_t05_date_display_preserves_stored_candidates() {
    let mut project = fixture();
    set(
        &mut project,
        0,
        DUE,
        FieldValue::Date("2024-04-17 00:00:00.000".into()),
    );
    set(&mut project, 1, DUE, FieldValue::Date("2024-11-04".into()));
    let mut options = options(&project, DUE);
    for display in [CustomDateDisplay::NamedMonth, CustomDateDisplay::Numeric] {
        project.metadata.fields[DUE].date_display = display;
        for selected in [
            field(&project, DUE),
            SearchField::All,
            SearchField::Title,
            SearchField::Text,
        ] {
            options.select_field(selected, false);
            let searches_metadata = matches!(selected, SearchField::All | SearchField::Custom(_));
            for (query, expected) in [
                ("04", &["A", "B"][..]),
                ("2024-04", &["A"][..]),
                ("00:00:00.000", &["A", "B"][..]),
            ] {
                assert_eq!(
                    titles(&project, query, &options),
                    if searches_metadata { expected } else { &[] }
                );
            }
            assert_eq!(
                titles(&project, "2024/04/17", &options),
                if matches!(selected, SearchField::Custom(_)) {
                    &["A"][..]
                } else {
                    &[][..]
                },
            );
        }
    }
}

#[test]
fn pstm_t06_combines_date_fields_and_ordinary_fallback() {
    let mut project = fixture();
    let recent = (OffsetDateTime::now_utc() - time::Duration::days(2))
        .date()
        .to_string();
    set(&mut project, 0, DUE, FieldValue::Date(recent.clone()));
    set(&mut project, 1, FOLLOW_UP, FieldValue::Date(recent));
    set(&mut project, 2, DUE, FieldValue::Date("2019-03-02".into()));
    set(&mut project, 2, CLUE, FieldValue::Text("7d".into()));
    let mut options = options(&project, DUE);
    assert_eq!(titles(&project, "7d", &options), ["A"]);
    options.select_field(field(&project, FOLLOW_UP), true);
    assert_eq!(titles(&project, "7d", &options), ["A", "B"]);
    options.select_field(field(&project, FOLLOW_UP), true);
    options.select_field(field(&project, CLUE), true);
    assert_eq!(titles(&project, "7d", &options), ["A", "C"]);
    options.select_field(SearchField::All, true);
    assert_eq!(titles(&project, "7d", &options), ["C"]);
}

#[test]
fn pstm_t07_wildcard_uses_typed_population() {
    let mut project = fixture();
    project.metadata.fields[REVIEWED].tick_by_default = true;
    set(&mut project, 1, REVIEWED, FieldValue::Checkbox(false));
    set(&mut project, 2, REVIEWED, FieldValue::Checkbox(true));
    let blank = Choice::new("");
    let id = blank.id;
    project.metadata.fields[STAGE].options.push(blank);
    project.metadata.fields[STAGE].none_caption = Some("Unscheduled".into());
    set(&mut project, 3, STAGE, FieldValue::List(id));
    set(&mut project, 2, CLUE, FieldValue::Text("  ".into()));
    set(&mut project, 4, CLUE, FieldValue::Text(String::new()));
    set(&mut project, 5, DUE, FieldValue::Date("2024-09-25".into()));
    for (index, expected) in [
        (REVIEWED, &["A", "C", "D", "E", "F"][..]),
        (STAGE, &["D"][..]),
        (CLUE, &["C"][..]),
        (DUE, &["F"][..]),
    ] {
        assert_eq!(titles(&project, "*", &options(&project, index)), expected);
    }
    let mut options = options(&project, CLUE);
    options.select_field(field(&project, DUE), true);
    options.select_field(SearchField::All, false);
    assert!(options.additional_fields.is_empty());
    assert_eq!(
        titles(&project, "*", &options),
        ["A", "B", "C", "D", "E", "F"]
    );
}

#[cfg(target_os = "macos")]
#[test]
fn pstm_t08_empty_regex_candidates_and_invalid_expression() {
    let mut project = fixture();
    project.metadata.fields[STAGE].none_caption = Some("Unscheduled".into());
    let item = &project.items[0].children[0];
    for index in [CLUE, DUE, STAGE] {
        let options = SearchOptions {
            mode: SearchMatch::Regex,
            ..options(&project, index)
        };
        let supplied = values(&project.metadata.fields[index], item, false);
        let expected = if index == STAGE { "Unscheduled" } else { "" };
        assert_eq!(supplied, [expected]);
        let pattern = crate::regex_search::Pattern::new("^$", false).unwrap();
        let matches_empty = !pattern
            .matches("", 0..0, crate::regex_search::Bounds::Scoped, "")
            .is_empty();
        let wanted = if index != STAGE && matches_empty {
            &["A", "B", "C", "D", "E", "F"][..]
        } else {
            &[][..]
        };
        eprintln!(
            "{} /^$/ results: {:?}; invalid /[/ results: {:?}",
            project.metadata.fields[index].name,
            titles(&project, "^$", &options),
            titles(&project, "[", &options),
        );
        assert_eq!(titles(&project, "^$", &options), wanted);
        assert!(titles(&project, "[", &options).is_empty());
    }
    project.metadata.fields[STAGE].none_caption = None;
    assert_eq!(
        values(
            &project.metadata.fields[STAGE],
            &project.items[0].children[0],
            false
        ),
        [""]
    );
    let options = SearchOptions {
        mode: SearchMatch::Regex,
        ..options(&project, STAGE)
    };
    assert_eq!(
        titles(&project, "^$", &options),
        titles(
            &project,
            "^$",
            &SearchOptions {
                field: field(&project, CLUE),
                ..options.clone()
            }
        ),
    );
    set(&mut project, 0, CLUE, FieldValue::Text("  raw  ".into()));
    let clue = SearchOptions {
        field: field(&project, CLUE),
        ..options
    };
    assert_eq!(titles(&project, "^  raw  $", &clue), ["A"]);
    assert!(titles(&project, "^raw$", &clue).is_empty());
}

#[test]
fn pstm_t09_calendar_shapes_and_timezone() {
    let mut project = fixture();
    for (row, literal) in ["2024-2-29", "2023-02-29", "note 7d"]
        .into_iter()
        .enumerate()
    {
        set(&mut project, row, CLUE, FieldValue::Text(literal.into()));
    }
    set(&mut project, 0, DUE, FieldValue::Date("2024-02-29".into()));
    set(&mut project, 1, DUE, FieldValue::Date("2023-03-01".into()));
    set(
        &mut project,
        2,
        DUE,
        FieldValue::Date("2024-04-17T23:55:00.000-02:00".into()),
    );
    let mut options = options(&project, DUE);
    for query in ["2024-2-29", "2023-02-29", "note 7d"] {
        assert!(titles(&project, query, &options).is_empty());
    }
    options.select_field(field(&project, CLUE), true);
    for (query, expected) in [
        ("2024-2-29", ["A"]),
        ("2023-02-29", ["B"]),
        ("note 7d", ["C"]),
    ] {
        assert_eq!(titles(&project, query, &options), expected);
    }
    project.metadata.fields[DUE].date_timezone = CustomDateTimezone::Utc;
    options.select_field(field(&project, DUE), false);
    assert_eq!(titles(&project, "2024/04/18", &options), ["C"]);
    assert!(titles(&project, "2024/04/17", &options).is_empty());
    project.metadata.fields[DUE].date_timezone = CustomDateTimezone::Local;
    let local = CalendarMatch::for_timezone(
        &parse_argument("2024/04/18").unwrap(),
        CustomDateTimezone::Local,
        OffsetDateTime::now_utc(),
    );
    let expected = if local.matches_custom_date("2024-04-17T23:55:00.000-02:00") {
        &["C"][..]
    } else {
        &[][..]
    };
    assert_eq!(titles(&project, "2024/04/18", &options), expected);
}

#[test]
fn pstm_t10_native_date_qualifier_and_word_exclusion() {
    let mut project = fixture();
    for (row, timestamp) in ["2014-04-17T23:55:00Z", "2015-04-17T23:55:00Z"]
        .into_iter()
        .enumerate()
    {
        set(&mut project, row, REVIEWED, FieldValue::Checkbox(true));
        project.items[0].children[row].created_at = Some(ItemTimestamp::Imported(timestamp.into()));
    }
    let mut options = options(&project, REVIEWED);
    assert_eq!(titles(&project, "yes cdate:2014", &options), ["A"]);
    set(&mut project, 2, DUE, FieldValue::Date("2024-04-17".into()));
    set(&mut project, 3, DUE, FieldValue::Date("2024-04-17".into()));
    project.items[0].children[2].notes = Some("exclude".into());
    options.select_field(field(&project, DUE), false);
    options.select_field(SearchField::Notes, true);
    options.mode = SearchMatch::AllWords;
    assert_eq!(titles(&project, "2024-04-17", &options), ["C", "D"]);
    assert_eq!(titles(&project, "2024-04-17 -exclude", &options), ["D"]);
}
