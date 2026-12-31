use super::*;
use crate::{BinderDrop, TreeAction, Workspace};
use egui::{Event, Key, Modifiers, Pos2};
use scribbler::project::Kind;

struct Fixture {
    ctx: egui::Context,
    workspace: Workspace,
    group: Uuid,
    a: Uuid,
    b: Uuid,
    nested: Uuid,
    c: Uuid,
    outside: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        workspace.startup = false;
        let group = workspace.project.items[0].id;
        let a = Item::new("A plain", Kind::Text);
        let b = Item::new("B match", Kind::Text);
        let c = Item::new("C match", Kind::Text);
        let mut nested = Item::new("Nested", Kind::Folder);
        let outside = Item::new("Outside match", Kind::Text);
        let ids = (a.id, b.id, nested.id, c.id, outside.id);
        nested.children.push(c);
        workspace.project.items[0].children = vec![a, b, nested];
        workspace.project.items[1].children = vec![outside];
        workspace.open_in_pane(Some(group), false);
        workspace.cards = false;
        workspace.continuous[0] = false;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        Self {
            ctx,
            workspace,
            group,
            a: ids.0,
            b: ids.1,
            nested: ids.2,
            c: ids.3,
            outside: ids.4,
        }
    }

    fn frame(
        &mut self,
        events: Vec<Event>,
        draw: impl FnMut(&mut egui::Ui, &mut Workspace),
    ) -> egui::FullOutput {
        let mut draw = draw;
        let modifiers = events.iter().rev().find_map(|event| match event {
            Event::PointerButton { modifiers, pressed: true, .. } => Some(*modifiers),
            _ => None,
        });
        self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(1250.0, 850.0),
                )),
                events,
                modifiers: modifiers.unwrap_or_default(),
                ..Default::default()
            },
            |ui| draw(ui, &mut self.workspace),
        )
    }

    fn draw(&mut self, events: Vec<Event>) -> (egui::FullOutput, BoardOutcome) {
        let group = self.group;
        let mut outcome = None;
        let output = self.frame(events, |ui, workspace| {
            outcome = Some(workspace.board.draw(
                ui,
                &mut workspace.project,
                group,
                false,
                false,
                &mut workspace.preferences.group_filter_defaults,
            ));
        });
        (output, outcome.unwrap())
    }

    fn click(&mut self, label: &str, index: usize) -> BoardOutcome {
        if matches!(label, "Show Synopses" | "Show Title Icons" | "Fixed Row Height") {
            self.click("Outline Display Options", index);
        }
        self.draw(Vec::new());
        let (output, _) = self.draw(Vec::new());
        let pos = position(&output, label, index);
        self.draw(vec![Event::PointerMoved(pos), button(pos, true)]);
        self.draw(vec![button(pos, false)]).1
    }

    fn filter(&mut self, query: &str) -> BoardOutcome {
        self.workspace.board.request_find(false);
        self.draw(Vec::new());
        self.draw(vec![Event::Text(query.into())]).1
    }

    fn selection(&self, secondary: bool) -> Vec<Uuid> {
        self.workspace
            .board
            .duplicate_selection(self.group, secondary)
    }

    fn preselect(&mut self, id: Uuid) {
        self.workspace
            .board
            .groups
            .entry((self.group, false))
            .or_default()
            .selection = vec![id];
    }
}

fn positions(output: &egui::FullOutput, label: &str) -> Vec<Pos2> {
    if matches!(label, "Columns" | "Outline Display Options") {
        let mut matches: Vec<_> = output.platform_output.accesskit_update.as_ref()
            .into_iter().flat_map(|update| &update.nodes)
            .filter(|(_, node)| node.label() == Some(label))
            .filter_map(|(_, node)| node.bounds())
            .map(|bounds| egui::pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32))
            .collect();
        matches.sort_by(|left, right| left.x.total_cmp(&right.x));
        return matches;
    }
    fn find(shape: &egui::Shape, label: &str, matches: &mut Vec<Pos2>) {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                matches.push(text.visual_bounding_rect().center());
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| find(shape, label, matches)),
            _ => {}
        }
    }
    let mut matches = Vec::new();
    for shape in &output.shapes {
        find(&shape.shape, label, &mut matches);
    }
    matches
}

