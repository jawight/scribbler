use super::*;
use crate::{Preferences, Workspace, collection_editor::SEARCH_RESULTS};
use scribbler::{
    metadata::{Choice, FieldDefinition, FieldKind, FieldValue},
    organization::CollectionKind,
    project::Item,
};

const QUERY: &str = "birdseed";

fn options(field: SearchField) -> SearchOptions {
    SearchOptions {
        field,
        mode: SearchMatch::ExactPhrase,
        ..Default::default()
    }
}

fn fixture() -> (Workspace, [Uuid; 5], [SearchField; 2]) {
    let mut workspace = Workspace::blank();
    let clue = FieldDefinition::new("Clue", FieldKind::Text);
    let motive = FieldDefinition::new("Motive", FieldKind::Text);
    let mut items = [
        Item::new(QUERY, Kind::Text),
        Item::new("Notes witness", Kind::Text),
        Item::new("Text witness", Kind::Text),
        Item::new("Clue witness", Kind::Text),
        Item::new("Motive witness", Kind::Text),
    ];
    items[1].notes = Some(QUERY.into());
    items[2].text = QUERY.into();
    items[3]
        .metadata
        .set(&clue, Some(FieldValue::Text(QUERY.into())));
    items[4]
        .metadata
        .set(&motive, Some(FieldValue::Text("thistle".into())));
    let ids = items.each_ref().map(|item| item.id);
    let fields = [clue, motive];
    let search_fields = fields.each_ref().map(|field| SearchField::Custom(field.id));
    workspace.project.items[0].children = Vec::from(items);
    workspace.project.metadata.fields = Vec::from(fields);
    (workspace, ids, search_fields)
}

fn choose(workspace: &mut Workspace, field: SearchField, toggle: bool) {
    workspace.search.options.select_field(field, toggle);
    workspace.update_project_search(SearchControls {
        field_selected: true,
        ..Default::default()
    });
}

fn members(workspace: &Workspace) -> Vec<Uuid> {
    workspace.search.member_ids(&workspace.project)
}

fn checks(workspace: &Workspace) -> Vec<SearchField> {
    workspace.search.options.checked_fields().collect()
}

fn scope(workspace: &Workspace) -> &str {
    search_in_scope(
        &workspace.search.options,
        &search_in_fields(&workspace.project),
    )
}

fn named(workspace: &mut Workspace, options: SearchOptions) -> Uuid {
    let id = workspace
        .project
        .organization_state
        .get_or_insert_with(Default::default)
        .create_collection("Named", CollectionKind::search_with_options(QUERY, options));
    workspace.set_sidebar_collection(Some(id));
    id
}

#[test]
fn psfs_t01_reruns_each_field_change_and_preserves_search_options() {
    let (mut workspace, [title, notes, _, clue_item, _], [clue, _]) = fixture();
    let initial = SearchOptions {
        case_sensitive: true,
        scope: SearchScope::Draft,
        ..options(SearchField::All)
    };
    workspace.start_project_search(QUERY.into(), initial.clone());
    for (field, toggle, expected, checked, label) in [
        (
            SearchField::Title,
            false,
            vec![title],
            vec![SearchField::Title],
            "Title",
        ),
        (
            SearchField::Notes,
            true,
            vec![title, notes],
            vec![SearchField::Title, SearchField::Notes],
            "Multiple",
        ),
        (
            SearchField::Title,
            true,
            vec![notes],
            vec![SearchField::Notes],
            "Notes",
        ),
        (clue, false, vec![clue_item], vec![clue], "Clue"),
    ] {
        choose(&mut workspace, field, toggle);
        assert_eq!(members(&workspace), expected);
        assert_eq!(checks(&workspace), checked);
        assert_eq!(scope(&workspace), label);
        let mut comparison = workspace.search.options.clone();
        comparison.restore_field_selection(&initial.field_selection());
        assert_eq!(comparison, initial);
    }
    // Pointer-level Option and Command toggles are also exercised by
    // pstm_t06_search_in_menu_combines_fields_with_modifier_click.
}

