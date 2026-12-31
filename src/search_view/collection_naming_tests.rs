use super::*;
use crate::{Workspace, collection_editor::SEARCH_RESULTS};
use scribbler::{organization::Organization, project::Item};

fn workspace() -> (Workspace, [Uuid; 3]) {
    let mut workspace = Workspace::blank();
    let draft = &mut workspace.project.items[0];
    draft.children.clear();
    for (title, body) in [("Zulu", "comet"), ("Alpha", "comet"), ("Orbit", "orbit")] {
        let mut item = Item::new(title, Kind::Text);
        item.text = body.to_owned();
        draft.children.push(item);
    }
    let ids = std::array::from_fn(|index| draft.children[index].id);
    workspace.search.query = "comet".into();
    workspace.search.options.field = SearchField::Text;
    (workspace, ids)
}

fn organization(workspace: &Workspace) -> &Organization {
    workspace.project.organization_state.as_ref().unwrap()
}

fn open_prompt(workspace: &mut Workspace) {
    assert!(workspace.search.can_save_collection());
    workspace
        .search
        .request_collection_name(|| panic!("unexpected beep"));
}

fn set_name(workspace: &mut Workspace, name: &str) {
    workspace.search.collection_name.as_mut().unwrap().name = name.into();
}

fn save_named(workspace: &mut Workspace, name: &str) -> Uuid {
    open_prompt(workspace);
    set_name(workspace, name);
    assert!(workspace.accept_saved_search_name(|| panic!("unexpected beep")));
    organization(workspace).active_saved_search.unwrap()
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
                egui::vec2(640.0, 480.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            let duplicates = workspace.search.options.find_duplicates;
            let controls = workspace.search.controls(ui, false, &workspace.project);
            if controls.reset
                || controls.submit
                || workspace.search.options.find_duplicates != duplicates
            {
                workspace.update_project_search(controls);
            }
            workspace.saved_search_name_dialog(ui.ctx());
        },
    )
}

fn key(key: Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn click_button(workspace: &mut Workspace, ctx: &egui::Context, name: &str) {
    fn label_center(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.visual_bounding_rect().center())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| label_center(shape, label)),
            _ => None,
        }
    }
    let output = frame(workspace, ctx, vec![]);
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| label_center(&shape.shape, name))
        .unwrap();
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
fn sscn_t01_prefill_selection_save_reopen_and_order() {
    let (mut workspace, ids) = workspace();
    open_prompt(&mut workspace);
    let ctx = egui::Context::default();
    frame(&mut workspace, &ctx, vec![]);
    let selection =
        egui::text_edit::TextEditState::load(&ctx, Id::new("saved search collection name"))
            .unwrap()
            .cursor
            .char_range()
            .unwrap();
    assert_eq!(selection.as_sorted_char_range(), 0..5);
    assert_eq!(
        workspace.search.collection_name.as_ref().unwrap().name,
        "comet"
    );
    frame(
        &mut workspace,
        &ctx,
        vec![egui::Event::Text("Research hits".into())],
    );
    click_button(&mut workspace, &ctx, "OK");
    let active = organization(&workspace).active_saved_search.unwrap();
    assert_eq!(
        organization(&workspace).collection(active).unwrap().name,
        "Research hits"
    );
    assert_eq!(
        workspace.collection_location(false).unwrap().primary,
        active
    );
    assert_eq!(workspace.search.query, "comet");
    assert_eq!(workspace.search.member_ids(&workspace.project), ids[..2]);

    let file = std::env::current_dir()
        .unwrap()
        .join(format!("naming-{}.scbr", Uuid::new_v4()));
    assert!(workspace.save_project_at(file.clone(), false, false));
    let project = Project::read(&file).unwrap();
    let mut reopened = Workspace::blank();
    reopened.load(project, file.clone());
    std::fs::remove_file(file).unwrap();
    assert_eq!(organization(&reopened).active_saved_search, Some(active));
    assert_ne!(active, SEARCH_RESULTS);
    assert!(reopened.is_collection(SEARCH_RESULTS));
    assert_eq!(reopened.collection_location(false).unwrap().primary, active);
    assert_eq!(reopened.search.query, "comet");
    assert_eq!(reopened.search.options.field, SearchField::Text);
    assert_eq!(reopened.search.options.order, SearchOrder::Binder);
    assert_eq!(reopened.search.member_ids(&reopened.project), ids[..2]);
}