fn position(output: &egui::FullOutput, label: &str, index: usize) -> Pos2 {
    *positions(output, label)
        .get(index)
        .unwrap_or_else(|| panic!("Missing {label} #{index}"))
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn rows(outcome: &BoardOutcome) -> &[Uuid] {
    &outcome.collection.as_ref().unwrap().display_order
}

#[test]
fn e_ofl_01_find_focus_flat_results_and_return_selection() {
    let mut app = Fixture::new();
    let mut frame = eframe::Frame::_new_kittest();
    let run = |app: &mut Fixture, frame: &mut eframe::Frame, events| {
        app.frame(events, |ui, workspace| {
            eframe::App::ui(workspace, ui, frame)
        })
    };
    let click = |app: &mut Fixture, frame: &mut eframe::Frame, label, index| {
        let output = run(app, frame, Vec::new());
        let pos = position(&output, label, index);
        run(
            app,
            frame,
            vec![Event::PointerMoved(pos), button(pos, true)],
        );
        run(app, frame, vec![button(pos, false)]);
    };
    click(&mut app, &mut frame, "Select", 0);
    assert_eq!(app.selection(false), [app.a]);
    app.frame(vec![key(Key::F, Modifiers::COMMAND)], |ui, workspace| {
        eframe::App::ui(workspace, ui, &mut frame);
    });
    assert!(app.workspace.board.panes[0].filter.open);
    app.frame(vec![Event::Text("match".into())], |ui, workspace| {
        eframe::App::ui(workspace, ui, &mut frame);
    });
    assert_eq!(app.workspace.board.panes[0].filter.query, "match");
    assert_eq!(
        app.workspace.board.groups[&(app.group, false)].merge_order,
        [app.b, app.c]
    );
    app.frame(vec![key(Key::Enter, Modifiers::NONE)], |ui, workspace| {
        eframe::App::ui(workspace, ui, &mut frame);
    });
    assert_eq!(app.selection(false), [app.b]);

    click(&mut app, &mut frame, "Done", 0);
    click(&mut app, &mut frame, "Edit", 0);
    click(&mut app, &mut frame, "Find", 0);
    let output = run(&mut app, &mut frame, Vec::new());
    let menu_filter = position(&output, "Filter", 0);
    run(
        &mut app,
        &mut frame,
        vec![Event::PointerMoved(menu_filter), button(menu_filter, true)],
    );
    run(&mut app, &mut frame, vec![button(menu_filter, false)]);
    assert!(app.workspace.board.panes[0].filter.open);
    run(&mut app, &mut frame, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.selection(false), [app.b]);

    let mut app = Fixture::new();
    let filtered = app.filter("match");
    assert_eq!(rows(&filtered), &[app.b, app.c]);
    app.click("Select", 1);
    app.workspace.board.request_find(false);
    app.draw(Vec::new());
    let entered = app.draw(vec![key(Key::Enter, Modifiers::NONE)]).1;
    assert_eq!(entered.focus_result, Some(app.c));
    assert_eq!(app.selection(false), [app.c]);
}

#[test]
fn group_views_a02_close_reveals_result_or_restores_pre_filter_selection() {
    let mut app = Fixture::new();
    app.preselect(app.a);
    assert_eq!(rows(&app.filter("match")), &[app.b, app.c]);
    app.click("Select", 1);
    let closed = app.click("Done", 0);
    assert_eq!(rows(&closed), &[app.a, app.b, app.nested, app.c]);
    assert_eq!(app.selection(false), [app.c]);
    assert_eq!(closed.focus_result, Some(app.c));

    let mut app = Fixture::new();
    app.preselect(app.a);
    assert!(rows(&app.filter("no such match")).is_empty());
    let closed = app.click("Done", 0);
    assert_eq!(rows(&closed), &[app.a, app.b, app.nested]);
    assert_eq!(app.selection(false), [app.a]);
}

#[test]
fn e_ofl_03_escape_clear_button_and_additional_criteria() {
    for use_button in [false, true] {
        let mut app = Fixture::new();
        app.preselect(app.a);
        app.filter("zero");
        let cleared = if use_button {
            app.click("Clear", 0)
        } else {
            app.draw(vec![key(Key::Escape, Modifiers::NONE)]).1
        };
        let pane = &app.workspace.board.panes[0];
        assert!(pane.filter.open);
        assert!(pane.filter.query.is_empty());
        assert_eq!(rows(&cleared), &[app.a, app.b, app.nested]);
        assert_eq!(
            app.workspace.board.groups[&(app.group, false)].pre_filter_selection,
            Some(vec![app.a])
        );
        let closed = app.draw(vec![key(Key::Escape, Modifiers::NONE)]).1;
        assert!(!app.workspace.board.panes[0].filter.open);
        assert_eq!(rows(&closed), &[app.a, app.b, app.nested]);
        assert_eq!(app.selection(false), [app.a]);
    }
    let mut app = Fixture::new();
    app.workspace.project.get_mut(app.b).unwrap().included = false;
    app.filter("zero");
    app.workspace.board.panes[0].filter.compile = FilterChoice::Exclude;
    app.click("Additional Criteria", 0);
    let cleared = app.click("Clear", 0);
    assert!(cleared.filtered);
    assert_eq!(rows(&cleared), &[app.b]);
    app.draw(vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!app.workspace.board.panes[0].filter.open);
}

#[test]
fn e_ofl_04_split_query_criteria_selection_and_scope_are_independent() {
    let mut app = Fixture::new();
    let group = app.group;
    let research = app.workspace.project.items[1].id;
    let draw = |app: &mut Fixture, right_group, cards, events| {
        let mut outcomes = None;
        let output = app.frame(events, |ui, workspace| {
            ui.columns(2, |panes| {
                let mut outcomes_in_frame = Vec::new();
                for (index, pane) in panes.iter_mut().enumerate() {
                    outcomes_in_frame.push(workspace.board.draw(
                        pane,
                        &mut workspace.project,
                        if index == 0 { group } else { right_group },
                        index == 1,
                        index == 1 && cards,
                        &mut workspace.preferences.group_filter_defaults,
                    ));
                }
                outcomes = Some(outcomes_in_frame);
            });
        });
        (output, outcomes.unwrap())
    };
    let click = |app: &mut Fixture, label| {
        let pos = position(&draw(app, group, false, Vec::new()).0, label, 1);
        draw(
            app,
            group,
            false,
            vec![Event::PointerMoved(pos), button(pos, true)],
        );
        draw(app, group, false, vec![button(pos, false)]);
    };

    app.preselect(app.b);
    app.workspace.board.panes[0].filter.query = "B match".into();
    app.workspace.board.request_find(false);
    draw(&mut app, group, false, Vec::new());
    app.workspace.board.panes[1].filter.query = "C match".into();
    app.workspace.board.panes[1].filter.additional = true;
    app.workspace.board.panes[1].filter.draft = FilterChoice::Include;
    app.workspace.board.request_find(true);
    let (_, outcomes) = draw(&mut app, group, false, vec![]);
    assert_eq!(rows(&outcomes[0]), &[app.b]);
    assert_eq!(rows(&outcomes[1]), &[app.c]);
    click(&mut app, "Done");
    app.workspace.board.request_find(true);
    let (_, outcomes) = draw(&mut app, group, false, vec![]);
    assert_eq!(rows(&outcomes[1]), &[app.c]);
    assert_eq!(app.workspace.board.panes[1].filter.query, "C match");
    assert!(app.workspace.board.panes[1].filter.additional);
    click(&mut app, "Clear");
    click(&mut app, "Done");
    app.workspace.board.request_find(true);
    let (_, outcomes) = draw(&mut app, group, false, vec![]);
    assert!(app.workspace.board.panes[1].filter.query.is_empty());
    assert!(outcomes[1].filtered);
    draw(&mut app, research, false, vec![]);
    assert!(!app.workspace.board.panes[1].filter.open);
    app.workspace.board.request_find(true);
    draw(&mut app, research, false, vec![]);
    draw(&mut app, research, true, vec![]);
    assert!(!app.workspace.board.panes[1].filter.open);
    assert_eq!(app.workspace.board.panes[0].filter.query, "B match");
    assert!(!app.workspace.board.panes[0].filter.additional);
    assert_eq!(app.selection(false), [app.b]);
}

#[test]
fn e_ofl_05_creation_relative_move_and_between_row_drop() {
    let mut app = Fixture::new();
    let group = app.group;
    let b = app.b;
    let mut order = vec![app.a, app.b, app.nested];
    let binder_order = |app: &Fixture| -> Vec<_> {
        app.workspace
            .project
            .get(group)
            .unwrap()
            .children
            .iter()
            .map(|item| item.id)
            .collect()
    };
    app.click("Select", 1);
    let movement = [key(Key::ArrowUp, Modifiers::CTRL | Modifiers::COMMAND)];
    let moved = app.draw(movement.to_vec()).1.action.unwrap();
    assert!(matches!(moved, TreeAction::MoveByKeyboard(id, -1) if id == b));
    app.workspace.apply_board_action(moved, false);
    order.swap(0, 1);
    assert_eq!(binder_order(&app), order);
    app.filter("match");
    app.click("Select", 0);
    assert!(app.draw(movement.to_vec()).1.action.is_none());
    app.workspace.apply_tree_action(TreeAction::CreateChild(group));
    assert_eq!(binder_order(&app), order);
    let drag = |app: &mut Fixture, destination_offset| {
        let output = app.draw(vec![]).0;
        let from = position(&output, "Select", 0);
        let to = position(&output, "Select", 1) + egui::vec2(0.0, destination_offset);
        app.draw(vec![Event::PointerMoved(from), button(from, true)]);
        app.draw(vec![Event::PointerMoved(to)]);
        app.draw(vec![button(to, false)]).1.action
    };
    assert!(drag(&mut app, 7.0).is_none());
    assert_eq!(binder_order(&app), order);
    assert!(
        matches!(drag(&mut app, 0.0), Some(TreeAction::DropItems(ids, target, BinderDrop::Into, _)) if ids == [b] && target == app.c)
    );
    app.click("Done", 0);
    let drop = drag(&mut app, 7.0).unwrap();
    assert!(
        matches!(&drop, TreeAction::DropItems(ids, target, BinderDrop::After, _) if ids == &[b] && *target == app.a)
    );
    app.workspace.apply_board_action(drop, false);
    order.swap(0, 1);
    assert_eq!(binder_order(&app), order);
    app.workspace.apply_tree_action(TreeAction::CreateChild(group));
    assert!(
        app.workspace
            .project
            .get(app.workspace.selected.unwrap())
            .is_some_and(|item| item.title == "Untitled Text")
    );
}

#[test]
fn e_ofl_06_refresh_and_membership_changes_use_current_project() {
    let mut app = Fixture::new();
    assert!(rows(&app.filter("not found")).is_empty());
    let output = app.draw(Vec::new()).0;
    position(&output, "No matching items in this group.", 0);
    assert!(rows(&app.click("Refresh", 0)).is_empty());
    app.click("Clear", 0);
    app.draw(vec![Event::Text("match".into())]);
    app.click("Select", 1);
    app.workspace.secondary = Some(app.b);
    app.workspace.project.get_mut(app.b).unwrap().title = "Now plain".into();
    let (_, updated) = app.draw(Vec::new());
    assert_eq!(rows(&updated), &[app.c]);
    let refreshed = app.click("Refresh", 0);
    assert_eq!(rows(&refreshed), &[app.c]);
    assert_eq!(app.selection(false), [app.c]);

    let new = Item::new("New match", Kind::Text);
    let id = new.id;
    assert!(app.workspace.project.insert(new, app.group, None));
    assert_eq!(rows(&app.draw(Vec::new()).1), &[app.c, id]);
    assert!(app.workspace.project.trash(&[app.c]));
    assert_eq!(rows(&app.draw(Vec::new()).1), &[id]);
    assert!(app.selection(false).is_empty());
}

#[test]
fn e_ofl_07_collection_uses_current_members_and_restores_all_on_close() {
    let mut app = Fixture::new();
    let id = Uuid::new_v4();
    let members = [app.a, app.c];
    let mut arrangement = CardArrangement::Linear;
    let mut selected = vec![app.a];
    let mut draw = |app: &mut Fixture, events| {
        let mut outcome = None;
        let output = app.frame(events, |ui, workspace| {
            outcome = Some(workspace.board.draw_collection(
                ui,
                &mut workspace.project,
                CollectionBoard {
                    id,
                    members: &members,
                    selected: &selected,
                    secondary: false,
                    cards: false,
                    editable: true,
                    arrangement: &mut arrangement,
                },
                &mut workspace.preferences.group_filter_defaults,
            ));
        });
        let outcome = outcome.unwrap();
        if let Some(selection) = &outcome.collection.as_ref().unwrap().restored_selection {
            selected.clone_from(selection);
        }
        (output, outcome)
    };
    assert_eq!(rows(&draw(&mut app, Vec::new()).1), &members);
    app.workspace.board.request_find(false);
    draw(&mut app, Vec::new());
    let (output, filtered) = draw(&mut app, vec![Event::Text("match".into())]);
    assert_eq!(rows(&filtered), &[app.c]);
    assert!(!rows(&filtered).contains(&app.outside));
    let done = position(&output, "Done", 0);
    draw(
        &mut app,
        vec![Event::PointerMoved(done), button(done, true)],
    );
    let closed = draw(&mut app, vec![button(done, false)]).1;
    assert_eq!(rows(&closed), &members);
    assert_eq!(closed.collection.unwrap().selected, vec![app.a]);
}

#[test]
fn ocount_grid_shows_independent_columns_and_totals_for_collapsed_descendants() {
    let mut fixture = Fixture::new();
    let mut grandchild = Item::new("Hidden descendant", Kind::Text);
    grandchild.text = "one two three four five six".into();
    let child = fixture.workspace.project.get_mut(fixture.c).unwrap();
    child.included = false;
    child.text = "three four five".into();
    child.children.push(grandchild);
    fixture
        .workspace
        .project
        .get_mut(fixture.nested)
        .unwrap()
        .text = "one two".into();
    fixture
        .workspace
        .project
        .group_views
        .outline_columns
        .targets = false;
    fixture.workspace.project.group_views.outline_count_columns[0] = OutlineCountColumns {
        words: true,
        characters: true,
        total_words: true,
        total_characters: true,
    };
    fixture.workspace.board.compile_only_counts = Some(false);
    fixture.draw(Vec::new());
    for (compile_only, counts) in [
        (false, ["2", "7", "11", "49"]),
        (true, ["2", "7", "8", "34"]),
    ] {
        fixture.workspace.board.compile_only_counts = Some(compile_only);
        let (primary, _) = fixture.draw(Vec::new());
        let headings = OutlineCountColumns::HEADINGS.map(|label| position(&primary, label, 0).x);
        assert!(headings.windows(2).all(|pair| pair[0] < pair[1]));
        let cells = counts.map(|value| position(&primary, value, 0).x);
        assert!(cells.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(positions(&primary, "Hidden descendant").is_empty());
        assert!(positions(&primary, "C match").is_empty());
    }

    let group = fixture.group;
    let secondary = fixture.frame(Vec::new(), |ui, workspace| {
        workspace.board.draw(
            ui,
            &mut workspace.project,
            group,
            true,
            false,
            &mut workspace.preferences.group_filter_defaults,
        );
    });
    for label in OutlineCountColumns::HEADINGS {
        assert!(positions(&secondary, label).is_empty());
    }

    let columns = &mut fixture.workspace.project.group_views.outline_count_columns[0];
    columns.total_words = false;
    columns.characters = false;
    let (primary, _) = fixture.draw(Vec::new());
    assert!(positions(&primary, "Total Words").is_empty());
    assert!(positions(&primary, "Characters").is_empty());
    position(&primary, "Words", 0);
    position(&primary, "Total Characters", 0);
}

#[test]
fn group_outline_synopses_and_centering_stay_in_the_chosen_pane() {
    let mut app = Fixture::new();
    let title = "A & <B> \"C\"";
    let item = app.workspace.project.get_mut(app.a).unwrap();
    item.title = title.into();
    item.synopsis = Some("Café".into());
    app.workspace
        .project
        .get_mut(app.group)
        .unwrap()
        .children
        .pop();
    app.workspace.project.items[1].children.clear();
    let research = app.workspace.project.items[1].id;
    let draft = app.group;
    app.workspace.project.group_views.outline_columns.targets = false;
    let draw = |app: &mut Fixture, events| {
        app.frame(events, |ui, workspace| {
            ui.columns(2, |panes| {
                for (index, pane) in panes.iter_mut().enumerate() {
                    workspace.board.draw(
                        pane,
                        &mut workspace.project,
                        if index == 0 { research } else { draft },
                        index == 1,
                        false,
                        &mut workspace.preferences.group_filter_defaults,
                    );
                }
            });
        })
    };
    let click = |app: &mut Fixture, text, index| {
        draw(app, vec![]);
        let opener = position(&draw(app, vec![]), "Outline Display Options", index);
        draw(app, vec![Event::PointerMoved(opener), button(opener, true)]);
        draw(app, vec![button(opener, false)]);
        let pos = position(&draw(app, vec![]), text, 0);
        draw(app, vec![Event::PointerMoved(pos), button(pos, true)]);
        draw(app, vec![button(pos, false)]);
        draw(app, vec![])
    };
    let before = draw(&mut app, vec![]);
    assert_eq!(positions(&before, "Title and Synopsis").len(), 2);
    assert_eq!(positions(&before, "Label").len(), 2);
    assert_eq!(positions(&before, "Status").len(), 2);
    assert_eq!(positions(&before, "Section Type").len(), 2);
    let hidden = click(&mut app, "Show Synopses", 0);
    assert_eq!(positions(&hidden, "Title and Synopsis").len(), 1);
    assert_eq!(positions(&hidden, "Title").len(), 1);
    assert_eq!(positions(&hidden, "Café").len(), 1);
    assert_eq!(positions(&hidden, "0 items").len(), 1);
    let visible = click(&mut app, "Show Synopses", 0);
    assert_eq!(positions(&visible, "Title and Synopsis").len(), 2);

    let hidden = click(&mut app, "Show Synopses", 1);
    assert!(positions(&hidden, "Café").is_empty());
    assert_eq!(positions(&hidden, "B match").len(), 1);
    let title_before = position(&hidden, title, 0);
    let centered = click(&mut app, "Center Outliner", 1);
    assert!(position(&centered, title, 0).x > title_before.x);
    let restored = click(&mut app, "Show Synopses", 1);
    assert_eq!(positions(&restored, "Title and Synopsis").len(), 2);
    assert!(position(&restored, "Café", 0).y > position(&restored, title, 0).y);
    assert_eq!(positions(&restored, "2 items").len(), 1);
    assert!(app.workspace.board.panes[1].center_outline);
    assert!(!app.workspace.board.panes[0].center_outline);

    // Target columns make the grid wider than its split. Centering should
    // leave the heading at its ordinary origin until the columns fit again.
    app.workspace.project.group_views.outline_columns.targets = true;
    draw(&mut app, vec![]);
    let overflow = draw(&mut app, vec![]);
    let uncentered = click(&mut app, "Center Outliner", 1);
    assert_eq!(
        position(&overflow, "Title and Synopsis", 1).x,
        position(&uncentered, "Title and Synopsis", 1).x,
    );
    click(&mut app, "Center Outliner", 1);
    app.workspace.project.group_views.outline_columns.targets = false;
    draw(&mut app, vec![]);
    let fits = draw(&mut app, vec![]);
    assert!(position(&fits, "Title and Synopsis", 1).x
        > position(&uncentered, "Title and Synopsis", 1).x);
}

#[test]
fn outline_heading_sort_keeps_ties_stable_and_blanks_last_until_explicit_filing() {
    let mut app = Fixture::new();
    for (id, title) in [(app.a, "Zulu"), (app.b, "Alpha"), (app.nested, "ALPHA")] {
        app.workspace.project.get_mut(id).unwrap().title = title.into();
    }
    app.workspace.project.items[0].children.swap(0, 1);
    let blank = Item::new("", Kind::Text);
    let blank_id = blank.id;
    app.workspace.project.items[0].children.insert(0, blank);
    let binder_order = |app: &Fixture| {
        app.workspace.project.items[0].children
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>()
    };
    let order = |app: &mut Fixture| app.draw(Vec::new()).1.collection.unwrap().display_order;
    let original = [blank_id, app.b, app.a, app.nested];
    let ascending = [app.b, app.nested, app.a, blank_id];
    let descending = [app.a, app.b, app.nested, blank_id];
    assert_eq!(binder_order(&app), original);
    for (heading, expected) in [
        ("Title and Synopsis", ascending),
        ("Title and Synopsis ↑", descending),
        ("Title and Synopsis ↓", original),
    ] {
        app.click(heading, 0);
        assert_eq!(order(&mut app), expected);
        assert_eq!(binder_order(&app), original);
    }

    let path = std::env::temp_dir().join(format!("outline-sort-{}.scbr", Uuid::new_v4()));
    app.click("Title and Synopsis", 0);
    assert_eq!(order(&mut app), ascending);
    assert!(app.workspace.save_project_at(path.clone(), false, false));
    assert!(
        app.workspace
            .open_saved(Project::read(&path).unwrap(), path.clone())
    );
    assert_eq!(order(&mut app), original);

    app.click("Title and Synopsis", 0);
    app.click("Select", 0);
    let last = position(&app.draw(Vec::new()).0, "Select", ascending.len() - 1);
    let shift_click = |pressed| Event::PointerButton {
        pos: last,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::SHIFT,
    };
    app.draw(vec![Event::PointerMoved(last), shift_click(true)]);
    app.draw(vec![shift_click(false)]);
    assert_eq!(app.selection(false), ascending);
    assert!(app.click("File Selected in Display Order", 0).changed);
    assert!(app.workspace.save_project_at(path.clone(), false, false));
    let filed = Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(
        filed.items[0].children
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        ascending
    );
    assert_eq!(filed.get(app.nested).unwrap().children[0].id, app.c);
}

#[test]
fn group_outline_text_cells_commit_on_tab_and_keep_escape_local() {
    let mut app = Fixture::new();
    let field = scribbler::metadata::FieldDefinition::new("City", FieldKind::Text);
    app.workspace.project.metadata.fields.push(field.clone());
    app.workspace.project.group_views.outline_columns.custom = true;
    app.workspace.project.group_views.outline_count_columns[0].words = true;
    for (id, value) in [(app.a, "Boulder"), (app.b, "Denver")] {
        app.workspace
            .project
            .get_mut(id)
            .unwrap()
            .metadata
            .set(&field, Some(FieldValue::Text(value.into())));
    }
    app.draw(vec![]);
    let pos = position(&app.draw(vec![]).0, "A plain", 0);
    for _ in 0..2 {
        app.draw(vec![Event::PointerMoved(pos), button(pos, true)]);
        app.draw(vec![button(pos, false)]);
    }
    app.draw(vec![]);
    let command = Modifiers {
        mac_cmd: true,
        command: true,
        ..Modifiers::NONE
    };
    let send = |app: &mut Fixture, key, mods| {
        app.draw(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: mods,
        }]);
        app.draw(vec![Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: mods,
        }]);
    };
    send(&mut app, Key::A, command);
    app.draw(vec![Event::Text("New title".into())]);
    let item = |app: &Fixture, id| app.workspace.project.get(id).unwrap().clone();
    assert_eq!(item(&app, app.a).title, "A plain");
    send(&mut app, Key::Tab, Modifiers::NONE);
    assert_eq!(item(&app, app.a).title, "New title");
    send(&mut app, Key::A, command);
    app.draw(vec![Event::Text("New city".into())]);
    send(&mut app, Key::Tab, Modifiers::SHIFT);
    assert_eq!(
        item(&app, app.a).metadata.custom.get(&field.id),
        Some(&FieldValue::Text("New city".into()))
    );
    send(&mut app, Key::A, command);
    app.draw(vec![Event::Text("Cancel this".into())]);
    send(&mut app, Key::Escape, Modifiers::NONE);
    assert_eq!(item(&app, app.a).title, "New title");
    assert_eq!(item(&app, app.b).title, "B match");

    for _ in 0..24 {
        app.draw(vec![]);
    }
    // Typing leaves the caret at the right edge. Moving left first stays in
    // the title, then moving right from the edge commits and opens City.
    for _ in 0..2 {
        let pos = position(&app.draw(vec![]).0, "New title", 0);
        app.draw(vec![Event::PointerMoved(pos), button(pos, true)]);
        app.draw(vec![button(pos, false)]);
    }
    app.draw(vec![]);
    send(&mut app, Key::A, command);
    app.draw(vec![Event::Text("XY".into())]);
    send(&mut app, Key::ArrowLeft, Modifiers::NONE);
    app.draw(vec![Event::Text("-".into())]);
    send(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(item(&app, app.a).title, "New title");
    send(&mut app, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(item(&app, app.a).title, "X-Y");
    send(&mut app, Key::A, command);
    app.draw(vec![Event::Text("Arrow city".into())]);
    send(&mut app, Key::Home, Modifiers::NONE);
    send(&mut app, Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(
        item(&app, app.a).metadata.custom.get(&field.id),
        Some(&FieldValue::Text("Arrow city".into()))
    );
    send(&mut app, Key::ArrowDown, Modifiers::NONE);
    send(&mut app, Key::A, command);
    app.draw(vec![Event::Text("Next row".into())]);
    send(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(item(&app, app.b).title, "Next row");

    let path = std::env::temp_dir().join(format!("outliner-edits-{}.scbr", Uuid::new_v4()));
    assert!(app.workspace.save_project_at(path.clone(), false, false));
    let reopened = Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(reopened.get(app.a).unwrap().title, "X-Y");
    assert_eq!(
        reopened.get(app.a).unwrap().metadata.custom.get(&field.id),
        Some(&FieldValue::Text("Arrow city".into()))
    );
    assert_eq!(reopened.get(app.b).unwrap().title, "Next row");
}

#[test]
fn group_views_a03_outliner_dates_are_read_only_and_survive_reopen() {
    use scribbler::project::ItemTimestamp;
    let mut app = Fixture::new();
    let dated = app.workspace.project.get_mut(app.a).unwrap();
    dated.created_at = Some(ItemTimestamp::Imported("2018-03-04T10:00:00Z".into()));
    dated.modified_at = Some(ItemTimestamp::Imported("2020-11-12T11:00:00Z".into()));
    let undated = app.workspace.project.get_mut(app.b).unwrap();
    undated.created_at = None;
    undated.modified_at = None;

    let output = app.draw(vec![]).0;
    assert!(positions(&output, "Created Date").is_empty());
    assert!(positions(&output, "Modified Date").is_empty());
    app.click("Columns", 0);
    app.click("Created Date", 0);
    if !app
        .workspace
        .project
        .group_views
        .outline_columns
        .modified_date
    {
        if positions(&app.draw(vec![]).0, "Modified Date").is_empty() {
            app.click("Columns", 0);
        }
        app.click("Modified Date", 0);
    }
    let output = app.draw(vec![]).0;
    assert_eq!(positions(&output, "2018-03-04T10:00:00Z").len(), 1);
    assert_eq!(positions(&output, "2020-11-12T11:00:00Z").len(), 1);
    let created = position(&output, "Created Date", 0);
    let modified = position(&output, "Modified Date", 0);
    assert!(created.x < modified.x);
    if positions(&app.draw(vec![]).0, "Created Date").len() == 1 {
        app.click("Columns", 0);
    }
    let output = app.draw(vec![]).0;
    let popup = positions(&output, "Created Date")
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.y.total_cmp(&b.y))
        .unwrap().0;
    app.click("Created Date", popup);

    let path = std::env::temp_dir().join(format!("outliner-dates-{}.scbr", Uuid::new_v4()));
    assert!(app.workspace.save_project_at(path.clone(), false, false));
    let reopened = Project::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    app.workspace.load(reopened, path);
    assert!(
        !app.workspace
            .project
            .group_views
            .outline_columns
            .created_date
    );
    assert!(
        app.workspace
            .project
            .group_views
            .outline_columns
            .modified_date
    );
    let ids = [app.a, app.b];
    let output = app.frame(vec![], |ui, workspace| {
        workspace.board.draw_selection(
            ui,
            &mut workspace.project,
            &ids,
            false,
            false,
            false,
            &mut workspace.preferences.group_filter_defaults,
        );
    });
    assert!(positions(&output, "Created Date").is_empty());
    assert_eq!(positions(&output, "Modified Date").len(), 1);
    assert_eq!(positions(&output, "2020-11-12T11:00:00Z").len(), 1);
}

#[test]
fn occ_01_through_04_custom_columns_keep_split_identity_and_edit_shared_metadata() -> std::io::Result<()> {
    use scribbler::metadata::{Choice, FieldDefinition, FieldKind, FieldValue};

    let mut app = Fixture::new();
    let note = FieldDefinition::new("Editorial Note", FieldKind::Text);
    let flag = FieldDefinition::new("Approved", FieldKind::Checkbox);
    let mut date = FieldDefinition::new("Review Date", FieldKind::Date);
    date.date_display = scribbler::metadata::CustomDateDisplay::NamedMonth;
    let mut list = FieldDefinition::new("Review Phase", FieldKind::List);
    list.options = vec![Choice::new("Development"), Choice::new("Copyedit")];
    let project = &mut app.workspace.project;
    project.metadata.fields = vec![note.clone(), flag.clone(), date.clone(), list.clone()];
    let a = project.get_mut(app.a).unwrap();
    a.metadata.set(&note, Some(FieldValue::Text("First pass".into())));
    a.metadata.set(&date, Some(FieldValue::Date("2026-12-16".into())));
    a.metadata.set(&list, Some(FieldValue::List(list.options[0].id)));
    assert!(positions(&app.draw(Vec::new()).0, "Editorial Note").is_empty());

    app.click("Columns", 0);
    for label in ["Editorial Note", "Approved", "Review Date", "Review Phase"] {
        let output = app.draw(Vec::new()).0;
        if positions(&output, "Custom Columns…").is_empty() {
            app.click("Columns", 0);
        }
        assert!(app.click(label, 0).changed, "did not toggle {label}");
    }
    if positions(&app.draw(Vec::new()).0, "Custom Columns…").is_empty() {
        app.click("Columns", 0);
    }
    assert!(app.click("Custom Columns…", 0).custom_columns_settings);
    let primary = app.draw(Vec::new()).0;
    assert!(position(&primary, "Editorial Note", 0).x < position(&primary, "Approved", 0).x);
    assert!(!positions(&primary, "Development").is_empty());
    assert!(!positions(&primary, "December 16, 2026").is_empty());
    assert!(!positions(&primary, "Set Date…").is_empty());

    let header = position(&primary, "Approved", 0);
    let secondary_click = |pressed| Event::PointerButton {
        pos: header,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    app.draw(vec![Event::PointerMoved(header), secondary_click(true)]);
    app.draw(vec![secondary_click(false)]);
    assert!(app.click("Move Left", 0).changed);
    assert!(custom_columns::apply_layout(
        &mut app.workspace.project, false, custom_columns::LayoutChange::Width(flag.id, 180),
    ));
    app.draw(Vec::new());
    let primary = app.draw(Vec::new()).0;
    let header_x = position(&primary, "Approved", 0).x;
    assert!(header_x < position(&primary, "Editorial Note", 0).x);
    let checkbox = egui::pos2(header_x - 23.0, position(&primary, "First pass", 0).y);
    app.draw(vec![Event::PointerMoved(checkbox), button(checkbox, true)]);
    assert!(app.draw(vec![button(checkbox, false)]).1.custom_metadata_changed);

    // Let the preceding checkbox click fall outside egui's triple-click interval.
    for _ in 0..48 {
        app.draw(Vec::new());
    }
    let pos = position(&app.draw(Vec::new()).0, "First pass", 0);
    for _ in 0..2 {
        app.draw(vec![Event::PointerMoved(pos), button(pos, true)]);
        app.draw(vec![button(pos, false)]);
    }
    app.draw(Vec::new());
    assert!(app.workspace.board.panes[0].edit.is_some(), "custom text cell did not open");
    app.draw(vec![Event::Text(" complete".into())]);
    assert!(app.workspace.board.panes[0].edit.as_ref().unwrap().draft.contains("complete"));
    assert!(app.draw(vec![key(Key::Tab, Modifiers::NONE)]).1.custom_metadata_changed);

    app.workspace.project.group_views.outline_custom_columns[1] = Some(vec![
        scribbler::group_views::OutlineCustomColumn { field: note.id, width: 230, visible: true },
    ]);
    let group = app.group;
    let secondary = app.frame(Vec::new(), |ui, workspace| {
        workspace.board.draw(ui, &mut workspace.project, group, true, false, &mut workspace.preferences.group_filter_defaults);
    });
    assert!(!positions(&secondary, "Editorial Note").is_empty());
    assert!(positions(&secondary, "Approved").is_empty());

    let path = std::env::temp_dir().join(format!("scribbler-occ-{}.scbr", Uuid::new_v4()));
    assert!(app.workspace.save_project_at(path.clone(), false, false));
    let reopened = Project::read(&path).unwrap();
    std::fs::remove_file(path)?;
    let a = reopened.get(app.a).unwrap();
    assert_eq!(a.metadata.custom.get(&flag.id), Some(&FieldValue::Checkbox(true)));
    assert!(matches!(a.metadata.custom.get(&note.id), Some(FieldValue::Text(value)) if value.contains("complete")));
    let primary = reopened.group_views.custom_columns(&reopened.metadata.fields, false);
    assert_eq!(primary[0].field, flag.id);
    assert_eq!(primary[0].width, 180);
    let secondary = reopened.group_views.custom_columns(&reopened.metadata.fields, true);
    assert_eq!(secondary.len(), 1);
    assert_eq!(secondary[0].width, 230);

    app.workspace.project.metadata.fields[0].name = "Renamed Note".into();
    assert!(!positions(&app.draw(Vec::new()).0, "Renamed Note").is_empty());
    app.workspace.project.metadata.fields.remove(0);
    assert!(positions(&app.draw(Vec::new()).0, "Renamed Note").is_empty());
    Ok(())
}

#[test]
fn occ_05_final_custom_column_cannot_be_hidden() {
    use scribbler::{
        group_views::{OutlineColumns, OutlineCustomColumn},
        metadata::{FieldDefinition, FieldKind},
    };

    let mut app = Fixture::new();
    let field = FieldDefinition::new("Only Field", FieldKind::Text);
    let views = &mut app.workspace.project.group_views;
    views.outline_columns = OutlineColumns {
        title: false,
        label: false,
        status: false,
        section_type: false,
        targets: false,
        ..OutlineColumns::default()
    };
    views.outline_custom_columns[0] = Some(vec![OutlineCustomColumn::new(field.id)]);
    app.workspace.project.metadata.fields = vec![field.clone()];
    app.click("Columns", 0);
    assert!(!app.click("Only Field", 1).changed);
    assert!(app.workspace.project.group_views.outline_custom_columns[0]
        .as_ref().unwrap()[0].visible);
}

#[test]
fn oico_01_title_icons_are_per_pane_and_preserve_titles_selection_and_assignments() {
    use scribbler::project::DocumentIcon;

    let mut app = Fixture::new();
    let (group, first, second) = (app.group, app.a, app.b);
    app.workspace.project.get_mut(first).unwrap().icon = Some(DocumentIcon::Star);
    app.workspace.project.get_mut(second).unwrap().icon = Some(DocumentIcon::Diamond);
    for (pane, selected) in [(false, first), (true, second)] {
        app.workspace
            .board
            .groups
            .entry((group, pane))
            .or_default()
            .selection = vec![selected];
    }
    let draw = |app: &mut Fixture, events| {
        app.frame(events, |ui, workspace| {
            ui.columns(2, |panes| {
                for (index, pane) in panes.iter_mut().enumerate() {
                    workspace.board.draw(
                        pane,
                        &mut workspace.project,
                        group,
                        index == 1,
                        false,
                        &mut workspace.preferences.group_filter_defaults,
                    );
                }
            });
        })
    };
    let click_visibility = |app: &mut Fixture| {
        draw(app, vec![]);
        let opener = position(&draw(app, vec![]), "Outline Display Options", 0);
        draw(app, vec![Event::PointerMoved(opener), button(opener, true)]);
        draw(app, vec![button(opener, false)]);
        let pos = position(&draw(app, vec![]), "Show Title Icons", 0);
        draw(app, vec![Event::PointerMoved(pos), button(pos, true)]);
        draw(app, vec![button(pos, false)]);
        draw(app, vec![])
    };
    let initial = draw(&mut app, vec![]);
    for glyph in ["★", "◆"] {
        assert_eq!(positions(&initial, glyph).len(), 2);
    }
    let items = app.workspace.project.items.clone();
    let hidden = click_visibility(&mut app);
    for (title, glyph) in [("A plain", "★"), ("B match", "◆")] {
        let titles = positions(&hidden, title);
        assert_eq!(titles.len(), 2);
        let icons = positions(&hidden, glyph);
        assert_eq!(icons.len(), 1);
        assert!(icons[0].x > titles[0].x && icons[0].x < titles[1].x);
    }
    assert_eq!(app.selection(false), [first]);
    assert_eq!(app.selection(true), [second]);
    assert_eq!(app.workspace.project.items, items);

    app.workspace.project.get_mut(first).unwrap().icon = Some(DocumentIcon::Flag);
    let restored = click_visibility(&mut app);
    assert!(positions(&restored, "★").is_empty());
    assert_eq!(positions(&restored, "⚑").len(), 2);
    assert_eq!(positions(&restored, "◆").len(), 2);
}

#[test]
fn oico_02_empty_outline_keeps_title_icons_hidden_for_new_rows_after_reopen() {
    use scribbler::project::DocumentIcon;

    let mut app = Fixture::new();
    app.workspace
        .project
        .get_mut(app.group)
        .unwrap()
        .children
        .clear();
    assert!(app.click("Show Title Icons", 0).changed);
    assert_eq!(
        app.workspace.project.group_views.outline_title_icons_hidden,
        [true, false]
    );
    let path = std::env::temp_dir().join(format!(
        "scribbler-outliner-icons-{}.scbr",
        Uuid::new_v4()
    ));
    app.workspace.project.write_new(&path).unwrap();
    app.workspace.project = Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    app.workspace.board = BoardView::default();

    let mut row = Item::new("New row", Kind::Text);
    row.icon = Some(DocumentIcon::Star);
    app.workspace
        .project
        .get_mut(app.group)
        .unwrap()
        .children
        .push(row);
    let (hidden, _) = app.draw(vec![]);
    assert_eq!(positions(&hidden, "New row").len(), 1);
    assert!(positions(&hidden, "★").is_empty());
    app.click("Show Title Icons", 0);
    let (restored, _) = app.draw(vec![]);
    assert_eq!(positions(&restored, "★").len(), 1);

    app.workspace.project.group_views.outline_columns.title = false;
    assert!(!app.click("Show Title Icons", 0).changed);
    assert_eq!(
        app.workspace.project.group_views.outline_title_icons_hidden,
        [false; 2]
    );
}

#[test]
fn ofrh_01_and_02_fixed_rows_preview_wrap_and_persist_with_pane_selection() -> std::io::Result<()> {
    use scribbler::metadata::FieldDefinition;

    fn lines(output: &egui::FullOutput, label: &str) -> Option<usize> {
        fn find(shape: &egui::Shape, label: &str) -> Option<usize> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some(text.galley.rows.len()),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|shape| find(&shape.shape, label))
    }

    let mut app = Fixture::new();
    let long_synopsis = "Long first synopsis line.\nLong second synopsis line.\nLong third synopsis line.";
    let body = "Body-only preview.";
    let value = "Field first line.\nField second line.\nField third line.";
    let mut field = FieldDefinition::new("Wrapping Field", FieldKind::Text);
    field.text_display.wraps = true;
    let project = &mut app.workspace.project;
    project.metadata.fields.push(field.clone());
    project.group_views.outline_columns.targets = false;
    project.group_views.outline_custom_columns[0] =
        Some(vec![scribbler::group_views::OutlineCustomColumn::new(field.id)]);
    let first = project.get_mut(app.a).unwrap();
    first.synopsis = Some(long_synopsis.into());
    first.metadata.set(&field, Some(FieldValue::Text(value.into())));
    project.get_mut(app.b).unwrap().text = format!("\n{body}\nSecond body line.");
    app.preselect(app.b);

    let variable = app.draw(Vec::new()).0;
    assert!(positions(&variable, body).is_empty());
    assert!(lines(&variable, long_synopsis).unwrap() > 1);
    assert!(lines(&variable, value).unwrap() > 1);

    fn text_bounds(output: &egui::FullOutput, label: &str) -> egui::Rect {
        fn find(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|shape| find(&shape.shape, label)).unwrap()
    }
    let settled = app.draw(Vec::new()).0;
    assert!(text_bounds(&settled, long_synopsis).bottom() <= text_bounds(&settled, "B match").top());

    assert!(app.click("Fixed Row Height", 0).changed);
    app.draw(Vec::new());
    let fixed = app.draw(Vec::new()).0;
    assert_eq!(lines(&fixed, long_synopsis), Some(1));
    assert_eq!(lines(&fixed, body), Some(1));
    assert_eq!(lines(&fixed, value), Some(1));
    fn row_y(output: &egui::FullOutput, title: &str) -> f32 {
        fn find(shape: &egui::Shape, title: &str) -> Option<f32> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == title => Some(text.pos.y),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, title)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|shape| find(&shape.shape, title)).unwrap()
    }
    let first_gap = row_y(&fixed, "B match") - row_y(&fixed, "A plain");
    let second_gap = row_y(&fixed, "Nested") - row_y(&fixed, "B match");
    assert!((first_gap - second_gap).abs() < 0.25, "{first_gap} vs {second_gap}");
    assert_eq!(app.selection(false), [app.b]);

    let group = app.group;
    let secondary = app.frame(Vec::new(), |ui, workspace| {
        workspace.board.draw(
            ui,
            &mut workspace.project,
            group,
            true,
            false,
            &mut workspace.preferences.group_filter_defaults,
        );
    });
    assert!(lines(&secondary, long_synopsis).unwrap() > 1);

    assert!(app.click("Show Synopses", 0).changed);
    app.draw(Vec::new());
    let fixed_no_synopses = app.draw(Vec::new()).0;
    assert!(positions(&fixed_no_synopses, body).is_empty());
    assert_eq!(lines(&fixed_no_synopses, value), Some(1));
    let compact_gap = row_y(&fixed_no_synopses, "B match") - row_y(&fixed_no_synopses, "A plain");
    assert!(compact_gap < first_gap);
    assert!((compact_gap - (row_y(&fixed_no_synopses, "Nested") - row_y(&fixed_no_synopses, "B match"))).abs() < 0.25);

    let path = std::env::temp_dir().join(format!("scribbler-ofrh-{}.scbr", Uuid::new_v4()));
    assert!(app.workspace.save_project_at(path.clone(), false, false));
    let reopened = Project::read(&path).unwrap();
    std::fs::remove_file(path)?;
    assert!(reopened.group_views.outline_row_presentation[0].fixed_height);
    assert_eq!(reopened.group_views.outline_row_presentation[0].show_synopses, Some(false));
    assert_eq!(reopened.group_views.outline_row_presentation[1], Default::default());
    assert_eq!(reopened.get(app.a).unwrap().synopsis.as_deref(), Some(long_synopsis));
    assert!(reopened.get(app.b).unwrap().synopsis.is_none());

    assert!(app.click("Fixed Row Height", 0).changed);
    app.draw(Vec::new());
    let variable = app.draw(Vec::new()).0;
    assert!(lines(&variable, value).unwrap() > 1);
    assert_eq!(app.selection(false), [app.b]);
    assert_eq!(app.workspace.project.get(app.a).unwrap().metadata.custom.get(&field.id),
        Some(&FieldValue::Text(value.into())));
    Ok(())
}

