use super::*;
use crate::{Preferences, Workspace, collection_editor::SEARCH_RESULTS};
use scribbler::{
    metadata::{FieldDefinition, FieldKind, FieldValue},
    organization::CollectionKind,
    project::Item,
    project_search::SearchCompileMode,
};

const QUERY: &str = "cobalt amber";

fn fixture() -> (Workspace, [Uuid; 6], SearchField) {
    let mut workspace = Workspace::blank();
    let clue = FieldDefinition::new("Clue", FieldKind::Text);
    let title = Item::new("cobalt", Kind::Text);
    let mut text = Item::new("Text witness", Kind::Text);
    text.text = "amber".into();
    text.included = false;
    let mut notes = Item::new("Notes witness", Kind::Text);
    notes.notes = Some("cobalt".into());
    let mut custom = Item::new("Metadata witness", Kind::Text);
    custom
        .metadata
        .set(&clue, Some(FieldValue::Text("amber".into())));
    let trash = Item::new("cobalt discarded", Kind::Text);
    let template = Item::new("amber form", Kind::Text);
    let ids = [
        title.id,
        text.id,
        notes.id,
        custom.id,
        template.id,
        trash.id,
    ];
    let mut templates = Item::new("Document Models", Kind::Folder);
    templates.children.push(template);
    let template_id = templates.id;
    let field = SearchField::Custom(clue.id);
    workspace.project.items[0].children = vec![title, text, notes];
    workspace.project.items[1].children = vec![custom, templates];
    workspace.project.items[2].children = vec![trash];
    workspace.project.metadata.fields = vec![clue];
    assert!(workspace.project.set_template_group(Some(template_id)));
    (workspace, ids, field)
}

fn reset(workspace: &mut Workspace) {
    workspace.update_project_search(SearchControls {
        reset: true,
        ..Default::default()
    });
}

fn members(workspace: &Workspace) -> Vec<Uuid> {
    workspace.search.member_ids(&workspace.project)
}

fn named(workspace: &mut Workspace, query: &str, options: SearchOptions) -> Uuid {
    workspace
        .project
        .organization_state
        .get_or_insert_with(Default::default)
        .create_collection(
            "Named search",
            CollectionKind::search_with_options(query, options),
        )
}

fn reopen(workspace: &mut Workspace) -> Workspace {
    let path = std::env::temp_dir().join(format!(
        "scribbler-search-reset-{}.scbr",
        Uuid::new_v4()
    ));
    assert!(workspace.save_project_at(path.clone(), false, false));
    let project = Project::read(&path).unwrap();
    let mut reopened = Workspace::blank();
    reopened.load(project, path.clone());
    std::fs::remove_file(path).unwrap();
    reopened
}

fn frame(
    workspace: &mut Workspace,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(850.0, 820.0),
            )),
            events,
            ..Default::default()
        },
        |ui| workspace.navigator(ui),
    )
}

fn label_position(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.visual_bounding_rect().center())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .find_map(|shape| find(&shape.shape, label))
}

fn click(workspace: &mut Workspace, ctx: &egui::Context, label: &str) {
    let pos = label_position(&frame(workspace, ctx, vec![]), label)
        .unwrap_or_else(|| panic!("Missing {label}"));
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        workspace,
        ctx,
        vec![egui::Event::PointerMoved(pos), button(true)],
    );
    frame(workspace, ctx, vec![button(false)]);
}

#[test]
fn psrd_t01_factory_search_finds_either_term_in_every_eligible_field() {
    let (mut workspace, ids, _) = fixture();
    let context = egui::Context::default();
    workspace.open_project_search_controls(&context);
    let initial = frame(&mut workspace, &context, vec![]);
    assert!(label_position(&initial, "All (Any Word)").is_some());
    assert_eq!(
        workspace.search.options,
        SearchOptions {
            field: SearchField::All,
            mode: SearchMatch::AnyWord,
            compile_mode: SearchCompileMode::Both,
            scope: SearchScope::Project,
            ..Default::default()
        }
    );
    assert!(workspace.search.options.additional_fields.is_empty());
    workspace.search.query = QUERY.into();
    workspace.update_project_search(Default::default());
    assert_eq!(workspace.sidebar_search_collection(), Some(SEARCH_RESULTS));
    assert_eq!(members(&workspace), ids);
}