#[test]
fn sscn_t02_cancel_preserves_search_and_collections() {
    let (mut workspace, ids) = workspace();
    save_named(&mut workspace, "Keep this");
    let before = organization(&workspace).clone();
    let selected = workspace.selected;
    let ctx = egui::Context::default();
    open_prompt(&mut workspace);
    frame(&mut workspace, &ctx, vec![]);
    frame(
        &mut workspace,
        &ctx,
        vec![egui::Event::Text("Discard this".into())],
    );
    click_button(&mut workspace, &ctx, "Cancel");
    assert!(workspace.search.collection_name.is_none());
    assert_eq!(organization(&workspace), &before);
    assert_eq!(workspace.search.query, "comet");
    assert_eq!(workspace.search.member_ids(&workspace.project), ids[..2]);
    assert_eq!(workspace.selected, selected);
    assert_eq!(
        ctx.memory(|memory| memory.focused()),
        Some(search_field_id())
    );
}

#[test]
fn sscn_t03_empty_name_beeps_and_preserves_prompt_until_valid() {
    let (mut workspace, _) = workspace();
    open_prompt(&mut workspace);
    set_name(&mut workspace, "");
    let mut beeped = false;
    assert!(!workspace.accept_saved_search_name(|| beeped = true));
    assert!(beeped);
    assert!(workspace.search.collection_name.is_some());
    assert!(workspace.project.organization_state.is_none());
    set_name(&mut workspace, "Recovered name");
    assert!(workspace.accept_saved_search_name(|| panic!("unexpected beep")));
    let organization = organization(&workspace);
    assert_eq!(organization.collections().len(), 1);
    assert_eq!(organization.collections()[0].name, "Recovered name");
    assert_eq!(
        organization.active_saved_search,
        Some(organization.collections()[0].id)
    );
}

#[test]
fn sscn_t04_duplicate_names_keep_distinct_searches() {
    let (mut workspace, ids) = workspace();
    let first = save_named(&mut workspace, "Same name");
    workspace.search.query = "orbit".into();
    let second = save_named(&mut workspace, "Same name");
    assert_ne!(first, second);
    assert_eq!(organization(&workspace).active_saved_search, Some(second));
    assert_eq!(workspace.search.member_ids(&workspace.project), ids[2..]);
    let collections = organization(&workspace).collections();
    assert_eq!(collections.len(), 2);
    assert!(
        collections
            .iter()
            .all(|collection| collection.name == "Same name")
    );
    workspace.activate_saved_search(first);
    assert_eq!(workspace.search.query, "comet");
    assert_eq!(workspace.search.member_ids(&workspace.project), ids[..2]);
    workspace.activate_saved_search(second);
    assert_eq!(workspace.search.query, "orbit");
    assert_eq!(workspace.search.member_ids(&workspace.project), ids[2..]);
}

#[test]
fn sscn_t05_preserves_whitespace_verbatim() {
    let (mut workspace, _) = workspace();
    let first = save_named(&mut workspace, "  Research  ");
    let second = save_named(&mut workspace, "   ");
    let organization = organization(&workspace);
    assert_eq!(organization.active_saved_search, Some(second));
    assert_eq!(organization.collection(first).unwrap().name, "  Research  ");
    assert_eq!(organization.collection(second).unwrap().name, "   ");
    let round_trip: Organization =
        serde_json::from_value(serde_json::to_value(organization).unwrap()).unwrap();
    assert_eq!(round_trip, *organization);
}