#[test]
fn okch_01_and_02_keyword_modes_use_shared_colors_and_pane_local_visibility() -> std::io::Result<()> {
    fn colored_sections(output: &egui::FullOutput, colors: [Color32; 2]) -> ([usize; 2], [usize; 2]) {
        fn visit(
            shape: &egui::Shape,
            colors: [Color32; 2],
            chips: &mut [usize; 2],
            underlines: &mut [usize; 2],
        ) {
            match shape {
                egui::Shape::Rect(rect) => {
                    for (index, color) in colors.into_iter().enumerate() {
                        chips[index] += usize::from(rect.fill == color);
                    }
                }
                egui::Shape::Text(text) if text.galley.text() == "Lake, Forest" => {
                    for section in &text.galley.job.sections {
                        for (index, color) in colors.into_iter().enumerate() {
                            underlines[index] += usize::from(section.format.underline.color == color);
                        }
                    }
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        visit(shape, colors, chips, underlines);
                    }
                }
                _ => {}
            }
        }
        let mut chips = [0; 2];
        let mut underlines = [0; 2];
        for shape in &output.shapes {
            visit(&shape.shape, colors, &mut chips, &mut underlines);
        }
        (chips, underlines)
    }

    fn open_if_closed(app: &mut Fixture) {
        if positions(&app.draw(Vec::new()).0, "As Color Chips").is_empty() {
            app.click("Columns", 0);
        }
    }

    let mut app = Fixture::new();
    let organization = app.workspace.project.organization_state.get_or_insert_with(Default::default);
    let assigned = ["Lake", "Forest"];
    let colors = [[34, 151, 214], [87, 159, 67]];
    for (name, color) in assigned.into_iter().zip(colors) {
        let id = organization.create_keyword(name);
        organization.set_keyword_color(id, color).unwrap();
        organization.assign_keyword(app.a, id).unwrap();
    }
    let before = organization.clone();
    let palette = colors.map(|[red, green, blue]| Color32::from_rgb(red, green, blue));
    app.preselect(app.a);

    open_if_closed(&mut app);
    assert!(!app.click("As Color Chips", 0).changed);
    assert!(app.workspace.project.group_views.outline_keywords[0].color_chips);
    open_if_closed(&mut app);
    assert!(app.click("Keywords", 0).changed);
    open_if_closed(&mut app);
    app.click("Columns", 0);
    let chips = app.draw(Vec::new()).0;
    assert_eq!(colored_sections(&chips, palette), ([1, 1], [0, 0]));

    let group = app.group;
    let secondary = app.frame(Vec::new(), |ui, workspace| {
        workspace.board.draw(
            ui,
            &mut workspace.project,
            group,
            true,
            false,
            &mut workspace.preferences.group_filter_defaults,
        );
    });
    assert!(positions(&secondary, "Keywords").is_empty());
    assert_eq!(colored_sections(&secondary, palette), ([0, 0], [0, 0]));

    open_if_closed(&mut app);
    assert!(app.click("As Color Chips", 0).changed);
    let names = app.draw(Vec::new()).0;
    assert_eq!(positions(&names, "Lake, Forest").len(), 1);
    assert_eq!(colored_sections(&names, palette), ([0, 0], [1, 1]));
    assert_eq!(app.selection(false), [app.a]);

    open_if_closed(&mut app);
    assert!(app.click("Keywords", 1).changed);
    open_if_closed(&mut app);
    assert!(!app.click("As Color Chips", 0).changed);
    assert!(!app.workspace.project.group_views.outline_keywords[0].color_chips);
    assert!(!app.workspace.project.group_views.outline_keywords_visible(false));
    assert_eq!(app.workspace.project.organization_state.as_ref(), Some(&before));

    let path = std::env::temp_dir().join(format!("scribbler-okch-{}.scbr", Uuid::new_v4()));
    assert!(app.workspace.save_project_at(path.clone(), false, false));
    let reopened = Project::read(&path).unwrap();
    std::fs::remove_file(path)?;
    assert!(!reopened.group_views.outline_keywords_visible(false));
    assert!(!reopened.group_views.outline_keywords[0].color_chips);
    assert_eq!(reopened.group_views.outline_keywords[1], Default::default());
    assert_eq!(reopened.organization_state, Some(before));
    Ok(())
}

