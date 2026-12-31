use super::*;
use crate::{
    Workspace,
    collection_editor::{SEARCH_RESULTS, SidebarRouting},
};
use scribbler::{organization::CollectionKind, project::Item};

fn fixture() -> (Workspace, [Uuid; 3]) {
    let mut workspace = Workspace::blank();
    let items = &mut workspace.project.items[0].children;
    items.clear();
    for (title, text) in [("Comet", "comet"), ("B", "compass"), ("C", "quiet")] {
        let mut item = Item::new(title, Kind::Text);
        item.text = text.into();
        items.push(item);
    }
    let ids = std::array::from_fn(|i| items[i].id);
    (workspace, ids)
}

fn body(workspace: &mut Workspace, id: Uuid, text: &str) {
    workspace.project.get_mut(id).unwrap().text = text.into();
    workspace.edited();
}

fn options() -> SearchOptions {
    SearchOptions {
        field: SearchField::Text,
        ..Default::default()
    }
}

fn members(workspace: &Workspace) -> Vec<Uuid> {
    workspace.search.member_ids(&workspace.project)
}

fn submit(workspace: &mut Workspace) {
    workspace.update_project_search(SearchControls {
        submit: true,
        ..Default::default()
    });
}

fn named(workspace: &mut Workspace, options: SearchOptions) -> Uuid {
    let id = workspace
        .project
        .organization_state
        .get_or_insert_with(Default::default)
        .create_collection(
            "Named",
            CollectionKind::search_with_options("comet", options),
        );
    workspace.activate_saved_search(id);
    id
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

fn frame(
    workspace: &mut Workspace,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ui| workspace.navigator(ui),
    )
}

fn focus_search(ctx: &egui::Context) {
    ctx.memory_mut(|memory| memory.request_focus(search_field_id()));
}

fn has_text(shape: &egui::Shape, label: &str) -> bool {
    match shape {
        egui::Shape::Text(text) => text.galley.job.text == label,
        egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has_text(shape, label)),
        _ => false,
    }
}

#[test]
fn psrf_t01_edits_leave_membership_stale_until_return() {
    let (mut workspace, [a, b, _]) = fixture();
    workspace.start_project_search("comet".into(), options());
    body(&mut workspace, a, "quiet");
    body(&mut workspace, b, "comet");
    assert_eq!(members(&workspace), [a]);

    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        assert!(workspace.open_project_search_result(ui.ctx(), a).is_some());
    });
    assert_eq!(workspace.selected, Some(a));
    assert_eq!(workspace.project.get(a).unwrap().text, "quiet");

    focus_search(&ctx);
    let _ = frame(&mut workspace, &ctx, vec![key(Key::Enter)]);
    assert_eq!(members(&workspace), [b]);
}

#[test]
fn psrf_t02_typing_refreshes_through_to_empty() {
    let (mut workspace, [a, b, _]) = fixture();
    workspace.search.options = options();
    let ctx = egui::Context::default();
    workspace.open_project_search_controls(&ctx);
    let _ = frame(&mut workspace, &ctx, vec![]);
    let _ = frame(&mut workspace, &ctx, vec![egui::Event::Text("com".into())]);
    assert_eq!(members(&workspace), [a, b]);
    let _ = frame(&mut workspace, &ctx, vec![egui::Event::Text("et".into())]);
    assert_eq!(members(&workspace), [a]);
    let _ = frame(
        &mut workspace,
        &ctx,
        vec![key(Key::Backspace), key(Key::Backspace)],
    );
    assert_eq!(members(&workspace), [a, b]);
    let output = frame(
        &mut workspace,
        &ctx,
        vec![
            key(Key::Backspace),
            key(Key::Backspace),
            key(Key::Backspace),
        ],
    );
    assert!(members(&workspace).is_empty());
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| has_text(&shape.shape, "0 results"))
    );
}