#[test]
fn psrd_t02_reset_preserves_and_reruns_the_builtin_query() {
    let (mut workspace, ids, field) = fixture();
    let mut options = SearchOptions {
        field: SearchField::Title,
        mode: SearchMatch::Exact,
        scope: SearchScope::Draft,
        case_sensitive: true,
        ignore_diacritics: true,
        invert_results: true,
        exclude_trash: true,
        exclude_templates: true,
        find_duplicates: true,
        compile_mode: SearchCompileMode::Included,
        ..Default::default()
    };
    options.select_field(field, true);
    workspace.start_project_search(QUERY.into(), options);
    assert_ne!(members(&workspace), ids);
    let context = egui::Context::default();
    click(&mut workspace, &context, "Search Options");
    click(&mut workspace, &context, "Reset Search Options");
    assert_eq!(workspace.sidebar_search_collection(), Some(SEARCH_RESULTS));
    assert_eq!(workspace.search.query, QUERY);
    assert_eq!(workspace.search.options, SearchOptions::factory());
    assert_eq!(members(&workspace), ids);
    let reopened = reopen(&mut workspace);
    assert_eq!(reopened.sidebar_search_collection(), Some(SEARCH_RESULTS));
    assert_eq!(reopened.search.query, QUERY);
    assert_eq!(reopened.search.options, SearchOptions::factory());
    assert_eq!(members(&reopened), ids);
}

#[test]
fn psrd_t03_named_reset_reuses_the_remembered_builtin_query() {
    for remembered in [false, true] {
        let (mut workspace, ids, field) = fixture();
        if remembered {
            workspace.start_project_search(
                "cobalt".into(),
                SearchOptions {
                    field: SearchField::Title,
                    ..Default::default()
                },
            );
        }
        let named_options = SearchOptions {
            field,
            mode: SearchMatch::Exact,
            ..Default::default()
        };
        let id = named(&mut workspace, "amber", named_options.clone());
        workspace.set_sidebar_collection(Some(id));
        assert_eq!(members(&workspace), [ids[3]]);
        let context = egui::Context::default();
        // The collection strip is collapsed by default. Use the real Reset command.
        click(&mut workspace, &context, "Search Options");
        click(&mut workspace, &context, "Reset Search Options");
        assert_eq!(workspace.sidebar_search_collection(), Some(SEARCH_RESULTS));
        assert_eq!(
            workspace.search.query,
            if remembered { "cobalt" } else { "" }
        );
        assert_eq!(workspace.search.options, SearchOptions::factory());
        if remembered {
            assert_eq!(members(&workspace), [ids[0], ids[2], ids[5]]);
        } else {
            assert!(members(&workspace).is_empty());
        }
        workspace.set_sidebar_collection(Some(id));
        assert_eq!(workspace.search.query, "amber");
        assert_eq!(workspace.search.options, named_options);
        let reopened = reopen(&mut workspace);
        assert_eq!(reopened.sidebar_search_collection(), Some(id));
        assert_eq!(reopened.search.query, "amber");
        assert_eq!(reopened.search.options, named_options);
    }
}

#[test]
fn psrd_t04_empty_reset_preserves_prior_nonempty_criteria() {
    let (mut workspace, ids, _) = fixture();
    let options = SearchOptions {
        field: SearchField::Title,
        mode: SearchMatch::Exact,
        ..Default::default()
    };
    workspace.start_project_search("cobalt".into(), options.clone());
    let preferences_path = std::env::temp_dir().join(format!(
        "scribbler-search-reset-prefs-{}.json",
        Uuid::new_v4()
    ));
    workspace.preferences_path = Some(preferences_path.clone());
    workspace.search.query.clear();
    workspace.search.options.case_sensitive = true;
    workspace.update_project_search(Default::default());
    assert!(
        Preferences::read(&preferences_path)
            .unwrap()
            .project_search_options()
            .case_sensitive
    );
    reset(&mut workspace);
    assert_eq!(workspace.sidebar_search_collection(), Some(SEARCH_RESULTS));
    assert!(workspace.search.query.is_empty());
    assert!(members(&workspace).is_empty());
    let context = egui::Context::default();
    let output = frame(&mut workspace, &context, vec![]);
    assert!(label_position(&output, "All (Any Word)").is_some());
    assert!(label_position(&output, "0 results").is_some());
    let persisted = Preferences::read(&preferences_path).unwrap();
    assert_eq!(persisted.project_search_options(), SearchOptions::factory());
    std::fs::remove_file(preferences_path).unwrap();

    let reopened = reopen(&mut workspace);
    assert_eq!(reopened.search.query, "cobalt");
    assert_eq!(reopened.search.options, options);
    assert_eq!(members(&reopened), [ids[0]]);
}

#[test]
fn psrd_exclude_templates_uses_the_configured_folder_subtree() {
    let (mut workspace, ids, _) = fixture();
    workspace.start_project_search(
        QUERY.into(),
        SearchOptions {
            exclude_templates: true,
            ..SearchOptions::factory()
        },
    );
    assert_eq!(
        members(&workspace),
        [ids[0], ids[1], ids[2], ids[3], ids[5]]
    );
    reset(&mut workspace);
    assert_eq!(members(&workspace), ids);
}