#[test]
fn olr_01_title_divider_defers_row_reflow_until_release_when_disabled() {
    fn divider(output: &egui::FullOutput) -> Pos2 {
        fn find(shape: &egui::Shape, heading: Pos2) -> Option<Pos2> {
            match shape {
                egui::Shape::LineSegment { points, .. }
                    if points[0].x == points[1].x
                        && points[0].x > heading.x
                        && points[0].x - heading.x < 140.0
                        && points[0].y <= heading.y
                        && points[1].y >= heading.y =>
                {
                    Some(points[0].lerp(points[1], 0.5))
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, heading)),
                _ => None,
            }
        }
        let heading = position(output, "Title and Synopsis", 0);
        output.shapes.iter().find_map(|shape| find(&shape.shape, heading)).expect("visible divider")
    }

    for defer in [false, true] {
        let mut app = Fixture::new();
        app.workspace.board.disable_live_row_resizing = defer;
        let synopsis = "Long synopsis with enough words to wrap at either width. ".repeat(5);
        app.workspace.project.get_mut(app.a).unwrap().synopsis = Some(synopsis);
        app.preselect(app.b);
        app.draw(Vec::new());
        let initial = app.draw(Vec::new()).0;
        let before = position(&initial, "B match", 0).y;
        let start = divider(&initial);
        let end = start + egui::vec2(220.0, 0.0);
        app.draw(vec![Event::PointerMoved(start), button(start, true)]);
        app.draw(vec![Event::PointerMoved(end)]);
        let (during, outcome) = app.draw(Vec::new());
        let during = position(&during, "B match", 0).y;
        assert!(!outcome.changed);
        assert_eq!(app.workspace.project.group_views.outline_title_widths, [None; 2]);
        if defer {
            assert!((during - before).abs() < 1.0, "{during} vs {before}");
        } else {
            assert!(during < before - 10.0, "{during} vs {before}");
        }
        assert!(app.draw(vec![button(end, false)]).1.changed);
        app.draw(Vec::new());
        let after = position(&app.draw(Vec::new()).0, "B match", 0).y;
        assert!(after < before - 10.0, "{after} vs {before}");
        assert_eq!(app.workspace.project.group_views.outline_title_widths, [Some(385), None]);
        assert_eq!(app.selection(false), [app.b]);
    }
}

