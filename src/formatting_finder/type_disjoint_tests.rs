use super::*;
use crate::style_selection::{self, Part, View};
use scribbler::rich_text::RichText;

fn item(fixture: &Manuscript, id: Uuid) -> &Item {
    fixture.workspace.project.get(id).unwrap()
}

fn content(fixture: &Manuscript, id: Uuid) -> (String, Option<RichText>) {
    let item = item(fixture, id);
    (item.text.clone(), item.rich_text.clone())
}

fn select_all(fixture: &mut Manuscript, later: Uuid, phrase: &str) {
    let byte = substring(item(fixture, later), phrase).start + 1;
    fixture.focus(later, false, byte, byte);
    fixture.draw_command(vec![], Some(Command::AllStyle));
    fixture.draw(vec![], false);
    assert_eq!(style_selection::selected_parts(&fixture.context).len(), 2);
}

fn type_text(fixture: &mut Manuscript, text: &str) {
    fixture.draw(vec![Event::Text(text.into())], false);
}

fn history(fixture: &mut Manuscript, redo: bool) {
    let modifiers = if redo {
        Modifiers::COMMAND | Modifiers::SHIFT
    } else {
        Modifiers::COMMAND
    };
    fixture.draw(
        vec![Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }],
        false,
    );
}

fn two_matches(text: &str) -> Manuscript {
    let mut fixture = Manuscript::new(text);
    for phrase in ["Alpha", "Beta"] {
        fixture.apply(fixture.body, fixture.cue, phrase);
    }
    fixture.draw(vec![], false);
    fixture
}

#[test]
fn e_tds_01_primary_replacement_and_ordinary_history() {
    for keys in [["x"].as_slice(), ["x", "y"].as_slice()] {
        let mut fixture = two_matches("before Alpha GAP Beta after");
        let mut control = two_matches("before Alpha GAP Beta after");
        let body = fixture.body;
        control.workspace.project.formatting = fixture.workspace.project.formatting.clone();
        control
            .workspace
            .project
            .get_mut(control.body)
            .unwrap()
            .rich_text = item(&fixture, body).rich_text.clone();
        let before = content(&fixture, body);
        select_all(&mut fixture, body, "Beta");
        control.focus(control.body, false, 7, 12);
        for (index, key) in keys.iter().enumerate() {
            type_text(&mut fixture, key);
            type_text(&mut control, key);
            let typed = keys[..=index].concat();
            assert_eq!(
                item(&fixture, body).text,
                format!("before {typed} GAP Beta after")
            );
            assert_eq!(content(&fixture, body).0, content(&control, control.body).0);
            assert_eq!(
                item(&fixture, body).rich_text.as_ref().unwrap().spans(),
                item(&control, control.body)
                    .rich_text
                    .as_ref()
                    .unwrap()
                    .spans()
            );
            let caret = 7 + typed.len();
            assert_eq!(fixture.selection(body, false), caret..caret);
            assert!(style_selection::selected_parts(&fixture.context).is_empty());
        }
        let after = content(&fixture, body);
        history(&mut fixture, false);
        assert_eq!(content(&fixture, body), before);
        history(&mut fixture, true);
        assert_eq!(content(&fixture, body), after);
    }
}

#[test]
fn e_tds_02_paragraph_styles_and_terminators_follow_single_span() {
    for terminators in [false, true] {
        let mut fixture = Manuscript::new("Preamble\nAlpha\nGAP\nBeta\nLast");
        let body = fixture.body;
        if terminators {
            fixture.apply(body, fixture.quote, "Alpha");
            fixture.apply(body, fixture.quote, "Beta");
        } else {
            fixture.apply(body, fixture.quote, "Beta");
            fixture.apply(body, fixture.cue, "Alpha");
            fixture.apply(body, fixture.cue, "Beta");
        }
        fixture.draw(vec![], false);
        select_all(&mut fixture, body, "Beta");
        let primary = fixture.selection(body, false);
        assert_eq!(primary, 9..if terminators { 15 } else { 14 });
        // Run the single-span control against the same styles and document identity.
        let before = content(&fixture, body);
        type_text(&mut fixture, "x");
        let after = content(&fixture, body);
        assert_eq!(
            after.0,
            if terminators {
                "Preamble\nxGAP\nBeta\nLast"
            } else {
                "Preamble\nx\nGAP\nBeta\nLast"
            }
        );
        history(&mut fixture, false);
        assert_eq!(content(&fixture, body), before);
        fixture.focus(body, false, primary.start, primary.end);
        type_text(&mut fixture, "x");
        assert_eq!(content(&fixture, body), after);
    }
}

