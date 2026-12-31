use super::*;
use crate::{
    project::{ItemTimestamp, Kind, Project},
    project_search::{
        SearchField, SearchMatch, SearchOptions, SearchQuery, SearchScope, search_results_for_query,
    },
};
use time::macros::datetime;

fn timestamp(value: &str) -> ItemTimestamp {
    ItemTimestamp::Imported(value.into())
}

#[cfg(target_os = "macos")]
fn calendar(zone: &str) -> Calendar {
    use objc2_foundation::{NSCalendar, NSString, NSTimeZone, ns_string};

    let calendar = NSCalendar::calendarWithIdentifier(ns_string!("gregorian")).unwrap();
    calendar.setTimeZone(&NSTimeZone::timeZoneWithName(&NSString::from_str(zone)).unwrap());
    Calendar(calendar)
}

#[cfg(not(target_os = "macos"))]
fn calendar(zone: &str) -> Calendar {
    assert_eq!(zone, "UTC");
    Calendar
}

fn options() -> SearchOptions {
    SearchOptions {
        scope: SearchScope::Draft,
        field: SearchField::Text,
        mode: SearchMatch::Exact,
        ..Default::default()
    }
}

fn results(
    project: &Project,
    query: &str,
    options: SearchOptions,
    now: OffsetDateTime,
    zone: &str,
) -> Vec<String> {
    let persisted = serde_json::to_vec(project).unwrap();
    let (project, _) = Project::read_document(persisted.as_slice()).unwrap();
    let (text, date) = split(query).map_or((query, None), |(text, date)| {
        (text, Some(date.prepare_with(calendar(zone), now)))
    });
    let query = SearchQuery::with_date(text, date, options.clone()).unwrap();
    search_results_for_query(&project, &query, &[])
        .into_iter()
        .map(|result| result.item.title.clone())
        .collect()
}

fn titles(project: &Project, query: &str, options: SearchOptions) -> Vec<String> {
    results(
        project,
        query,
        options.clone(),
        datetime!(2024-03-15 21:00 UTC),
        "UTC",
    )
}

fn item(title: &str, created: &str) -> Item {
    let mut item = Item::new(title, Kind::Text);
    item.created_at = Some(timestamp(created));
    item.modified_at.clone_from(&item.created_at);
    item
}

fn fixture() -> Project {
    let mut project = Project::new("Date qualifiers");
    project.items[0].children = [
        ("A", "2024-02-28T23:59:59Z"),
        ("B", "2024-02-29T00:00:00Z"),
        ("C", "2024-02-29T23:59:59Z"),
        ("D", "2024-03-01T00:00:00Z"),
        ("E", "2023-12-31T00:00:00Z"),
        ("F", "2025-01-01T00:00:00Z"),
    ]
    .into_iter()
    .map(|(title, stamp)| item(title, stamp))
    .collect();
    project
}

#[test]
fn psdq_t01_creation_year_and_day() {
    let project = fixture();
    assert_eq!(
        titles(&project, "cdate:2024", options()),
        ["A", "B", "C", "D"]
    );
    for query in ["cdate:2024-02-29", "CDATE:2024/02/29", "cdate:2024/02-29"] {
        assert_eq!(titles(&project, query, options()), ["B", "C"], "{query}");
    }
}

#[test]
fn psdq_t02_absolute_boundaries() {
    let project = fixture();
    for (query, expected) in [
        ("cdate:>2024-02-29", &["B", "C", "D", "F"][..]),
        ("cdate:<2024-02-29", &["A", "E"][..]),
        ("cdate:>2024", &["A", "B", "C", "D", "F"][..]),
        ("cdate:<2024", &["E"][..]),
        ("cdate:> 2024", &["A", "B", "C", "D", "F"][..]),
    ] {
        assert_eq!(titles(&project, query, options()), expected, "{query}");
    }
}