#[test]
fn olr_02_synopsis_draft_reflows_only_the_editing_pane_and_follows_preference() {
    let synopsis = "Short synopsis";
    for defer in [false, true] {
        let mut app = Fixture::new();
        app.workspace.board.disable_live_row_resizing = defer;
        app.workspace.project.get_mut(app.a).unwrap().synopsis = Some(synopsis.into());
        app.preselect(app.a);
        let group = app.group;
        let splits = |app: &mut Fixture, events| {
            let mut first = None;
            let output = app.frame(events, |ui, workspace| {
                ui.columns(2, |columns| {
                    for (index, ui) in columns.iter_mut().enumerate() {
                        let outcome = workspace.board.draw(
                            ui, &mut workspace.project, group, index == 1, false,
                            &mut workspace.preferences.group_filter_defaults,
                        );
                        if index == 0 {
                            first = Some(outcome);
                        }
                    }
                });
            });
            (output, first.unwrap())
        };
        splits(&mut app, Vec::new());
        let original = splits(&mut app, Vec::new()).0;
        let before = position(&original, "B match", 0).y;
        let peer_before = position(&original, "B match", 1).y;
        let cell = position(&original, synopsis, 0);
        for _ in 0..2 {
            splits(&mut app, vec![Event::PointerMoved(cell), button(cell, true)]);
            splits(&mut app, vec![button(cell, false)]);
        }
        splits(&mut app, Vec::new());
        assert!(app.workspace.board.panes[0].edit.is_some());
        let extra = " more words that wrap underneath the existing text".repeat(5);
        let (during, outcome) = splits(&mut app, vec![Event::Text(extra.clone())]);
        assert!(!outcome.changed);
        let active = position(&during, "B match", 0).y;
        if defer {
            assert!((active - before).abs() < 1.0, "{active} vs {before}");
        } else {
            assert!(active > before + 10.0, "{active} vs {before}");
        }
        let peer_draft = position(&during, "B match", 1).y;
        assert!((peer_draft - peer_before).abs() < 1.0);
        assert_eq!(app.workspace.project.get(app.a).unwrap().synopsis.as_deref(), Some(synopsis));

        assert!(splits(&mut app, vec![key(Key::Enter, Modifiers::NONE)]).1.changed);
        let committed = app.workspace.project.get(app.a).unwrap().synopsis.as_deref().unwrap();
        assert!(committed.contains(&extra));
        let frame = splits(&mut app, Vec::new()).0;
        let after = position(&frame, "B match", 0).y;
        assert!(after > before + 10.0);
        let peer_after = position(&frame, "B match", 1).y;
        assert!(peer_after > peer_before + 10.0);
        assert_eq!(app.selection(false), [app.a]);
    }
}