#[test]
fn psfs_t02_restores_all_after_last_toggle_and_resets_named_search() {
    let (mut workspace, ids, [clue, _]) = fixture();
    workspace.start_project_search(QUERY.into(), options(SearchField::All));
    for field in [SearchField::Notes, clue] {
        choose(&mut workspace, field, false);
        choose(&mut workspace, field, true);
        assert_eq!(checks(&workspace), [SearchField::All]);
        assert_eq!(members(&workspace), ids[..4]);
    }
    for toggle in [false, true] {
        choose(&mut workspace, SearchField::Title, false);
        choose(&mut workspace, SearchField::Notes, true);
        choose(&mut workspace, clue, true);
        choose(&mut workspace, SearchField::All, toggle);
        assert_eq!(checks(&workspace), [SearchField::All]);
        assert_eq!(members(&workspace), ids[..4]);
    }

    let named = named(&mut workspace, options(clue));
    workspace.update_project_search(SearchControls {
        reset: true,
        ..Default::default()
    });
    assert_eq!(workspace.sidebar_search_collection(), Some(SEARCH_RESULTS));
    assert_eq!(workspace.search.options, SearchOptions::factory());
    assert_eq!(
        workspace.preferences.project_search_options(),
        SearchOptions::factory()
    );
    workspace.set_sidebar_collection(Some(named));
    assert_eq!(checks(&workspace), [clue]);
}

#[test]
fn psfs_t03_custom_toggle_retains_effective_all_until_builtin_joins() {
    let (mut workspace, ids, [clue, _]) = fixture();
    workspace.start_project_search(QUERY.into(), options(SearchField::All));
    choose(&mut workspace, clue, true);
    assert_eq!(checks(&workspace), [clue]);
    assert_eq!(scope(&workspace), "All");
    assert_eq!(members(&workspace), ids[..4]);

    choose(&mut workspace, SearchField::Title, true);
    assert_eq!(checks(&workspace), [clue, SearchField::Title]);
    assert_eq!(scope(&workspace), "Multiple");
    assert_eq!(members(&workspace), [ids[0], ids[3]]);

    choose(&mut workspace, SearchField::Title, true);
    assert_eq!(checks(&workspace), [clue]);
    assert_eq!(scope(&workspace), "All");
    assert_eq!(members(&workspace), ids[..4]);

    choose(&mut workspace, clue, false);
    assert_eq!(checks(&workspace), [clue]);
    assert_eq!(scope(&workspace), "Clue");
    assert_eq!(members(&workspace), [ids[3]]);
}

#[test]
fn psfs_t04_placeholder_names_single_fields_and_groups_multiple_choices() {
    let (mut workspace, _, [clue, motive]) = fixture();
    for (first, second, label) in [
        (SearchField::Title, None, "Title"),
        (clue, None, "Clue"),
        (clue, Some(motive), "Metadata"),
        (clue, Some(SearchField::Title), "Multiple"),
        (SearchField::Title, Some(SearchField::Notes), "Multiple"),
    ] {
        choose(&mut workspace, first, false);
        if let Some(second) = second {
            choose(&mut workspace, second, true);
        }
        assert!(workspace.search.query.is_empty());
        assert_eq!(scope(&workspace), label);
        workspace.search.options.mode = SearchMatch::AllWords;
        assert_eq!(scope(&workspace), label);
    }
}

