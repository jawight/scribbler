use super::*;
use crate::rich_text::RichText;

const TEXT: SearchOptions = SearchOptions {
    additional_fields: Vec::new(),
    custom_toggle_from_all: false,
    scope: SearchScope::Project,
    field: SearchField::Text,
    mode: SearchMatch::Contains,
    order: SearchOrder::Binder,
    case_sensitive: false,
    ignore_diacritics: false,
    exclude_trash: false,
    exclude_templates: false,
    compile_mode: SearchCompileMode::Both,
    selected_only: false,
    find_duplicates: false,
    invert_results: false,
};

fn add_table(item: &mut Item, rows: &[&[&str]]) -> Uuid {
    let rich = item.rich_text.get_or_insert_with(RichText::default);
    let id = rich
        .insert_table_at(&item.text, item.text.len(), rows.len(), rows[0].len())
        .unwrap();
    let table = rich.table_mut(id).unwrap();
    for (row, cells) in rows.iter().enumerate() {
        for (column, label) in cells.iter().enumerate() {
            assert!(table.set_cell(row, column, *label));
        }
    }
    id
}

fn titles<'a>(project: &'a Project, query: &str, options: SearchOptions) -> Vec<&'a str> {
    search(project, query, options.clone())
        .into_iter()
        .map(|item| item.title.as_str())
        .collect()
}

#[test]
fn finds_cell_text_only_in_text_inclusive_fields() {
    let mut project = Project::new("Fixture");
    let mut witness = Item::new("Table Witness", Kind::Text);
    witness.text = "Prose control".into();
    witness.synopsis = Some("Synopsis control".into());
    witness.notes = Some("Notes control".into());
    add_table(&mut witness, &[&["Cedar Quartz 17"]]);
    let id = witness.id;
    project.items[0].children.push(witness);

    for field in [
        SearchField::Text,
        SearchField::TitleAndText,
        SearchField::TitleSynopsisAndText,
        SearchField::All,
    ] {
        let results = search(&project, "Quartz 17", SearchOptions { field, ..TEXT });
        assert_eq!(results.len(), 1, "{field:?}");
        assert_eq!(results[0].id, id);
        assert_eq!(ancestor_path(&project, id), Some(vec![project.items[0].id]));
    }
    for field in [
        SearchField::Title,
        SearchField::Synopsis,
        SearchField::Notes,
    ] {
        assert!(search(&project, "Quartz 17", SearchOptions { field, ..TEXT }).is_empty());
    }
}

#[test]
fn applies_the_prose_matching_modes_to_cell_text() {
    let mut table = Item::new("Table Witness", Kind::Text);
    add_table(&mut table, &[&["Café-Larch"]]);
    let mut prose = Item::new("Prose Witness", Kind::Text);
    prose.text = "Café-Larch".into();
    let mut partial = Item::new("Partial Witness", Kind::Text);
    add_table(&mut partial, &[&["Larchwood"]]);

    for (mode, query, case_sensitive, ignore_diacritics, expected) in [
        (SearchMatch::Contains, "Café-Larch", true, false, true),
        (SearchMatch::Contains, "CAFÉ-LARCH", true, false, false),
        (SearchMatch::Contains, "CAFÉ-LARCH", false, false, true),
        (SearchMatch::WholeWords, "Café-Larch", true, false, true),
        (SearchMatch::Exact, "Café-Larch", true, false, true),
        #[cfg(target_os = "macos")]
        (SearchMatch::Regex, r"Caf\p{L}-Larch", true, false, true),
        #[cfg(target_os = "macos")]
        (SearchMatch::Regex, "cafe-larch", false, false, false),
        #[cfg(target_os = "macos")]
        (SearchMatch::Regex, "cafe-larch", false, true, false),
        #[cfg(target_os = "macos")]
        (SearchMatch::Regex, "(", false, false, false),
    ] {
        let options = SearchOptions {
            mode,
            case_sensitive,
            ignore_diacritics,
            ..TEXT
        };
        assert_eq!(matches(&table, query, options.clone()), expected, "{query}");
        assert_eq!(matches(&prose, query, options.clone()), expected, "{query}");
    }
    assert!(!matches(
        &partial,
        "Larch",
        SearchOptions {
            mode: SearchMatch::WholeWords,
            ..TEXT
        },
    ));
}