#[test]
fn olr_03_application_preference_reloads_for_different_project_editors() -> std::io::Result<()> {
    let path = std::env::temp_dir().join(format!("scribbler-olr-{}.json", Uuid::new_v4()));
    let mut preferences = scribbler::preferences::Preferences::default();
    preferences.disable_live_outline_row_resizing = true;
    preferences.write(&path)?;
    let reopened = scribbler::preferences::Preferences::read(&path)?;
    std::fs::remove_file(path)?;
    assert!(reopened.disable_live_outline_row_resizing);
    for title in ["First project", "Second project"] {
        let mut app = Fixture::new();
        app.workspace.project.title = title.into();
        app.workspace.open_in_pane(Some(app.group), true);
        app.workspace.set_preferred_group_view(true, crate::text_group_navigation::View::Outline);
        app.workspace.preferences = reopened.clone();
        app.frame(Vec::new(), |ui, workspace| workspace.editor_content(ui, false));
        app.frame(Vec::new(), |ui, workspace| workspace.editor_content(ui, true));
        assert!(app.workspace.board.panes[0].disable_live_row_resizing);
        assert!(app.workspace.board.panes[1].disable_live_row_resizing);
    }
    Ok(())
}

#[test]
fn oce_03_open_in_editor_finishes_the_current_outline_edit_before_navigation() {
    let mut app = Fixture::new();
    let (group, first, second) = (app.group, app.a, app.b);
    app.workspace.board.select_duplicates(group, false, vec![second]);
    app.workspace.opml_focused_editor = Some(false);
    app.workspace.editor_lock.panes[0] = true;
    let mut edit = OutlineEdit::begin(OutlineCell {
        item: first,
        field: OutlineTextField::Title,
    });
    edit.draft = "Committed before opening".into();
    edit.request_focus = false;
    app.workspace.board.panes[0].edit = Some(edit);
    app.frame(
        vec![Event::Key {
            key: Key::O,
            physical_key: Some(Key::O),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::ALT | Modifiers::COMMAND,
        }],
        |ui, workspace| {
            workspace.open_current_editor_shortcut(ui.ctx());
            assert_eq!(workspace.selected, Some(group));
            workspace.finish_open_current_editor(ui.ctx());
        },
    );
    assert_eq!(app.workspace.selected, Some(second));
    assert!(!app.workspace.editor_lock.panes[0]);
    assert_eq!(
        app.workspace.project.get(first).unwrap().title,
        "Committed before opening"
    );
    assert!(app.workspace.board.panes[0].edit.is_none());
}