#[test]
fn psdq_t03_modification_and_text_fields() {
    let mut project = fixture();
    let items = &mut project.items[0].children;
    items.truncate(3);
    items[0].modified_at = Some(timestamp("2024-02-29T00:00:00Z"));
    items[1].modified_at = Some(timestamp("2024-03-01T00:00:00Z"));
    items[0].text = "Orchard".into();
    items[1].text = "Orchard".into();
    items[2].notes = Some("Orchard".into());
    assert_eq!(titles(&project, "mdate:2024-02-29", options()), ["A", "C"]);
    assert_eq!(
        titles(&project, "Orchard \n mdate:2024-02-29", options()),
        ["A"]
    );
    assert_eq!(
        titles(&project, "Orchard cdate:2024-02-29", options()),
        ["B"]
    );
    assert_eq!(
        titles(
            &project,
            "Orchard mdate:2024-02-29",
            SearchOptions {
                field: SearchField::Notes,
                ..options()
            }
        ),
        ["C"]
    );
}

fn relative_fixture(threshold: OffsetDateTime) -> Project {
    let mut project = Project::new("Relative boundary");
    project.items[0].children = [
        ("Before", threshold - time::Duration::SECOND),
        ("At", threshold),
        ("After", threshold + time::Duration::SECOND),
        ("Future", datetime!(2100-01-01 00:00 UTC)),
    ]
    .map(|(title, instant)| {
        let mut item = Item::new(title, Kind::Text);
        item.modified_at = Some(ItemTimestamp::UnixSeconds(
            instant.unix_timestamp().try_into().unwrap(),
        ));
        item
    })
    .into();
    project
}

#[test]
fn psdq_t04_relative_day_month_year_boundaries() {
    for (argument, threshold) in [
        ("0d", datetime!(2024-03-15 00:00 UTC)),
        ("7d", datetime!(2024-03-08 00:00 UTC)),
        ("6m", datetime!(2023-09-15 00:00 UTC)),
        ("2y", datetime!(2022-03-15 00:00 UTC)),
    ] {
        let project = relative_fixture(threshold);
        for unit_case in [argument.to_owned(), argument.to_ascii_uppercase()] {
            for (prefix, expected) in [
                ("", &["At", "After", "Future"][..]),
                (">", &["At", "After", "Future"][..]),
                ("<", &["Before"][..]),
                (" ", &["At", "After", "Future"][..]),
                (">\t", &["At", "After", "Future"][..]),
            ] {
                let query = format!("mdate:{prefix}{unit_case}");
                assert_eq!(titles(&project, &query, options()), expected, "{query}");
            }
        }
    }
}

#[test]
fn psdq_t05_week_forms_follow_static_prediction() {
    let mut project = relative_fixture(datetime!(2024-03-08 00:00 UTC));
    project.items[0].children.truncate(3);
    assert_eq!(titles(&project, "mdate:7d", options()), ["At", "After"]);
    for query in ["mdate:1w", "mdate:>1W", "mdate:<1w"] {
        assert!(split(query).is_some(), "{query}");
        assert!(titles(&project, query, options()).is_empty(), "{query}");
        assert_eq!(
            titles(
                &project,
                query,
                SearchOptions {
                    invert_results: true,
                    ..options()
                }
            ),
            ["Before", "At", "After"],
            "{query}"
        );
    }
}

#[test]
fn psdq_t06_invalid_arguments_use_original_ordinary_matching() {
    let queries = [
        "cdate:",
        "cdate:024",
        "mdate:2024-2-29",
        "mdate:-2d",
        "cdate:7q",
        "cdate:2024 Orchard",
        "cdate:2024 ",
        "cdate:2024 cdate:2025",
        "mdate:>  7d",
    ];
    let mut project = Project::new("Ordinary witnesses");
    project.items[0].children = queries
        .iter()
        .enumerate()
        .map(|(i, query)| {
            let mut item = item(&i.to_string(), "2024-02-29T00:00:00Z");
            item.text = (*query).into();
            item
        })
        .collect();
    for (i, query) in queries.into_iter().enumerate() {
        assert!(split(query).is_none(), "{query}");
        assert_eq!(
            titles(&project, query, options()),
            [i.to_string()],
            "{query}"
        );
    }
    assert_eq!(titles(&project, "cdate:2024\n", options()), ["6"]);
}