#[test]
fn psrf_t03_changed_titles_and_criteria_refresh_at_distinct_times() {
    let (mut workspace, [a, b, c]) = fixture();
    workspace.start_project_search(
        "comet".into(),
        SearchOptions {
            field: SearchField::Title,
            ..options()
        },
    );
    workspace.project.get_mut(a).unwrap().title = "Renamed A".into();
    workspace.project.get_mut(b).unwrap().title = "Comet B".into();
    assert_eq!(members(&workspace), [a]);
    let ctx = egui::Context::default();
    let output = frame(&mut workspace, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| has_text(&shape.shape, "Renamed A"))
    );
    submit(&mut workspace);
    assert_eq!(members(&workspace), [b]);

    body(&mut workspace, a, "a comet");
    body(&mut workspace, b, "comet");
    workspace.search.options.field = SearchField::Text;
    workspace.update_project_search(Default::default());
    assert_eq!(members(&workspace), [a, b]);

    body(&mut workspace, c, "comet");
    workspace.search.options.mode = SearchMatch::Exact;
    workspace.update_project_search(Default::default());
    assert_eq!(members(&workspace), [b, c]);

    let research = workspace.project.items[1].id;
    assert!(workspace.project.file_items(&[c], research));
    assert!(workspace.project.file_items(&[a], research));
    body(&mut workspace, a, "comet");
    assert_eq!(members(&workspace), [b, c]);
    workspace.search.options.scope = SearchScope::Research;
    workspace.update_project_search(Default::default());
    assert_eq!(members(&workspace), [c, a]);

    use scribbler::metadata::{FieldDefinition, FieldKind, FieldValue};
    let field = FieldDefinition::new("Test Search Field", FieldKind::Text);
    let field_id = field.id;
    workspace.project.metadata.fields.push(field);
    workspace
        .project
        .get_mut(b)
        .unwrap()
        .metadata
        .custom
        .insert(field_id, FieldValue::Text("comet".into()));
    workspace.start_project_search(
        "comet".into(),
        SearchOptions {
            field: SearchField::Custom(field_id),
            ..options()
        },
    );
    assert_eq!(members(&workspace), [b]);
    workspace.project.metadata.fields.clear();
    workspace.reconcile_project_search_field();
    workspace.update_project_search(Default::default());
    assert_eq!(workspace.search.options.field, SearchField::All);
    assert_eq!(members(&workspace), [b, c, a]);
    submit(&mut workspace);
    assert_eq!(members(&workspace), [b, c, a]);
}

#[test]
fn psrf_t04_sort_rearranges_without_refreshing() {
    let (mut workspace, [a, b, c]) = fixture();
    body(&mut workspace, b, "comet");
    workspace.start_project_search(
        "comet".into(),
        SearchOptions {
            order: SearchOrder::TitleAscending,
            ..options()
        },
    );
    assert_eq!(members(&workspace), [b, a]);
    body(&mut workspace, a, "quiet");
    body(&mut workspace, c, "comet");
    workspace.search.options.order = SearchOrder::TitleDescending;
    workspace.update_project_search(Default::default());
    assert_eq!(members(&workspace), [a, b]);
    submit(&mut workspace);
    assert_eq!(members(&workspace), [c, b]);
}

#[test]
fn psrf_t05_permanent_deletion_refreshes_with_selection_and_find_preserved() {
    let (mut workspace, [a, b, c]) = fixture();
    body(&mut workspace, b, "comet");
    workspace.start_project_search(
        "comet".into(),
        SearchOptions {
            mode: SearchMatch::Regex,
            ..options()
        },
    );
    workspace.open_in_pane(Some(b), false);
    workspace.find.seed_literal("shared Find");
    body(&mut workspace, c, "comet");
    assert!(workspace.project.trash(&[a]));
    assert_eq!(members(&workspace), [b, a]);
    workspace.purge_confirmed_trash(crate::TrashPrompt::Selected(vec![a]));
    assert_eq!(members(&workspace), [b, c]);
    assert_eq!(workspace.selected, Some(b));
    assert_eq!(workspace.find.test_query(), "shared Find");

    for exclude_trash in [false, true] {
        let (mut workspace, [a, b, _]) = fixture();
        workspace.start_project_search(
            "comet".into(),
            SearchOptions {
                mode: SearchMatch::Regex,
                exclude_trash,
                ..options()
            },
        );
        workspace.open_in_pane(Some(a), false);
        assert!(workspace.project.trash(&[a]));
        eprintln!(
            "Exclude Trash {exclude_trash}, before Return: {:?}, selected {:?}",
            members(&workspace),
            workspace.selected
        );
        submit(&mut workspace);
        if exclude_trash {
            assert!(members(&workspace).is_empty());
        } else {
            assert_eq!(members(&workspace), [a]);
        }
        assert_ne!(workspace.selected, Some(b));
        eprintln!(
            "Exclude Trash {exclude_trash}, after Return: {:?}, selected {:?}",
            members(&workspace),
            workspace.selected
        );
    }
}