fn check_open_other_editor_from_ui(
    view: crate::text_group_navigation::View,
    label: &str,
    index: usize,
    select: impl FnOnce(egui::FullOutput, Pos2) -> Vec<Vec<Event>>,
) {
    let mut app = Fixture::new();
    app.workspace.set_preferred_group_view(false, view);
    #[cfg(target_os = "macos")]
    app.ctx.enable_accesskit();
    let mut frame = eframe::Frame::_new_kittest();
    let run = |app: &mut Fixture, frame: &mut eframe::Frame, events| {
        app.frame(events, |ui, workspace| eframe::App::ui(workspace, ui, frame))
    };
    let output = run(&mut app, &mut frame, Vec::new());
    let pos = position(&output, label, index);
    run(&mut app, &mut frame, Vec::new());
    for events in select(output, pos) {
        run(&mut app, &mut frame, events);
    }
    assert_eq!(app.selection(false), [app.b], "{view:?}");
    assert_eq!(app.workspace.opml_focused_editor, Some(false), "{view:?}");

    let modifiers = Modifiers::COMMAND | Modifiers::MAC_CMD | Modifiers::SHIFT;
    let keys = [true, false].map(|pressed| Event::Key {
        key: Key::O,
        physical_key: Some(Key::O),
        pressed,
        repeat: false,
        modifiers,
    });
    run(&mut app, &mut frame, keys.to_vec());
    assert_eq!(app.workspace.secondary, Some(app.b), "{view:?}");
    assert_eq!(app.workspace.selected, Some(app.group), "{view:?}");
    assert_eq!(app.workspace.editor_mode(false), Some(view));
    assert_eq!(app.selection(false), [app.b], "{view:?}");
    assert!(app.workspace.active_secondary, "{view:?}");
    run(&mut app, &mut frame, vec![Event::Text("Immediate typing".into())]);
    assert_eq!(app.workspace.project.get(app.b).unwrap().text, "Immediate typing");
}