fn group(text: &str, last_text: &str, titles: bool) -> (Manuscript, Uuid, [Uuid; 2]) {
    let mut fixture = Manuscript::new(text);
    let mut folder = Item::new("Group", Kind::Folder);
    let group = folder.id;
    folder
        .children
        .push(fixture.workspace.project.items[0].children.remove(0));
    let mut last = Item::new("Second member", Kind::Text);
    last.text = last_text.into();
    let documents = [fixture.body, last.id];
    folder.children.push(last);
    fixture.workspace.project.items[0].children = vec![folder];
    fixture.workspace.open_in_pane(Some(group), false);
    fixture.workspace.continuous[0] = true;
    fixture.workspace.preferences.scrivenings.include_group_text = false;
    fixture.workspace.preferences.scrivenings.show_titles = titles;
    fixture.workspace.preferences.scrivenings.folders_only = false;
    fixture.draw(vec![], false);
    (fixture, group, documents)
}

#[test]
fn e_tds_03_scrivenings_member_history_and_inline_titles() {
    for (same_member, titles) in [(false, false), (true, false), (false, true)] {
        let first_text = if same_member {
            "Alpha tail Beta"
        } else {
            "Alpha tail"
        };
        let last_text = if same_member { "Other" } else { "Beta" };
        let (mut fixture, _, [first, last]) = group(first_text, last_text, titles);
        let beta = if same_member { first } else { last };
        fixture.apply(first, fixture.cue, "Alpha");
        fixture.apply(beta, fixture.cue, "Beta");
        select_all(&mut fixture, beta, "Beta");
        let before = content(&fixture, first);
        let preserved = content(&fixture, last);
        let first_title = item(&fixture, first).title.clone();
        let last_title = item(&fixture, last).title.clone();
        type_text(&mut fixture, "x");
        let after = content(&fixture, first);
        assert_eq!(after.0, first_text.replacen("Alpha", "x", 1));
        assert_eq!(fixture.selection(first, false), 1..1);
        assert_eq!(
            fixture.workspace.scrivenings_sessions[0].current,
            Some(first)
        );
        assert_eq!(content(&fixture, last), preserved);
        history(&mut fixture, false);
        assert_eq!(content(&fixture, first), before);
        assert_eq!(content(&fixture, last), preserved);
        history(&mut fixture, true);
        assert_eq!(content(&fixture, first), after);
        assert_eq!(content(&fixture, last), preserved);
        assert_eq!(item(&fixture, first).title, first_title);
        assert_eq!(item(&fixture, last).title, last_title);
    }
}