#[test]
fn psrf_t06_named_submit_stays_active_and_options_persist() {
    let (mut workspace, [a, b, c]) = fixture();
    let id = named(&mut workspace, options());
    body(&mut workspace, b, "comet");
    body(&mut workspace, c, "COMET");
    assert_eq!(members(&workspace), [a]);
    submit(&mut workspace);
    assert_eq!(workspace.sidebar_search_collection(), Some(id));
    assert_eq!(members(&workspace), [a, b, c]);
    workspace.search.options.case_sensitive = true;
    workspace.update_project_search(Default::default());
    assert_eq!(members(&workspace), [a, b]);
    workspace.set_sidebar_collection(Some(SEARCH_RESULTS));
    workspace.activate_saved_search(id);
    assert!(workspace.search.options.case_sensitive);
    assert_eq!(workspace.search.query, "comet");
    assert_eq!(members(&workspace), [a, b]);
}

#[test]
fn psrf_t07_builtin_and_named_criteria_survive_switch_restart_and_reset() {
    let (mut workspace, [_, b, _]) = fixture();
    body(&mut workspace, b, "orbit");
    workspace.start_project_search("compass".into(), options());
    let named_options = SearchOptions {
        mode: SearchMatch::Exact,
        case_sensitive: true,
        ..Default::default()
    };
    let id = named(&mut workspace, named_options.clone());
    workspace.search.query = "orbit".into();
    workspace.update_project_search(Default::default());
    assert_eq!(workspace.sidebar_search_collection(), Some(SEARCH_RESULTS));
    assert_eq!(workspace.search.options, named_options);
    assert_eq!(members(&workspace), [b]);

    let path = std::env::current_dir()
        .unwrap()
        .join(format!("search-refresh-{}.scbr", Uuid::new_v4()));
    assert!(workspace.save_project_at(path.clone(), false, false));
    let project = Project::read(&path).unwrap();
    let mut reopened = Workspace::blank();
    reopened.load(project, path.clone());
    std::fs::remove_file(path).unwrap();
    eprintln!(
        "Reopen sidebar collection {:?}",
        reopened.sidebar_search_collection()
    );
    reopened.set_sidebar_collection(Some(SEARCH_RESULTS));
    assert_eq!(reopened.search.query, "orbit");
    assert_eq!(reopened.search.options, named_options);
    reopened.activate_saved_search(id);
    assert_eq!(reopened.search.query, "comet");
    assert_eq!(reopened.search.options, named_options);
    reopened.update_project_search(SearchControls {
        reset: true,
        ..Default::default()
    });
    assert_eq!(reopened.sidebar_search_collection(), Some(SEARCH_RESULTS));
    assert_eq!(reopened.search.options, SearchOptions::factory());
    assert_eq!(reopened.search.query, "orbit");
    reopened.activate_saved_search(id);
    assert_eq!(reopened.search.query, "comet");
    assert_eq!(reopened.search.options, named_options);
}

fn group(workspace: &Workspace, second: bool) -> Vec<Uuid> {
    workspace
        .collection_print_scope(second)
        .map_or_else(Vec::new, |scope| scope.ids)
}