#[test]
fn ooe_open_other_editor_routes_a_clicked_row_or_card_through_workspace_shortcut() {
    use crate::text_group_navigation::View;

    for (view, label, index) in [(View::Outline, "Select", 1), (View::Corkboard, "B match", 1)] {
        check_open_other_editor_from_ui(view, label, index, |_, pos| {
            vec![vec![Event::PointerMoved(pos), button(pos, true)], vec![button(pos, false)]]
        });
    }
}

#[cfg(target_os = "macos")]
#[test]
fn ooe_open_other_editor_routes_an_accessibility_selected_row_or_card() {
    use crate::text_group_navigation::View;
    use egui::accesskit::{Action, ActionRequest, TreeId};

    for (view, label, index) in [(View::Outline, "Select", 1), (View::Corkboard, "B match", 1)] {
        check_open_other_editor_from_ui(view, label, index, |output, pos| {
            let target = output.platform_output.accesskit_update.unwrap().nodes.into_iter()
                .find(|(_, node)| {
                    node.label() == Some(label)
                        && node.bounds().is_some_and(|bounds| {
                            bounds.contains(egui::accesskit::Point::new(pos.x.into(), pos.y.into()))
                        })
                })
                .expect("rendered selection control")
                .0;
            vec![vec![Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: target,
                data: None,
            })]]
        });
    }
}
