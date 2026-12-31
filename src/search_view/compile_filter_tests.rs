use super::*;
use crate::{Workspace, collection_editor::SEARCH_RESULTS};
use scribbler::{project::Item, project_search::SearchCompileMode};

const QUERY: &str = "Probe match";

fn fixture() -> (Workspace, [Uuid; 3]) {
    let mut workspace = Workspace::blank();
    let row = |title, included| {
        let mut row = Item::new(title, Kind::Text);
        row.included = included;
        row
    };
    let a = row("Probe match A", true);
    let b = row("Probe match B", false);
    let t = row("Probe match T", true);
    let ids = [a.id, b.id, t.id];
    workspace.project.items[0].children = vec![a, b];
    workspace.project.items[2].children = vec![t];
    (workspace, ids)
}

fn options(compile_mode: SearchCompileMode) -> SearchOptions {
    SearchOptions {
        compile_mode,
        field: SearchField::Title,
        mode: SearchMatch::WholeWords,
        ..Default::default()
    }
}

fn save(workspace: &mut Workspace, name: &str, options: SearchOptions) -> Uuid {
    workspace.start_project_search(QUERY.into(), options);
    workspace
        .search
        .request_collection_name(|| panic!("unexpected beep"));
    workspace.search.collection_name.as_mut().unwrap().name = name.into();
    assert!(workspace.accept_saved_search_name(|| panic!("unexpected beep")));
    workspace.sidebar_search_collection().unwrap()
}

fn reopen(workspace: &mut Workspace) -> Workspace {
    let path = std::env::current_dir().unwrap().join(format!(
        "search-compile-filters-{}.scbr",
        Uuid::new_v4()
    ));
    assert!(workspace.save_project_at(path.clone(), false, false));
    let project = Project::read(&path).unwrap();
    let mut reopened = Workspace::blank();
    reopened.load(project, path.clone());
    std::fs::remove_file(path).unwrap();
    reopened
}

fn members(workspace: &Workspace) -> Vec<Uuid> {
    workspace.search.member_ids(&workspace.project)
}

#[test]
fn pscf_t07_named_modes_refresh_on_submit_and_reset() {
    let (mut workspace, [a, b, _]) = fixture();
    let mut options = options(SearchCompileMode::Included);
    options.scope = SearchScope::Draft;
    let included = save(&mut workspace, "Included", options.clone());
    assert_eq!(members(&workspace), [a]);
    options.compile_mode = SearchCompileMode::Excluded;
    let excluded = save(&mut workspace, "Excluded", options.clone());
    assert_eq!(members(&workspace), [b]);

    let mut workspace = reopen(&mut workspace);
    assert_eq!(workspace.sidebar_search_collection(), Some(excluded));
    assert_eq!(workspace.search.options, options);
    assert_eq!(members(&workspace), [b]);
    workspace.activate_saved_search(included);
    assert_eq!(
        workspace.search.options.compile_mode,
        SearchCompileMode::Included
    );
    assert_eq!(workspace.search.options.scope, SearchScope::Draft);
    assert_eq!(members(&workspace), [a]);
    workspace.project.get_mut(b).unwrap().included = true;
    workspace.edited();
    assert_eq!(members(&workspace), [a]);
    workspace.update_project_search(SearchControls {
        submit: true,
        ..Default::default()
    });
    assert_eq!(members(&workspace), [a, b]);

    workspace.search.options.selected_only = true;
    assert!(!workspace.search.can_save_collection());
    workspace
        .search
        .request_collection_name(|| panic!("unexpected beep"));
    assert!(workspace.search.collection_name.is_none());
    workspace.update_project_search(SearchControls {
        reset: true,
        ..Default::default()
    });
    assert_eq!(workspace.sidebar_search_collection(), Some(SEARCH_RESULTS));
    assert_eq!(workspace.search.options, SearchOptions::factory());
}

#[test]
fn pscf_t08_saved_trash_filter_membership_and_editor_group() {
    let (mut workspace, [a, _, t]) = fixture();
    let mut options = options(SearchCompileMode::Included);
    let allowed = save(&mut workspace, "Trash allowed", options.clone());
    assert_eq!(members(&workspace), [a, t]);
    options.exclude_trash = true;
    let filtered = save(&mut workspace, "Trash excluded", options);
    assert_eq!(members(&workspace), [a]);

    let mut workspace = reopen(&mut workspace);
    for (id, excludes, expected) in [(allowed, false, &[a, t][..]), (filtered, true, &[a][..])] {
        workspace.set_sidebar_collection(Some(id));
        assert_eq!(
            workspace.search.options.compile_mode,
            SearchCompileMode::Included
        );
        assert_eq!(workspace.search.options.exclude_trash, excludes);
        assert_eq!(members(&workspace), expected);
        workspace.open_sidebar_search_group();
        assert_eq!(
            workspace.collection_print_scope(false).unwrap().ids,
            expected
        );
    }
}

