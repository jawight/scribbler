use super::super::*;
use crate::{
    metadata::{Choice, FieldDefinition, FieldKind, FieldValue},
    project::ItemTimestamp,
    rich_text::{AnnotationKind, FormatChange, RichText},
};

fn fixture(titles: &[&str]) -> (Project, Vec<Uuid>) {
    let mut project = Project::new("Duplicates");
    project.items[0].children = titles
        .iter()
        .map(|title| Item::new(*title, Kind::Text))
        .collect();
    let ids = project.items[0]
        .children
        .iter()
        .map(|item| item.id)
        .collect();
    (project, ids)
}

fn duplicates(field: SearchField) -> SearchOptions {
    SearchOptions {
        field,
        find_duplicates: true,
        ..Default::default()
    }
}

fn results(project: &Project, query: &str, options: SearchOptions) -> Vec<Uuid> {
    search(project, query, options.clone())
        .into_iter()
        .map(|item| item.id)
        .collect()
}

#[test]
fn psfd_t01_group_in_binder_order_and_respect_scope() {
    let (mut project, ids) = fixture(&["Comet", "Orbit", "Unique", "Comet", "Orbit"]);
    let outside = project.items[0].children.remove(3);
    project.items[1].children.push(outside);
    let options = duplicates(SearchField::Title);
    let ordinary = SearchOptions {
        find_duplicates: false,
        ..options.clone()
    };
    assert_eq!(
        results(&project, "*", options.clone()),
        [ids[0], ids[3], ids[1], ids[4]]
    );
    assert_eq!(
        results(&project, "*", ordinary.clone()),
        [ids[0], ids[1], ids[2], ids[4], project.items[1].id, ids[3]]
    );
    assert_eq!(
        results(
            &project,
            "*",
            SearchOptions {
                scope: SearchScope::Draft,
                ..options.clone()
            }
        ),
        [ids[1], ids[4]]
    );
}

#[test]
fn psfd_t02_use_displayed_label_and_filter_ordinary_hits_first() {
    let (mut project, ids) = fixture(&["First", "Second"]);
    let label = Choice::new("Ideas");
    for (index, item) in project.items[0].children.iter_mut().enumerate() {
        item.metadata.label = Some(label.id);
        item.text = format!("body {index}");
    }
    project.metadata.labels.push(label);
    let options = duplicates(SearchField::Label);
    assert_eq!(results(&project, "*", options.clone()), ids);
    assert!(
        search_with_selection(
            &project,
            "Ideas",
            SearchOptions {
                selected_only: true,
                ..options.clone()
            },
            &ids[..1]
        )
        .is_empty()
    );
}

#[test]
fn psfd_t03_compare_case_without_folding_diacritics() {
    let (project, ids) = fixture(&["Comet", "comet", "Comét"]);
    for ignore_diacritics in [false, true] {
        let insensitive = SearchOptions {
            ignore_diacritics,
            ..duplicates(SearchField::Title)
        };
        assert_eq!(results(&project, "*", insensitive.clone()), ids[..2]);
        assert!(
            results(
                &project,
                "*",
                SearchOptions {
                    case_sensitive: true,
                    ..insensitive.clone()
                }
            )
            .is_empty()
        );
    }
}

#[test]
fn psfd_t04_ignore_manuscript_formatting_and_compare_comments_separately() {
    let (mut project, ids) = fixture(&["First", "Second"]);
    for item in &mut project.items[0].children {
        item.text = "same text".into();
    }
    let options = duplicates(SearchField::Text);
    assert_eq!(results(&project, "*", options.clone()), ids);

    let item = &mut project.items[0].children[0];
    let rich = item.rich_text.get_or_insert_with(RichText::default);
    assert!(rich.apply(&item.text, 0..4, FormatChange::Bold(true)));
    assert_eq!(results(&project, "*", options.clone()), ids);

    let item = &mut project.items[0].children[0];
    item.rich_text
        .as_mut()
        .unwrap()
        .add_annotation(
            &item.text,
            0..4,
            AnnotationKind::Comment,
            "distinct comment",
        )
        .unwrap();
    assert!(results(&project, "*", options.clone()).is_empty());
}

#[test]
fn psfd_t05_trim_spaces_in_manuscript_notes_and_synopsis_only() {
    let (mut project, ids) = fixture(&[" Comet", "Comet"]);
    for (item, value) in project.items[0]
        .children
        .iter_mut()
        .zip([" \tComet\u{00a0}", "Comet"])
    {
        item.text = value.into();
        item.notes = Some(value.into());
        item.synopsis = Some(value.into());
    }
    for field in [SearchField::Text, SearchField::Notes, SearchField::Synopsis] {
        assert_eq!(results(&project, "*", duplicates(field)), ids);
    }
    assert!(results(&project, "*", duplicates(SearchField::Title)).is_empty());
    project.items[0].children[0].text = "Comet\n".into();
    assert!(results(&project, "*", duplicates(SearchField::Text)).is_empty());
}