#[test]
fn psrf_t08_builtin_group_reopens_and_replays_without_changing_sidebar_or_find() {
    let (mut workspace, [a, b, c]) = fixture();
    workspace.start_project_search("comet".into(), options());
    workspace.find.seed_literal("shared Find");
    workspace.open_sidebar_search_group();
    assert_eq!(
        workspace.collection_location(false).unwrap().primary,
        SEARCH_RESULTS
    );
    assert_eq!(group(&workspace, false), [a]);

    body(&mut workspace, a, "quiet");
    body(&mut workspace, b, "comet");
    workspace.open_sidebar_search_group();
    assert_eq!(group(&workspace, false), [b]);
    assert_eq!(members(&workspace), [a]);

    body(&mut workspace, c, "comet");
    workspace.open_in_pane(Some(a), false);
    workspace.step_pane_history(false, false);
    assert_eq!(group(&workspace, false), [b, c]);
    assert_eq!(members(&workspace), [a]);
    assert_eq!(workspace.find.test_query(), "shared Find");
}

#[test]
fn psrf_t09_named_group_refreshes_in_each_split_and_can_be_empty() {
    let (mut workspace, [a, b, c]) = fixture();
    let id = named(&mut workspace, options());
    workspace.find.seed_literal("shared Find");

    for second in [false, true] {
        let (previous, next) = if second { (b, a) } else { (a, b) };
        if second {
            workspace.open_in_pane(Some(c), true);
            workspace.collections.routing = SidebarRouting::Other;
        }
        workspace.open_sidebar_search_group();
        assert_eq!(workspace.collection_location(second).unwrap().primary, id);
        assert_eq!(group(&workspace, second), [previous]);
        body(&mut workspace, previous, "quiet");
        body(&mut workspace, next, "comet");
        workspace.open_in_pane(Some(c), second);
        workspace.step_pane_history(second, false);
        assert_eq!(group(&workspace, second), [next]);

        body(&mut workspace, next, "quiet");
        workspace.open_sidebar_search_group();
        assert!(group(&workspace, second).is_empty());
        assert_eq!(workspace.find.test_query(), "shared Find");
        assert_eq!(members(&workspace), [a]);
        body(&mut workspace, next, "comet");
    }
}

#[test]
fn psdq_t08_date_search_options_replace_query_and_focus_argument() {
    fn position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| position(shape, label)),
            _ => None,
        }
    }

    fn locate(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output
            .shapes
            .iter()
            .find_map(|shape| position(&shape.shape, label))
    }

    fn click(
        workspace: &mut Workspace,
        ctx: &egui::Context,
        at: egui::Pos2,
        button: egui::PointerButton,
    ) -> egui::FullOutput {
        frame(workspace, ctx, vec![egui::Event::PointerMoved(at)]);
        let event = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(workspace, ctx, vec![event(true)]);
        frame(workspace, ctx, vec![event(false)]);
        frame(workspace, ctx, vec![])
    }

    use scribbler::project::ItemTimestamp::Imported;

    for (label, prefix, expected_index) in [
        ("Search Created Dates", "cdate:", 0),
        ("Search Modified Dates", "mdate:", 1),
    ] {
        let (mut workspace, ids) = fixture();
        let early = Some(Imported("2024-07-01T12:00:00Z".into()));
        let late = Some(Imported("2025-07-01T12:00:00Z".into()));
        let a = workspace.project.get_mut(ids[0]).unwrap();
        a.created_at.clone_from(&early);
        a.modified_at.clone_from(&late);
        let b = workspace.project.get_mut(ids[1]).unwrap();
        b.created_at.clone_from(&late);
        b.modified_at.clone_from(&early);
        let c = workspace.project.get_mut(ids[2]).unwrap();
        c.created_at = late.clone();
        c.modified_at = late;
        workspace.start_project_search("comet".into(), options());

        let ctx = egui::Context::default();
        let output = frame(&mut workspace, &ctx, vec![]);
        let options = locate(&output, "Search Options").expect("search options");
        let output = click(&mut workspace, &ctx, options, egui::PointerButton::Primary);
        let dates = locate(&output, "Search Dates").expect("date search submenu");
        let output = click(&mut workspace, &ctx, dates, egui::PointerButton::Primary);
        let choice = locate(&output, label).unwrap_or_else(|| panic!("missing menu item {label}"));
        click(&mut workspace, &ctx, choice, egui::PointerButton::Primary);
        assert_eq!(workspace.search.query, prefix);
        assert!(ctx.memory(|memory| memory.has_focus(search_field_id())));
        assert!(members(&workspace).is_empty());

        frame(&mut workspace, &ctx, vec![egui::Event::Text("2024".into())]);
        assert_eq!(workspace.search.query, format!("{prefix}2024"));
        assert_eq!(members(&workspace), [ids[expected_index]]);
    }
}