#[test]
fn sscn_t06_exact_wildcard_name_suggestions() {
    let (mut workspace, _) = workspace();
    workspace.search.query = "*".into();
    open_prompt(&mut workspace);
    assert_eq!(
        workspace.search.collection_name.as_ref().unwrap().name,
        "New Collection"
    );
    assert_eq!(collection_name_suggestion("*", true), "Duplicates");
    assert_eq!(collection_name_suggestion(" * ", true), " * ");
}

#[test]
fn sscn_t07_requires_eligible_query_and_allows_zero_results() {
    let (mut workspace, _) = workspace();
    workspace.search.query.clear();
    assert!(!workspace.search.can_save_collection());
    let mut beeped = false;
    workspace.search.request_collection_name(|| beeped = true);
    assert!(beeped);
    assert!(workspace.search.collection_name.is_none());
    workspace.search.query = "zqxv".into();
    workspace.search.options.selected_only = true;
    assert!(!workspace.search.can_save_collection());
    workspace
        .search
        .request_collection_name(|| panic!("unexpected beep"));
    assert!(workspace.search.collection_name.is_none());
    workspace.search.options.selected_only = false;
    let active = save_named(&mut workspace, "No hits");
    assert_eq!(organization(&workspace).active_saved_search, Some(active));
    assert!(workspace.collection_members(active).is_empty());
}

#[test]
fn sscn_t08_return_validates_and_escape_dismisses() {
    let (mut workspace, _) = workspace();
    let ctx = egui::Context::default();
    open_prompt(&mut workspace);
    frame(&mut workspace, &ctx, vec![]);
    frame(&mut workspace, &ctx, vec![key(Key::Backspace)]);
    frame(&mut workspace, &ctx, vec![key(Key::Enter)]);
    assert_eq!(workspace.search.collection_name.as_ref().unwrap().name, "");
    assert!(workspace.project.organization_state.is_none());
    assert_eq!(
        ctx.memory(|memory| memory.focused()),
        Some(Id::new("saved search collection name"))
    );
    frame(
        &mut workspace,
        &ctx,
        vec![egui::Event::Text("Return name".into())],
    );
    frame(&mut workspace, &ctx, vec![key(Key::Enter)]);
    assert!(workspace.search.collection_name.is_none());
    open_prompt(&mut workspace);
    frame(&mut workspace, &ctx, vec![]);
    frame(
        &mut workspace,
        &ctx,
        vec![egui::Event::Text("Escape name".into())],
    );
    frame(&mut workspace, &ctx, vec![key(Key::Escape)]);
    assert!(workspace.search.collection_name.is_none());
    assert_eq!(organization(&workspace).collections().len(), 1);
    assert_eq!(
        organization(&workspace).collections()[0].name,
        "Return name"
    );
    assert_eq!(
        ctx.memory(|memory| memory.focused()),
        Some(search_field_id())
    );
}