#[test]
fn pscf_t07_older_and_unknown_compile_modes_open_with_expected_checks() {
    for (json, expected) in [
        (r#"{}"#, SearchCompileMode::Both),
        (r#"{"compile_only":false}"#, SearchCompileMode::Both),
        (r#"{"compile_only":true}"#, SearchCompileMode::Included),
        (
            r#"{"compile_mode":"unexpected","compile_only":true}"#,
            SearchCompileMode::Both,
        ),
        (
            r#"{"compile_mode":"excluded","compile_only":true}"#,
            SearchCompileMode::Excluded,
        ),
        (r#"{"compile_mode":0}"#, SearchCompileMode::Both),
    ] {
        let options: SearchOptions = serde_json::from_str(json).unwrap();
        assert_eq!(options.compile_mode, expected);
        let serialized = serde_json::to_value(&options).unwrap();
        assert!(serialized.get("compile_only").is_none());
        assert_eq!(
            serde_json::from_value::<SearchOptions>(serialized).unwrap(),
            options
        );
    }
}

#[test]
fn pscf_t01_empty_search_keeps_compile_mode_without_opening_results() {
    let (mut workspace, _) = fixture();
    workspace.search.options.compile_mode = SearchCompileMode::Included;
    workspace.update_project_search(SearchControls::default());
    let mut workspace = reopen(&mut workspace);
    assert_eq!(workspace.sidebar_search_collection(), None);
    assert_eq!(
        workspace.search.options.compile_mode,
        SearchCompileMode::Included
    );
    workspace.update_project_search(SearchControls {
        reset: true,
        ..Default::default()
    });
    workspace.show_binder_view();
    workspace.set_sidebar_collection(Some(SEARCH_RESULTS));
    assert_eq!(workspace.search.options, SearchOptions::factory());
}

const INCLUDED_LABEL: &str = "Search “Included” Documents";
const EXCLUDED_LABEL: &str = "Search “Excluded” Documents";
const TRASH_LABEL: &str = "Exclude Trash Documents";

fn frame(
    workspace: &mut Workspace,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 600.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            let controls = workspace.search.controls(ui, true, &workspace.project);
            workspace.update_project_search(controls);
        },
    )
}

fn label_center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
    fn center(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.visual_bounding_rect().center())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| center(shape, label)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .find_map(|shape| center(&shape.shape, label))
        .unwrap_or_else(|| panic!("missing label {label}"))
}

fn click(workspace: &mut Workspace, ctx: &egui::Context, label: &str) {
    let pos = label_center(&frame(workspace, ctx, vec![]), label);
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
fn pscf_t02_t05_renamed_draft_menu_and_trash_control() {
    let (mut workspace, _) = fixture();
    workspace.project.items[0].title = "Manuscript".into();
    let options = SearchOptions {
        scope: SearchScope::Draft,
        ..options(SearchCompileMode::Both)
    };
    workspace.start_project_search(QUERY.into(), options);
    let ctx = egui::Context::default();
    click(&mut workspace, &ctx, "Search Options");
    label_center(&frame(&mut workspace, &ctx, vec![]), "Manuscript Only");
    click(&mut workspace, &ctx, TRASH_LABEL);
    assert!(!workspace.search.options.exclude_trash);
    click(&mut workspace, &ctx, "Search Options");
    click(&mut workspace, &ctx, "Binder Selection Only");
    assert!(workspace.search.options.selected_only);
    assert_eq!(workspace.search.options.scope, SearchScope::Project);
    click(&mut workspace, &ctx, "Search Options");
    click(&mut workspace, &ctx, TRASH_LABEL);
    assert!(workspace.search.options.exclude_trash);
}

#[test]
fn pscf_t01_menu_clicks_store_and_rerun() {
    let (mut workspace, [a, b, t]) = fixture();
    workspace.start_project_search(QUERY.into(), options(SearchCompileMode::Both));
    let ctx = egui::Context::default();
    click(&mut workspace, &ctx, "Search Options");
    click(&mut workspace, &ctx, EXCLUDED_LABEL);
    assert_eq!(members(&workspace), [a, t]);
    click(&mut workspace, &ctx, "Search Options");
    click(&mut workspace, &ctx, INCLUDED_LABEL);
    assert_eq!(members(&workspace), [b]);
    assert_eq!(
        workspace
            .project
            .organization_state
            .as_ref()
            .unwrap()
            .search_results
            .as_ref()
            .unwrap()
            .1
            .compile_mode,
        SearchCompileMode::Excluded
    );
}