#[test]
fn psfs_t05_matches_inherited_types_only_with_explicit_section_type() {
    let (mut workspace, [a, b, c, ..], _) = fixture();
    let folio = Choice::new("FolioWitness");
    let other = Choice::new("Other");
    workspace.project.metadata.sections = vec![folio.clone(), other.clone()];
    workspace.project.metadata.section_defaults.top_level_text = Some(folio.id);
    workspace.project.get_mut(a).unwrap().metadata.section = Some(folio.id);
    let item = workspace.project.get_mut(c).unwrap();
    item.metadata.section = Some(other.id);
    item.notes = Some(folio.name.clone());
    // Restrict the structural default to the two relevant witnesses.
    for item in &mut workspace.project.items[0].children[3..] {
        item.metadata.section = Some(other.id);
    }

    workspace.start_project_search(folio.name, options(SearchField::SectionType));
    assert_eq!(members(&workspace), [a, b]);
    choose(&mut workspace, SearchField::Notes, true);
    assert_eq!(members(&workspace), [a, b, c]);
    choose(&mut workspace, SearchField::All, false);
    assert_eq!(members(&workspace), [a, c]);

    workspace.project.metadata.section_defaults.top_level_text = Some(other.id);
    workspace.project.items[0].metadata.child_section = Some(folio.id);
    choose(&mut workspace, SearchField::SectionType, false);
    assert_eq!(members(&workspace), [a, b]);
    choose(&mut workspace, SearchField::All, false);
    assert_eq!(members(&workspace), [a, c]);
    workspace.project.get_mut(b).unwrap().metadata.section = Some(other.id);
    choose(&mut workspace, SearchField::SectionType, false);
    assert_eq!(members(&workspace), [a]);
}

#[test]
fn psfs_t06_restores_app_and_collection_field_choices_by_identity() {
    let (mut a, _, [clue_a, _]) = fixture();
    let (mut b, _, [clue_b, _]) = fixture();
    a.start_project_search(QUERY.into(), options(SearchField::Notes));
    let mut saved = options(SearchField::Title);
    saved.select_field(clue_a, true);
    let named = named(&mut a, saved);
    choose(&mut a, SearchField::Text, true);
    assert_eq!(a.sidebar_search_collection(), Some(named));

    choose(&mut b, SearchField::Title, false);
    choose(&mut b, clue_b, true);
    assert_eq!(checks(&b), [SearchField::Title, clue_b]);
    let persisted_preferences = serde_json::to_vec(&b.preferences).unwrap();
    let persisted_project = serde_json::to_vec(&a.project).unwrap();
    a.preferences = serde_json::from_slice(&persisted_preferences).unwrap();
    a.show_binder_view();
    assert_eq!(checks(&a), [SearchField::Title]);

    let standard = a
        .project
        .organization_state
        .as_mut()
        .unwrap()
        .create_collection("Standard", CollectionKind::standard());
    a.set_sidebar_collection(Some(standard));
    assert_eq!(checks(&a), [SearchField::Title]);
    a.set_sidebar_collection(Some(named));
    assert_eq!(checks(&a), [SearchField::Title, clue_a, SearchField::Text]);
    a.set_sidebar_collection(Some(SEARCH_RESULTS));
    assert_eq!(checks(&a), [SearchField::Notes]);

    let mut reopened = Workspace::blank();
    reopened.preferences = serde_json::from_slice::<Preferences>(&persisted_preferences).unwrap();
    reopened.project = serde_json::from_slice(&persisted_project).unwrap();
    reopened.load_project_search_preference();
    assert_eq!(checks(&reopened), [SearchField::Title]);
    reopened.set_sidebar_collection(Some(named));
    assert_eq!(
        checks(&reopened),
        [SearchField::Title, clue_a, SearchField::Text]
    );
    reopened.set_sidebar_collection(Some(SEARCH_RESULTS));
    assert_eq!(checks(&reopened), [SearchField::Notes]);
}