#[test]
fn psfd_t09_save_reopen_and_reset_duplicate_search() {
    let (mut workspace, ids) = workspace();
    workspace.search.query = "orbit".into();
    let ordinary = save_named(&mut workspace, "Ordinary");
    assert_eq!(workspace.search.member_ids(&workspace.project), ids[2..]);

    let preference_file = std::env::current_dir()
        .unwrap()
        .join(format!("psfd-{}.json", Uuid::new_v4()));
    workspace.preferences_path = Some(preference_file.clone());
    workspace.search.query = "*".into();
    workspace.update_project_search(Default::default());
    let ctx = egui::Context::default();
    click_button(&mut workspace, &ctx, "Search Options");
    click_button(&mut workspace, &ctx, "Find Duplicates");
    assert!(workspace.search.options.find_duplicates);
    assert_eq!(workspace.search.member_ids(&workspace.project), ids[..2]);
    assert!(
        crate::Preferences::read(&preference_file)
            .unwrap()
            .project_search_find_duplicates
    );
    open_prompt(&mut workspace);
    assert_eq!(
        workspace.search.collection_name.as_ref().unwrap().name,
        "Duplicates"
    );
    assert!(workspace.accept_saved_search_name(|| panic!("unexpected beep")));
    let duplicate = organization(&workspace).active_saved_search.unwrap();

    let file = std::env::current_dir()
        .unwrap()
        .join(format!("psfd-{}.scbr", Uuid::new_v4()));
    assert!(workspace.save_project_at(file.clone(), false, false));
    let project = Project::read(&file).unwrap();
    let mut reopened = Workspace::blank();
    reopened.preferences_path = Some(preference_file.clone());
    reopened.restore_preferences_and_session(true);
    assert!(reopened.search.options.find_duplicates);
    reopened.load(project, file.clone());
    assert_eq!(organization(&reopened).active_saved_search, Some(duplicate));
    assert_eq!(reopened.search.query, "*");
    assert!(reopened.search.options.find_duplicates);
    assert_eq!(reopened.search.member_ids(&reopened.project), ids[..2]);

    reopened.activate_saved_search(ordinary);
    assert_eq!(reopened.search.query, "orbit");
    assert!(!reopened.search.options.find_duplicates);
    assert_eq!(reopened.search.member_ids(&reopened.project), ids[2..]);
    assert!(reopened.preferences.project_search_find_duplicates);
    reopened.activate_saved_search(duplicate);
    assert_eq!(reopened.search.member_ids(&reopened.project), ids[..2]);
    reopened.search.options.selected_only = true;
    assert!(!reopened.search.can_save_collection());
    let ctx = egui::Context::default();
    click_button(&mut reopened, &ctx, "Search Options");
    click_button(&mut reopened, &ctx, "Reset Search Options");
    assert_eq!(reopened.search.options, SearchOptions::factory());
    assert!(
        !crate::Preferences::read(&preference_file)
            .unwrap()
            .project_search_find_duplicates
    );
    std::fs::remove_file(file).unwrap();
    std::fs::remove_file(preference_file).unwrap();
}

#[test]
fn psfd_t10_toggle_empty_and_recover_from_invalid_regex_in_search_view() {
    let (mut workspace, ids) = workspace();
    let ctx = egui::Context::default();
    workspace.search.options.mode = SearchMatch::Regex;
    workspace.search.query = "*".into();
    workspace.update_project_search(Default::default());
    assert_eq!(workspace.search.member_ids(&workspace.project), ids);
    workspace.search.query.clear();
    workspace.update_project_search(Default::default());
    frame(&mut workspace, &ctx, vec![]);
    assert!(workspace.search.result_query().is_empty());
    assert!(workspace.search.member_ids(&workspace.project).is_empty());

    click_button(&mut workspace, &ctx, "Search Options");
    click_button(&mut workspace, &ctx, "Find Duplicates");
    assert!(workspace.search.options.find_duplicates);
    assert!(workspace.search.result_query().is_empty());
    assert!(!workspace.search.active());
    assert!(workspace.search.member_ids(&workspace.project).is_empty());
    eprintln!(
        "Focus after empty toggle: {:?}",
        ctx.memory(|memory| memory.focused())
    );

    ui_close_search_options(&mut workspace, &ctx);
    let submit = |workspace: &mut Workspace, pattern: &str| {
        workspace.search.query = pattern.into();
        ctx.memory_mut(|memory| memory.request_focus(search_field_id()));
        frame(workspace, &ctx, vec![key(Key::Enter)]);
        assert_eq!(workspace.search.result_query(), pattern);
    };
    submit(&mut workspace, "orbit");
    assert!(workspace.search.member_ids(&workspace.project).is_empty());
    submit(&mut workspace, "(");
    assert!(workspace.search.member_ids(&workspace.project).is_empty());
    submit(&mut workspace, "*");
    assert_eq!(workspace.search.member_ids(&workspace.project), ids[..2]);
}

fn ui_close_search_options(workspace: &mut Workspace, ctx: &egui::Context) {
    frame(workspace, ctx, vec![key(Key::Escape)]);
}