#[test]
fn e_tds_04_primary_validation_and_batch_divider_veto() {
    for variant in 0..6 {
        let (mut fixture, group, documents @ [first, last]) = group("Keep Alpha", "Beta", false);
        let part = |document, range, editable| Part {
            document,
            widget: scrivenings::body_id(document, false),
            range,
            editable,
            text_hash: style_selection::text_hash(&item(&fixture, document).text),
        };
        let primary = part(first, 5..10, variant != 3);
        let secondary = part(last, 0..if matches!(variant, 0 | 5) { 10 } else { 4 }, true);
        style_selection::install(
            &fixture.context,
            fixture.workspace.project.id,
            View::Continuous {
                pane: 0,
                scope: fixture.workspace.scrivenings_sessions[0].scope(),
                documents: documents.into(),
            },
            vec![primary, secondary],
            &item(&fixture, first).text,
        );
        fixture.draw(vec![], false);
        if variant == 1 {
            style_selection::set_primary_range_for_test(&fixture.context, 5..15);
        }
        if variant == 2 {
            fixture
                .workspace
                .project
                .get_mut(group)
                .unwrap()
                .children
                .remove(0);
        }
        if variant == 4 {
            fixture.writable = false;
        }
        let before = fixture.workspace.project.clone();
        if variant == 5 {
            fixture.draw_command(
                vec![],
                Some(Command::Remove(
                    scrivenings::body_id(first, false),
                    style_selection::Removal::Delete,
                )),
            );
        } else {
            type_text(&mut fixture, "x");
        }
        if variant == 0 {
            assert_eq!(item(&fixture, first).text, "Keep x");
            assert_eq!(item(&fixture, last).text, "Beta");
            assert_eq!(fixture.selection(first, false), 6..6);
        } else {
            assert_eq!(fixture.workspace.project, before, "variant {variant}");
            assert!(
                !fixture.workspace.scrivenings_sessions[0]
                    .history
                    .can_replay_session(&fixture.workspace.project, false),
                "variant {variant}"
            );
            if matches!(variant, 1 | 3 | 5) {
                assert_eq!(style_selection::selected_parts(&fixture.context).len(), 2);
            }
        }
    }
}

#[test]
fn e_tds_05_smart_punctuation_follows_primary_context() {
    for (keys, expected) in [
        (&["\""][..], "before—“ GAP wordBeta after"),
        (&["-", "-"][..], "before—— GAP wordBeta after"),
        (&[".", ".", "."][..], "before—… GAP wordBeta after"),
    ] {
        let mut fixture = two_matches("before—Alpha GAP wordBeta after");
        fixture.workspace.project.substitutions.quotes = true;
        fixture.workspace.project.substitutions.dashes_ellipses = true;
        let body = fixture.body;
        select_all(&mut fixture, body, "Beta");
        let primary = fixture.selection(body, false);
        let before = content(&fixture, body);
        for key in keys {
            type_text(&mut fixture, key);
        }
        let after = content(&fixture, body);
        assert_eq!(after.0, expected);
        history(&mut fixture, false);
        assert_eq!(content(&fixture, body), before);
        fixture.focus(body, false, primary.start, primary.end);
        for key in keys {
            type_text(&mut fixture, key);
        }
        assert_eq!(content(&fixture, body), after);
    }
}

#[test]
fn e_tds_06_composition_veto_and_typing_after_new_caret() {
    let mut fixture = two_matches("before Alpha GAP Beta after");
    let body = fixture.body;
    select_all(&mut fixture, body, "Beta");
    type_text(&mut fixture, "x");
    assert_eq!(item(&fixture, body).text, "before x GAP Beta after");

    let mut fixture = two_matches("before Alpha GAP Beta after");
    let body = fixture.body;
    select_all(&mut fixture, body, "Beta");
    let before = content(&fixture, body);
    let before_parts = style_selection::selected_parts(&fixture.context);
    for event in [
        egui::ImeEvent::Enabled,
        egui::ImeEvent::Preedit("e".into()),
        egui::ImeEvent::Commit("é".into()),
        egui::ImeEvent::Disabled,
    ] {
        let events = if matches!(event, egui::ImeEvent::Commit(_)) {
            vec![Event::Ime(event), Event::Text("é".into())]
        } else {
            vec![Event::Ime(event)]
        };
        fixture.draw(events, false);
        assert_eq!(content(&fixture, body), before);
        assert_eq!(
            style_selection::selected_parts(&fixture.context),
            before_parts
        );
    }
    fixture.focus(body, false, 0, 0);
    type_text(&mut fixture, "z");
    assert_eq!(item(&fixture, body).text, "zbefore Alpha GAP Beta after");
}