#[test]
fn deduplicates_items_and_keeps_scope_compile_selection_and_order() {
    let mut project = Project::new("Fixture");
    let mut parent = Item::new("Zeta Witness", Kind::Text);
    parent.text = "Quartz 17".into();
    add_table(&mut parent, &[&["Quartz 17", "Quartz 17"]]);
    let mut nested = Item::new("Alpha Witness", Kind::Text);
    add_table(&mut nested, &[&["Quartz 17"]]);
    parent.children.push(nested);
    let parent_id = parent.id;
    project.items[0].children.push(parent);

    for (index, title, included) in [
        (0, "Excluded Witness", false),
        (1, "Research Witness", true),
        (2, "Trash Witness", true),
    ] {
        let mut item = Item::new(title, Kind::Text);
        item.included = included;
        add_table(&mut item, &[&["Quartz 17"]]);
        project.items[index].children.push(item);
    }
    let token = "Quartz 17";
    assert_eq!(
        titles(&project, token, TEXT),
        [
            "Zeta Witness",
            "Alpha Witness",
            "Excluded Witness",
            "Research Witness",
            "Trash Witness",
        ]
    );
    let options = SearchOptions {
        scope: SearchScope::Draft,
        compile_mode: SearchCompileMode::Included,
        ..TEXT
    };
    for (order, expected) in [
        (SearchOrder::Binder, ["Zeta Witness", "Alpha Witness"]),
        (
            SearchOrder::TitleAscending,
            ["Alpha Witness", "Zeta Witness"],
        ),
        (
            SearchOrder::TitleDescending,
            ["Zeta Witness", "Alpha Witness"],
        ),
    ] {
        assert_eq!(
            titles(&project, token, SearchOptions { order, ..options.clone() }),
            expected
        );
    }
    let results = search_with_selection(
        &project,
        token,
        SearchOptions {
            selected_only: true,
            ..TEXT
        },
        &[parent_id],
    );
    assert_eq!(
        results
            .into_iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>(),
        ["Zeta Witness", "Alpha Witness"]
    );

    let trash = SearchOptions {
        scope: SearchScope::Trash,
        ..TEXT
    };
    assert_eq!(titles(&project, token, trash.clone()), ["Trash Witness"]);
    assert!(
        titles(
            &project,
            token,
            SearchOptions {
                exclude_trash: true,
                ..trash.clone()
            }
        )
        .is_empty()
    );
}

#[test]
fn refresh_follows_edits_and_removal() {
    let mut project = Project::new("Fixture");
    let mut witness = Item::new("Title Witness", Kind::Text);
    witness.text = "Prose control".into();
    let table = add_table(&mut witness, &[&["First Witness"]]);
    let id = witness.id;
    project.items[0].children.push(witness);

    assert_eq!(titles(&project, "First Witness", TEXT), ["Title Witness"]);
    for (replacement, expected) in [("New Witness", &["Title Witness"][..]), ("", &[][..])] {
        let item = project.get_mut(id).unwrap();
        assert!(
            item.rich_text
                .as_mut()
                .unwrap()
                .table_mut(table)
                .unwrap()
                .set_cell(0, 0, replacement)
        );
        assert!(titles(&project, "First Witness", TEXT).is_empty());
        assert_eq!(titles(&project, "New Witness", TEXT), expected);
        assert_eq!(titles(&project, "Prose control", TEXT), ["Title Witness"]);
        let title = SearchOptions {
            field: SearchField::Title,
            ..TEXT
        };
        assert_eq!(titles(&project, "Title Witness", title), ["Title Witness"]);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn regex_spans_cells_in_row_order_with_independent_fields() {
    let mut witness = Item::new("Title Witness", Kind::Text);
    add_table(&mut witness, &[&["Line Item", "Amount"], &["Total", "17"]]);
    let options = SearchOptions {
        mode: SearchMatch::Regex,
        ..TEXT
    };
    assert!(matches(&witness, r"Line Item\nAmount", options.clone()));
    assert!(matches(&witness, r"Amount\nTotal", options.clone()));
    assert!(!matches(
        &witness,
        r"(?s)Title Witness.*Line Item",
        SearchOptions {
            field: SearchField::TitleAndText,
            ..options.clone()
        },
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn regex_follows_the_order_of_anchored_tables_and_prose() {
    let mut witness = Item::new("Table Witness", Kind::Text);
    witness.text = "Opening\nMiddle\nClosing".into();
    let later = add_table(&mut witness, &[&["Later Table"]]);
    let earlier = add_table(&mut witness, &[&["Earlier Table"]]);
    let rich = witness.rich_text.as_mut().unwrap();
    assert!(rich.set_table_anchor(later, &witness.text, "Opening\nMiddle\n".len()));
    assert!(rich.set_table_anchor(earlier, &witness.text, "Opening\n".len()));

    let options = SearchOptions {
        mode: SearchMatch::Regex,
        ..TEXT
    };
    assert!(matches(
        &witness,
        r"(?s)\AOpening.*Earlier Table.*Middle.*Later Table.*Closing\z",
        options.clone(),
    ));
}