#[test]
fn psfs_t07_tracks_custom_definition_identity_and_removes_stale_criteria() {
    let (mut workspace, ids, [clue, motive]) = fixture();
    let clue_search = named(&mut workspace, options(clue));
    workspace.project.metadata.fields[0].name = "Renamed".into();
    workspace.project.metadata.fields.swap(0, 1);
    workspace.reconcile_project_search_field();
    assert_eq!(checks(&workspace), [clue]);
    assert_eq!(scope(&workspace), "Renamed");
    let fields = search_in_fields(&workspace.project);
    assert_eq!(
        fields[fields.len() - 2..],
        [(motive, "Motive"), (clue, "Renamed")]
    );

    let mut combined = options(SearchField::Title);
    combined.select_field(clue, true);
    let combined_search = named(&mut workspace, combined);
    workspace.project.metadata.fields.pop();
    workspace.reconcile_project_search_field();
    assert_eq!(checks(&workspace), [SearchField::Title]);
    workspace.refresh_project_search(true);
    assert_eq!(members(&workspace), [ids[0]]);
    workspace.set_sidebar_collection(Some(clue_search));
    assert_eq!(checks(&workspace), [SearchField::All]);
    assert_eq!(scope(&workspace), "All");
    assert_eq!(members(&workspace), ids[..3]);

    let replacement = FieldDefinition::new("Clue", FieldKind::Text);
    workspace
        .project
        .get_mut(ids[4])
        .unwrap()
        .metadata
        .set(&replacement, Some(FieldValue::Text(QUERY.into())));
    workspace.project.metadata.fields.push(replacement);
    workspace.refresh_project_search(true);
    assert_eq!(checks(&workspace), [SearchField::All]);
    assert_eq!(members(&workspace), [ids[0], ids[1], ids[2], ids[4]]);
    workspace.set_sidebar_collection(Some(combined_search));
    assert_eq!(checks(&workspace), [SearchField::Title]);
    workspace.set_sidebar_collection(Some(clue_search));
    assert_eq!(checks(&workspace), [SearchField::All]);
}

#[test]
fn psfs_t08_preserves_word_matching_across_fields_and_phrase_boundaries() {
    let (mut workspace, [split, joined, ..], _) = fixture();
    let first = workspace.project.get_mut(split).unwrap();
    first.title = "paper".into();
    first.notes = Some("lantern".into());
    workspace.project.get_mut(joined).unwrap().notes = Some("paper lantern".into());
    workspace.start_project_search("paper lantern".into(), options(SearchField::Title));
    choose(&mut workspace, SearchField::Notes, true);
    workspace.search.options.mode = SearchMatch::AllWords;
    workspace.update_project_search(Default::default());
    assert_eq!(members(&workspace), [split, joined]);
    workspace.search.options.mode = SearchMatch::ExactPhrase;
    workspace.update_project_search(Default::default());
    assert_eq!(members(&workspace), [joined]);
}

#[test]
fn french_search_match_mode_and_hint_preserve_user_field_names_and_query() {
    use scribbler::preferences::InterfaceLanguage;
    let (mut workspace, _, _) = fixture();
    workspace.preferences.interface_language = InterfaceLanguage::French;
    crate::ui_language::initialize(&workspace.preferences);
    let field = FieldDefinition::new("Title", FieldKind::Text);
    let selected = SearchField::Custom(field.id);
    workspace.project.metadata.fields.push(field);
    workspace.search.options = options(selected);
    let fields = search_in_fields(&workspace.project);
    assert!(fields.contains(&(SearchField::Title, "Titre")));
    assert!(fields.contains(&(selected, "Title")));

    let context = egui::Context::default();
    let frame = context.run_ui(Default::default(), |ui| {
        workspace.search.controls(ui, false, &workspace.project);
        workspace.search.search_options(
            ui,
            &workspace.project,
            &fields,
            &mut SearchControls::default(),
        );
    });
    let labels: Vec<_> = frame.shapes.iter().filter_map(|shape| match &shape.shape {
        egui::Shape::Text(text) => Some(text.galley.text()),
        _ => None,
    }).collect();
    for label in ["Rechercher dans Title", "Expression exacte", "Correspondance"] {
        assert!(labels.contains(&label), "Missing {label}: {labels:?}");
    }
    workspace.search.query = "cdate: Title".into();
    let _ = context.run_ui(Default::default(), |ui| {
        workspace.search.controls(ui, false, &workspace.project);
    });
    assert_eq!(workspace.search.query, "cdate: Title");
    assert_eq!(workspace.search.options.mode, SearchMatch::ExactPhrase);
    assert_eq!(workspace.search.options.field, selected);

    workspace.preferences.interface_language = InterfaceLanguage::English;
    crate::ui_language::initialize(&workspace.preferences);
}