#[test]
fn psdq_t07_precedence_and_inversion_within_scope() {
    let mut project = Project::new("Scope");
    for root in &mut project.items {
        root.children.clear();
    }
    for (index, title, body, created, modified) in [
        (
            0,
            "Embedded",
            "Orchard",
            "2024-02-29T00:00:00Z",
            "2024-02-29T00:00:00Z",
        ),
        (
            0,
            "Wrong year",
            "Orchard",
            "2025-02-28T00:00:00Z",
            "2025-02-28T00:00:00Z",
        ),
        (
            0,
            "Modified",
            "cdate:2024",
            "2023-02-28T00:00:00Z",
            "2025-02-28T00:00:00Z",
        ),
        (
            0,
            "Wrong modification",
            "cdate:2024",
            "2024-02-29T00:00:00Z",
            "2024-02-29T00:00:00Z",
        ),
        (
            0,
            "Literal",
            "mdate:2025 cdate:2024",
            "2024-02-29T00:00:00Z",
            "2024-02-29T00:00:00Z",
        ),
        (
            1,
            "Outside draft",
            "Orchard",
            "2024-02-29T00:00:00Z",
            "2024-02-29T00:00:00Z",
        ),
        (
            1,
            "Outside matching modification",
            "cdate:2024",
            "2024-02-29T00:00:00Z",
            "2025-02-28T00:00:00Z",
        ),
        (
            1,
            "Outside nonmatching",
            "Quiet",
            "2024-02-29T00:00:00Z",
            "2024-02-29T00:00:00Z",
        ),
    ] {
        let mut item = item(title, created);
        item.text = body.into();
        item.modified_at = Some(timestamp(modified));
        project.items[index].children.push(item);
    }
    let embedded = "Orchardcdate:2024";
    let precedence = "cdate:2024 mdate:2025";
    let all_project = SearchOptions {
        scope: SearchScope::Project,
        ..options()
    };
    assert_eq!(
        titles(&project, embedded, all_project.clone()),
        ["Embedded", "Outside draft"]
    );
    assert_eq!(
        titles(&project, precedence, all_project.clone()),
        ["Modified", "Outside matching modification"]
    );
    assert_eq!(
        titles(&project, "mdate:2025 cdate:2024", all_project.clone()),
        ["Literal"]
    );
    let draft = options();
    assert_eq!(titles(&project, embedded, draft.clone()), ["Embedded"]);
    assert_eq!(titles(&project, precedence, draft.clone()), ["Modified"]);
    let invert = SearchOptions {
        invert_results: true,
        ..draft.clone()
    };
    assert_eq!(
        titles(&project, embedded, invert.clone()),
        ["Wrong year", "Modified", "Wrong modification", "Literal"]
    );
    assert_eq!(
        titles(&project, precedence, invert.clone()),
        ["Embedded", "Wrong year", "Wrong modification", "Literal"]
    );
}

#[test]
fn psdq_t09_civil_date_and_timezone_boundaries() {
    let mut project = fixture();
    project.items[0]
        .children
        .push(item("UTC crossover", "2024-03-01T00:30:00Z"));
    project.items[0]
        .children
        .push(item("Normalized", "2023-03-01T00:00:00Z"));
    for query in ["cdate:2023-02-29", "cdate:>2023-02-29", "cdate:<2024-13-01"] {
        assert!(titles(&project, query, options()).is_empty(), "{query}");
    }
    assert_eq!(
        titles(&project, "cdate:> 2024-02-29", options()),
        ["B", "C", "D", "F", "UTC crossover"]
    );
    assert_eq!(
        titles(&project, "cdate:2024-03-01", options()),
        ["D", "UTC crossover"]
    );
    #[cfg(target_os = "macos")]
    {
        let denver = |project: &Project, query: &str, now| {
            results(project, query, options(), now, "America/Denver")
        };
        let now = datetime!(2024-03-15 21:00 UTC);
        assert_eq!(
            denver(&project, "cdate:2024-02-29", now),
            ["C", "D", "UTC crossover"]
        );
        assert!(denver(&project, "cdate:2024-03-01", now).is_empty());
        for (query, now, threshold) in [
            (
                "mdate:1d",
                datetime!(2024-03-11 15:00 UTC),
                datetime!(2024-03-10 07:00 UTC),
            ),
            (
                "mdate:1m",
                datetime!(2024-03-31 15:00 UTC),
                datetime!(2024-02-29 07:00 UTC),
            ),
        ] {
            let mut project = relative_fixture(threshold);
            project.items[0].children.truncate(3);
            assert_eq!(denver(&project, query, now), ["At", "After"], "{query}");
        }
    }
}
