use super::*;
use crate::style_selection::{self, Part, View};

#[derive(Clone, Copy)]
enum Delete {
    Menu,
    Backspace,
    Forward,
}

const DELETES: [Delete; 3] = [Delete::Menu, Delete::Backspace, Delete::Forward];

impl Delete {
    fn run(self, fixture: &mut Manuscript) {
        match self {
            Self::Menu => {
                fixture.click("Edit");
                fixture.click("Delete");
                if egui::Popup::is_any_open(&fixture.context) {
                    fixture.draw(vec![key(Key::Escape, Modifiers::NONE)], false);
                }
            }
            Self::Backspace => {
                fixture.draw(vec![key(Key::Backspace, Modifiers::NONE)], false);
            }
            Self::Forward => {
                fixture.draw(vec![key(Key::Delete, Modifiers::NONE)], false);
            }
        }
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

fn select_all(fixture: &mut Manuscript) {
    fixture.draw_command(vec![], Some(Command::AllStyle));
    fixture.draw(vec![], false);
    assert!(style_selection::selected_parts(&fixture.context).len() >= 2);
}

fn history(fixture: &mut Manuscript, redo: bool) {
    let modifiers = if redo {
        Modifiers::COMMAND | Modifiers::SHIFT
    } else {
        Modifiers::COMMAND
    };
    fixture.draw(vec![key(Key::Z, modifiers)], false);
}

fn item(fixture: &Manuscript, id: Uuid) -> &Item {
    fixture.workspace.project.get(id).unwrap()
}

fn content(
    fixture: &Manuscript,
    documents: &[Uuid],
) -> Vec<(String, Option<scribbler::rich_text::RichText>)> {
    documents
        .iter()
        .map(|&id| {
            let item = item(fixture, id);
            (item.text.clone(), item.rich_text.clone())
        })
        .collect()
}

fn styled() -> Manuscript {
    let mut fixture = Manuscript::new("before Alpha GAP Beta after");
    for phrase in ["Alpha", "Beta"] {
        fixture.apply(fixture.body, fixture.cue, phrase);
    }
    fixture.draw(vec![], false);
    fixture.caret_in("Alpha");
    select_all(&mut fixture);
    fixture
}

#[test]
fn e_dds_01_character_styles_and_spaces() {
    for delete in DELETES {
        let mut fixture = styled();
        let body = fixture.body;
        let before = content(&fixture, &[body]);
        delete.run(&mut fixture);
        assert_eq!(item(&fixture, body).text, "before  GAP  after");
        assert_eq!(fixture.selection(body, false), 7..7);
        assert!(
            fixture
                .context
                .memory(|memory| memory.has_focus(scrivenings::body_id(body, false)))
        );
        history(&mut fixture, false);
        assert_eq!(content(&fixture, &[body]), before);
        assert!(
            !fixture
                .workspace
                .shared_text_history
                .can_replay(item(&fixture, body), false)
        );
        history(&mut fixture, true);
        assert_eq!(item(&fixture, body).text, "before  GAP  after");
    }
}

#[test]
fn e_dds_02_only_selected_paragraph_terminators_are_removed() {
    for delete in DELETES {
        for terminators in [false, true] {
            let mut fixture = Manuscript::new("Preamble\nAlpha\nGAP\nBeta\nLast");
            let body = fixture.body;
            for phrase in ["Alpha", "Beta"] {
                fixture.apply(
                    body,
                    if terminators {
                        fixture.quote
                    } else {
                        fixture.cue
                    },
                    phrase,
                );
            }
            fixture.draw(vec![], false);
            fixture.caret_in("Alpha");
            select_all(&mut fixture);
            let before = content(&fixture, &[body]);
            let after = if terminators {
                "Preamble\nGAP\nLast"
            } else {
                "Preamble\n\nGAP\n\nLast"
            };
            delete.run(&mut fixture);
            assert_eq!(item(&fixture, body).text, after);
            history(&mut fixture, false);
            assert_eq!(content(&fixture, &[body]), before);
            history(&mut fixture, true);
            assert_eq!(item(&fixture, body).text, after);
        }
    }
}

fn group(first_text: &str, last_text: &str) -> (Manuscript, Uuid, [Uuid; 3]) {
    let mut fixture = Manuscript::new(first_text);
    let mut group = Item::new("Group", Kind::Folder);
    let group_id = group.id;
    group
        .children
        .push(fixture.workspace.project.items[0].children.remove(0));
    let mut middle = Item::new("Middle", Kind::Text);
    middle.text = "Unstyled".into();
    let mut last = Item::new("Last", Kind::Text);
    last.text = last_text.into();
    let documents = [fixture.body, middle.id, last.id];
    group.children.extend([middle, last]);
    fixture.workspace.project.items[0].children = vec![group];
    fixture.workspace.open_in_pane(Some(group_id), false);
    fixture.workspace.continuous[0] = true;
    fixture.workspace.preferences.scrivenings.include_group_text = false;
    fixture.draw(vec![], false);
    (fixture, group_id, documents)
}

#[test]
fn e_dds_03_groups_same_body_and_offscreen_members_in_one_edit() {
    for delete in DELETES {
        for variant in 0..3 {
            let filler = "filler\n".repeat(100);
            let first_text = if variant == 0 {
                format!("Alpha tail\n{filler}")
            } else {
                "Alpha tail Beta".to_string()
            };
            let last_text = if variant == 0 {
                "Before Beta after"
            } else {
                "Beta"
            };
            let (mut fixture, group, documents @ [first, _, last]) = group(&first_text, last_text);
            fixture.apply(first, fixture.cue, "Alpha");
            let beta = if variant == 1 { first } else { last };
            fixture.apply(beta, fixture.cue, "Beta");
            fixture.caret_in("Alpha");
            select_all(&mut fixture);
            if variant == 0 {
                let response = fixture
                    .context
                    .read_response(scrivenings::body_id(last, false));
                assert!(
                    response.is_none_or(|response| !response.rect.intersects(fixture.primary_clip))
                );
            }
            let before = content(&fixture, &documents);
            delete.run(&mut fixture);
            let expected_first = match variant {
                0 => format!(" tail\n{filler}"),
                1 => " tail ".to_string(),
                _ => " tail Beta".to_string(),
            };
            let expected_last = ["Before  after", "Beta", ""][variant];
            assert_eq!(item(&fixture, first).text, expected_first);
            assert_eq!(item(&fixture, last).text, expected_last);
            assert_eq!(
                fixture.workspace.scrivenings_sessions[0].current,
                Some(first)
            );
            assert!(fixture.selection(first, false).is_empty());
            assert_eq!(
                item(&fixture, group)
                    .children
                    .iter()
                    .map(|item| item.id)
                    .collect::<Vec<_>>(),
                documents
            );
            assert_eq!(content(&fixture, &documents[1..2]), before[1..2]);
            history(&mut fixture, false);
            assert_eq!(content(&fixture, &documents), before);
            assert!(
                !fixture.workspace.scrivenings_sessions[0]
                    .history
                    .can_replay_session(&fixture.workspace.project, false)
            );
            history(&mut fixture, true);
            assert_eq!(item(&fixture, first).text, expected_first);
            assert_eq!(item(&fixture, last).text, expected_last);
        }
    }
}

fn part(fixture: &Manuscript, document: Uuid, range: Range<usize>) -> Part {
    Part {
        document,
        widget: scrivenings::body_id(document, false),
        range,
        editable: true,
        text_hash: style_selection::text_hash(&item(fixture, document).text),
    }
}

fn install(fixture: &mut Manuscript, documents: &[Uuid], parts: Vec<Part>) {
    let first = &parts[0];
    let item = item(fixture, first.document);
    let text = if first.widget == scrivenings::title_id(first.document, false) {
        &item.title
    } else {
        &item.text
    };
    style_selection::install(
        &fixture.context,
        fixture.workspace.project.id,
        View::Continuous {
            pane: 0,
            scope: fixture.workspace.scrivenings_sessions[0].scope(),
            documents: documents.into(),
        },
        parts,
        text,
    );
    fixture.draw(vec![], false);
}

#[test]
fn e_dds_04_dividers_and_title_body_boundaries_reject_the_whole_edit() {
    for delete in DELETES {
        for crosses_title in [false, true] {
            let (mut fixture, _, documents @ [first, _, last]) = group("Keep Alpha", "Beta");
            fixture.workspace.preferences.scrivenings.show_titles = crosses_title;
            fixture.workspace.preferences.scrivenings.folders_only = false;
            fixture.draw(vec![], false);
            let mut crossing = part(&fixture, last, 1..12);
            if crosses_title {
                crossing.widget = scrivenings::title_id(last, false);
                crossing.text_hash = style_selection::text_hash(&item(&fixture, last).title);
            }
            let early = part(&fixture, first, 5..10);
            install(&mut fixture, &documents, vec![early, crossing]);
            let before = fixture.workspace.project.clone();
            delete.run(&mut fixture);
            assert_eq!(fixture.workspace.project, before);
            assert!(
                !fixture.workspace.scrivenings_sessions[0]
                    .history
                    .can_replay_session(&fixture.workspace.project, false)
            );
        }
    }
}

#[test]
fn e_dds_05_stale_view_order_membership_and_content_do_not_delete() {
    for delete in DELETES {
        for variant in 0..4 {
            let (mut fixture, group, documents @ [first, _, last]) =
                group("Alpha tail Second", "Before Beta after");
            for (id, phrase) in [(first, "Alpha"), (first, "Second"), (last, "Beta")] {
                fixture.apply(id, fixture.cue, phrase);
            }
            fixture.caret_in("Alpha");
            select_all(&mut fixture);
            match variant {
                0 => {
                    fixture.workspace.open_in_pane(Some(first), false);
                    fixture.workspace.continuous[0] = false;
                }
                1 => fixture
                    .workspace
                    .project
                    .get_mut(group)
                    .unwrap()
                    .children
                    .swap(0, 2),
                2 => {
                    fixture
                        .workspace
                        .project
                        .get_mut(group)
                        .unwrap()
                        .children
                        .remove(1);
                }
                _ => fixture
                    .workspace
                    .project
                    .get_mut(last)
                    .unwrap()
                    .text
                    .replace_range(7..11, "Zeta"),
            }
            let before = fixture.workspace.project.clone();
            delete.run(&mut fixture);
            assert_eq!(fixture.workspace.project, before, "variant {variant}");
            fixture.caret_in("Alpha");
            select_all(&mut fixture);
            delete.run(&mut fixture);
            assert_eq!(item(&fixture, first).text, " tail ");
            assert!(fixture.workspace.project.get(documents[0]).is_some());
        }
    }
}

#[test]
fn e_dds_06_read_only_targets_preserve_prior_history() {
    for delete in DELETES {
        for all_locked in [false, true] {
            let (mut fixture, _, documents @ [first, middle, last]) = group("Keep Alpha", "Beta");
            fixture.focus(middle, false, 0, 0);
            fixture.draw(vec![Event::Text("X".into())], false);
            assert_eq!(item(&fixture, middle).text, "XUnstyled");
            let early = part(&fixture, first, 5..10);
            let mut late = part(&fixture, last, 0..4);
            late.editable = all_locked;
            install(&mut fixture, &documents, vec![early, late]);
            fixture.writable = !all_locked;
            let before = fixture.workspace.project.clone();
            delete.run(&mut fixture);
            assert_eq!(fixture.workspace.project, before);
            assert_eq!(
                fixture.workspace.scrivenings_sessions[0]
                    .history
                    .document(false),
                Some(middle)
            );
            fixture.writable = true;
            fixture.draw(vec![], false);
            fixture.focus(middle, false, 1, 1);
            history(&mut fixture, false);
            assert_eq!(item(&fixture, middle).text, "Unstyled");
        }
    }
}

#[test]
fn ordinary_backspace_after_new_caret_and_delete_in_unrelated_field() {
    let mut fixture = styled();
    let body = fixture.body;
    let other = Id::new("unrelated field");
    let mut text = String::from("xy");
    fixture
        .context
        .memory_mut(|memory| memory.request_focus(other));
    let mut state = egui::text_edit::TextEditState::default();
    state
        .cursor
        .set_char_range(Some(CCursorRange::one(CCursor::new(0))));
    state.store(&fixture.context, other);
    let _ = fixture.context.run_ui(
        RawInput {
            events: vec![key(Key::Delete, Modifiers::NONE)],
            ..Default::default()
        },
        |ui| {
            fixture.workspace.begin_formatting_finder(ui.ctx(), false);
            ui.add(egui::TextEdit::singleline(&mut text).id(other));
        },
    );
    assert_eq!(text, "y");
    fixture.focus(body, false, 1, 1);
    Delete::Backspace.run(&mut fixture);
    assert_eq!(item(&fixture, body).text, "efore Alpha GAP Beta after");
}

#[test]
fn editable_displayed_title_and_body_share_history() {
    for delete in DELETES {
        let (mut fixture, _, documents @ [first, _, last]) = group("Keep Alpha", "Beta");
        fixture.workspace.preferences.scrivenings.show_titles = true;
        fixture.workspace.preferences.scrivenings.folders_only = false;
        fixture.draw(vec![], false);
        let mut title = part(&fixture, first, 0..5);
        title.widget = scrivenings::title_id(first, false);
        title.text_hash = style_selection::text_hash(&item(&fixture, first).title);
        let body = part(&fixture, last, 0..4);
        install(&mut fixture, &documents, vec![title.clone(), body]);
        delete.run(&mut fixture);
        assert_eq!(item(&fixture, first).title, " witness");
        assert!(item(&fixture, last).text.is_empty());
        assert!(
            fixture
                .context
                .memory(|memory| memory.has_focus(title.widget))
        );
        history(&mut fixture, false);
        assert_eq!(item(&fixture, first).title, "Style witness");
        assert_eq!(item(&fixture, last).text, "Beta");
        history(&mut fixture, true);
        assert_eq!(item(&fixture, first).title, " witness");
        assert!(item(&fixture, last).text.is_empty());
    }
}

#[test]
fn stale_primary_after_length_change_stays_guarded_until_caret_moves() {
    let mut fixture = styled();
    let body = fixture.body;
    fixture.workspace.project.get_mut(body).unwrap().text = "short".into();
    fixture.draw(vec![], false);
    Delete::Backspace.run(&mut fixture);
    assert_eq!(item(&fixture, body).text, "short");
    fixture.draw(vec![key(Key::End, Modifiers::NONE)], false);
    Delete::Backspace.run(&mut fixture);
    assert_eq!(item(&fixture, body).text, "shor");
}