#[test]
fn psfd_t06_compare_keyword_names_regardless_of_insertion_order() {
    let (mut project, ids) = fixture(&["First", "Second"]);
    let organization = project
        .organization_state
        .get_or_insert_with(Default::default);
    let planet = organization.create_keyword("planet");
    let star = organization.create_keyword("star");
    let moon = organization.create_keyword("moon");
    for (item, words) in ids.iter().zip([[planet, star], [star, planet]]) {
        for keyword in words {
            organization.assign_keyword(*item, keyword).unwrap();
        }
    }
    let options = duplicates(SearchField::Keywords);
    assert_eq!(results(&project, "*", options.clone()), ids);

    let organization = project.organization_state.as_mut().unwrap();
    assert!(organization.unassign_keyword(ids[1], star));
    organization.assign_keyword(ids[1], moon).unwrap();
    assert!(results(&project, "*", options.clone()).is_empty());
}

#[test]
fn psfd_t07_first_item_controls_required_populated_fields() {
    let (mut project, ids) = fixture(&["Comet", "Comet", "Comet"]);
    let options = SearchOptions {
        scope: SearchScope::Draft,
        ..duplicates(SearchField::TitleAndNotes)
    };
    for (item, notes) in
        project.items[0]
            .children
            .iter_mut()
            .zip([None, Some("east"), Some("west")])
    {
        item.notes = notes.map(str::to_owned);
    }
    assert_eq!(
        results(
            &project,
            "*",
            SearchOptions {
                find_duplicates: false,
                ..options.clone()
            }
        ),
        ids
    );
    assert_eq!(results(&project, "*", options.clone()), ids);
    project.items[0].children.swap(0, 1);
    assert_eq!(results(&project, "*", options.clone()), [ids[0], ids[2]]);
    project.items[0].children[1].notes = Some("east".into());
    assert_eq!(results(&project, "*", options.clone()), [ids[1], ids[0]]);
}

#[test]
fn psfd_t08_blank_synopses_do_not_group() {
    let (mut project, ids) = fixture(&["Missing", "Empty", "First", "Second"]);
    for (item, synopsis) in
        project.items[0]
            .children
            .iter_mut()
            .zip([None, Some(""), Some("same"), Some("same")])
    {
        item.synopsis = synopsis.map(str::to_owned);
    }
    let options = duplicates(SearchField::Synopsis);
    let ordinary = SearchOptions {
        find_duplicates: false,
        ..options.clone()
    };
    assert_eq!(results(&project, "*", ordinary.clone()), ids[2..]);
    assert_eq!(results(&project, "*", options.clone()), ids[2..]);
}

#[test]
fn psfd_t10_sort_grouped_results_and_handle_empty_or_invalid_queries() {
    let (mut project, ids) = fixture(&["Orbit", "Comet", "Unique", "Orbit", "Comet"]);
    for (item, date) in project.items[0].children.iter_mut().zip([4, 3, 0, 2, 1]) {
        item.created_at = Some(ItemTimestamp::UnixSeconds(date));
    }
    let options = duplicates(SearchField::Title);
    let grouped = search_results(&project, "*", options.clone(), &[]);
    assert_eq!(
        grouped
            .iter()
            .map(|result| result.item.id)
            .collect::<Vec<_>>(),
        [ids[0], ids[3], ids[1], ids[4]]
    );
    assert_eq!(
        grouped
            .iter()
            .map(|result| result.group)
            .collect::<Vec<_>>(),
        [Some(0), Some(0), Some(1), Some(1)]
    );
    for (order, expected) in [
        (
            SearchOrder::TitleAscending,
            [ids[1], ids[4], ids[0], ids[3]],
        ),
        (
            SearchOrder::DateCreatedAscending,
            [ids[4], ids[3], ids[1], ids[0]],
        ),
    ] {
        let results = search_results(&project, "*", SearchOptions { order, ..options.clone() }, &[]);
        assert_eq!(
            results
                .iter()
                .map(|result| result.item.id)
                .collect::<Vec<_>>(),
            expected
        );
        assert!(results.iter().all(|result| result.group.is_none()));
    }
    assert!(results(&project, "", options.clone()).is_empty());
    assert!(results(&project, "Unique", options.clone()).is_empty());
    let regex = SearchOptions {
        mode: SearchMatch::Regex,
        ..options.clone()
    };
    assert!(results(&project, "(", regex.clone()).is_empty());
    assert_eq!(
        results(&project, "*", regex.clone()),
        [ids[0], ids[3], ids[1], ids[4]]
    );
}

#[test]
fn psfd_all_uses_effective_section_and_configured_custom_values() {
    let (mut project, ids) = fixture(&["Comet", "Comet"]);
    let field = FieldDefinition::new("Phase", FieldKind::Text);
    let section = Choice::new("Appendix");
    for item in &mut project.items[0].children {
        item.metadata
            .set(&field, Some(FieldValue::Text("Transit".into())));
    }
    project.metadata.sections.push(section.clone());
    project.metadata.fields.push(field.clone());

    let options = duplicates(SearchField::All);
    assert_eq!(results(&project, "Transit", options.clone()), ids);
    project.items[0].children[0].metadata.section = Some(section.id);
    assert!(results(&project, "*", options.clone()).is_empty());

    let item = &mut project.items[0].children[1];
    item.metadata.section = Some(section.id);
    item.metadata
        .set(&field, Some(FieldValue::Text("Occultation".into())));
    assert!(results(&project, "*", options.clone()).is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn psfd_regex_escaped_wildcard_matches_literal_asterisk() {
    let (project, ids) = fixture(&["*", "*", "**", "**", "Other", "Other"]);
    let options = SearchOptions {
        mode: SearchMatch::Regex,
        ..duplicates(SearchField::Title)
    };
    assert_eq!(results(&project, r"\*", options.clone()), ids[..4]);
}