#[test]
fn pstm_t03_list_rename_refresh_keeps_displayed_query() {
    use scribbler::metadata::{Choice, FieldDefinition, FieldKind, FieldValue};

    let (mut workspace, [a, ..]) = fixture();
    let mut stage = FieldDefinition::new("Stage", FieldKind::List);
    let ready = Choice::new("Révision");
    let choice = ready.id;
    stage.options.push(ready);
    workspace
        .project
        .get_mut(a)
        .unwrap()
        .metadata
        .set(&stage, Some(FieldValue::List(choice)));
    let field = SearchField::Custom(stage.id);
    workspace.project.metadata.fields.push(stage);
    workspace.start_project_search(
        "Révision".into(),
        SearchOptions {
            field,
            mode: SearchMatch::ExactPhrase,
            ..options()
        },
    );
    assert_eq!(members(&workspace), [a]);

    workspace.project.metadata.fields[0].options[0].name = "Ready".into();
    assert_eq!(members(&workspace), [a]);
    submit(&mut workspace);
    assert!(members(&workspace).is_empty());
    assert_eq!(workspace.search.result_query(), "Révision");

    workspace.search.query = "Ready".into();
    submit(&mut workspace);
    assert_eq!(members(&workspace), [a]);
    assert_eq!(workspace.search.result_query(), "Ready");
}

#[test]
fn pstm_t06_search_in_menu_combines_fields_with_modifier_click() {
    fn position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| position(shape, label)),
            _ => None,
        }
    }

    let due = SearchField::Custom(Uuid::new_v4());
    let clue = SearchField::Custom(Uuid::new_v4());
    let items = [(due, "Due"), (clue, "Clue"), (SearchField::All, "All")];
    let ctx = egui::Context::default();
    let mut options = SearchOptions {
        field: due,
        ..options()
    };

    let draw = |options: &mut SearchOptions, events, modifiers| {
        ctx.run_ui(
            egui::RawInput {
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                search_in_menu(ui, options, &items);
            },
        )
    };
    let click = |options: &mut SearchOptions, label, modifiers| {
        let frame = draw(options, vec![], modifiers);
        let at = frame
            .shapes
            .iter()
            .find_map(|shape| position(&shape.shape, label))
            .unwrap_or_else(|| panic!("missing {label}"));
        draw(options, vec![egui::Event::PointerMoved(at)], modifiers);
        for pressed in [true, false] {
            draw(
                options,
                vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                }],
                modifiers,
            );
        }
    };

    click(&mut options, "Due", egui::Modifiers::NONE);
    click(&mut options, "Clue", egui::Modifiers::ALT);
    assert_eq!(options.fields().collect::<Vec<_>>(), [due, clue]);
    click(&mut options, "Metadata", egui::Modifiers::NONE);
    click(&mut options, "Clue", egui::Modifiers::MAC_CMD);
    assert_eq!(options.fields().collect::<Vec<_>>(), [due]);
    click(&mut options, "Due", egui::Modifiers::NONE);
    click(&mut options, "Clue", egui::Modifiers::ALT);
    click(&mut options, "Metadata", egui::Modifiers::NONE);
    click(&mut options, "All", egui::Modifiers::ALT);
    assert_eq!(options.fields().collect::<Vec<_>>(), [SearchField::All]);
    assert!(options.additional_fields.is_empty());
}
