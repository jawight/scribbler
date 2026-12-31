use super::*;
use crate::style_selection::{self, Change};

fn select_all(fixture: &mut Manuscript) {
    fixture.draw_command(Vec::new(), Some(Command::AllStyle));
    fixture.draw(Vec::new(), false);
}

fn phrases(fixture: &Manuscript) -> Vec<&str> {
    style_selection::selected_parts(&fixture.context)
        .into_iter()
        .map(|(id, range)| &fixture.workspace.project.get(id).unwrap().text[range])
        .collect()
}

#[test]
fn e_sas_01_whole_paragraph_and_reversed_selection_sample_character_first() {
    let mut fixture = Manuscript::new("Earlier Cue\nCue starts here\nGap\nLater quote\n");
    let body = fixture.body;
    for phrase in ["Cue starts here", "Later quote"] {
        fixture.apply(body, fixture.quote, phrase);
    }
    for phrase in ["Earlier Cue", "Cue starts"] {
        fixture.apply(body, fixture.cue, phrase);
    }
    fixture.draw(vec![], false);
    for (start, end) in [(12, 28), (28, 12)] {
        fixture.focus(body, false, start, end);
        select_all(&mut fixture);
        assert_eq!(phrases(&fixture), ["Earlier Cue", "Cue starts"]);
        assert_eq!(fixture.selected(body, false), "Earlier Cue");
    }
    fixture.caret_in("here");
    select_all(&mut fixture);
    assert_eq!(phrases(&fixture), ["Cue starts here\n", "Later quote\n"]);
}

#[test]
fn e_sas_02_end_samples_identity() {
    let mut fixture = Manuscript::new("Earlier identical direct Final");
    let body = fixture.body;
    let other = fixture.workspace.project.formatting.save_style(
        "Other",
        StyleKind::Character,
        CharacterFormat {
            bold: true,
            ..Default::default()
        },
    );
    fixture.apply(body, fixture.cue, "Earlier");
    fixture.apply(body, other, "identical");
    fixture.apply(body, fixture.cue, "Final");
    let item = fixture.workspace.project.get_mut(body).unwrap();
    let direct = substring(item, "direct");
    item.rich_text
        .as_mut()
        .unwrap()
        .apply(&item.text, direct, FormatChange::Bold(true));
    let end = item.text.len();
    fixture.draw(vec![], false);
    fixture.focus(body, false, end, end);
    select_all(&mut fixture);
    assert_eq!(phrases(&fixture), ["Earlier", "Final"]);
}

#[test]
fn e_sas_03_unstyled_paragraphs_include_independent_character_formatting() {
    let mut fixture = Manuscript::new("Plain first\nNamed\nItalic and Cue\n");
    let body = fixture.body;
    fixture.apply(body, fixture.quote, "Named");
    fixture.apply(body, fixture.cue, "Cue");
    let item = fixture.workspace.project.get_mut(body).unwrap();
    item.rich_text
        .as_mut()
        .unwrap()
        .apply(&item.text, 18..24, FormatChange::Italic(true));
    fixture.draw(vec![], false);
    fixture.caret_in("Plain");
    select_all(&mut fixture);
    assert_eq!(phrases(&fixture), ["Plain first\n", "Italic and Cue\n"]);
}

#[test]
fn e_sas_04_terminator_joins_only_matching_assignments() {
    let mut fixture = Manuscript::new("First\nSecond\nGap\nLast");
    let body = fixture.body;
    for phrase in ["First", "Second", "Last"] {
        fixture.apply(body, fixture.quote, phrase);
    }
    fixture.draw(vec![], false);
    fixture.caret_in("Second");
    select_all(&mut fixture);
    assert_eq!(phrases(&fixture), ["First\nSecond\n", "Last"]);
    let item = fixture.workspace.project.get_mut(body).unwrap();
    let terminator = item.rich_text.as_ref().unwrap().format_at(5);
    item.rich_text.as_mut().unwrap().apply(
        &item.text,
        5..6,
        FormatChange::Set(CharacterFormat {
            named_style: None,
            paragraph_named_style: None,
            ..terminator
        }),
    );
    fixture.caret_in("Second");
    select_all(&mut fixture);
    assert_eq!(phrases(&fixture), ["First", "Second\n", "Last"]);

    let mut imported = Manuscript::new("Earlier quote\nplain\nQuoted prefix ordinary suffix");
    let body = imported.body;
    imported.apply(body, imported.quote, "Earlier quote");
    let item = imported.workspace.project.get_mut(body).unwrap();
    let prefix = substring(item, "Quoted prefix");
    assert!(item.rich_text.as_mut().unwrap().apply(
        &item.text,
        prefix,
        FormatChange::NamedParagraph(imported.quote),
    ));
    imported.draw(vec![], false);
    imported.caret_in("Earlier quote");
    select_all(&mut imported);
    assert_eq!(phrases(&imported), ["Earlier quote\n", "Quoted prefix"]);
    imported.caret_in("ordinary suffix");
    select_all(&mut imported);
    assert_eq!(phrases(&imported), ["plain\n", " ordinary suffix"]);
}

#[test]
fn e_sas_05_sole_empty_and_explicit_lookup() {
    let mut fixture = Manuscript::new("Plain Cue");
    let body = fixture.body;
    fixture.apply(body, fixture.cue, "Cue");
    fixture.draw(vec![], false);
    fixture.caret_in("Cue");
    select_all(&mut fixture);
    assert_eq!(fixture.selected(body, false), "Cue");
    fixture.caret_in("Plain");
    let widget = scrivenings::body_id(body, false);
    style_selection::lookup(&fixture.context, body, widget, fixture.cue);
    fixture.draw(vec![], false);
    assert_eq!(fixture.selected(body, false), "Cue");
    style_selection::lookup(&fixture.context, body, widget, fixture.quote);
    fixture.draw(vec![], false);
    assert_eq!(fixture.selected(body, false), "Cue");

    let mut empty = Manuscript::new("");
    empty.draw(vec![], false);
    empty.focus(empty.body, false, 0, 0);
    select_all(&mut empty);
    assert!(!empty.workspace.find.formatting.all_style_available);
    assert_eq!(empty.selection(empty.body, false), 0..0);
}

#[test]
fn e_sas_06_scrivenings_reveals_first_same_pane() {
    let mut fixture = Manuscript::new(&format!("First quote\n{}", "filler\n".repeat(100)));
    let first = fixture.body;
    let mut later = Item::new("Later", Kind::Text);
    later.text = "Later quote".into();
    let mut other = Item::new("Other split", Kind::Text);
    other.text = "Other quote".into();
    let mut outside = Item::new("Outside", Kind::Text);
    outside.text = "Outside quote".into();
    let (later_id, other_id, outside_id) = (later.id, other.id, outside.id);
    let mut group = Item::new("Manuscript", Kind::Folder);
    let group_id = group.id;
    group
        .children
        .push(fixture.workspace.project.items[0].children.remove(0));
    group.children.push(later);
    fixture.workspace.project.items[0].children = vec![group, other, outside];
    for (id, phrase) in [
        (first, "First quote"),
        (later_id, "Later quote"),
        (other_id, "Other quote"),
        (outside_id, "Outside quote"),
    ] {
        fixture.apply(id, fixture.quote, phrase);
    }
    fixture.workspace.open_in_pane(Some(group_id), false);
    fixture.workspace.open_in_pane(Some(other_id), true);
    fixture.workspace.continuous[0] = true;
    fixture.workspace.preferences.scrivenings.include_group_text = false;
    fixture.draw(vec![], false);
    fixture.focus(other_id, true, 1, 3);
    fixture.caret_in("First quote");
    fixture.workspace.active_secondary = false;
    fixture.draw(vec![], false);
    fixture.next();
    for _ in 0..3 {
        fixture.draw(vec![], false);
    }
    fixture.focus(later_id, false, 2, 2);
    select_all(&mut fixture);
    assert_eq!(phrases(&fixture), ["First quote\n", "Later quote"]);
    assert_eq!(
        fixture.workspace.scrivenings_sessions[0].current,
        Some(first)
    );
    assert_eq!(fixture.selected(first, false), "First quote\n");
    assert_eq!(fixture.selection(other_id, true), 1..3);
    let first_widget = scrivenings::body_id(first, false);
    assert!(
        fixture
            .context
            .memory(|memory| memory.has_focus(first_widget))
    );
    let first_visible = (0..6).any(|_| {
        fixture.draw(vec![], false);
        fixture
            .context
            .read_response(first_widget)
            .is_some_and(|body| {
                body.rect.top() >= fixture.primary_clip.top()
                    && body.rect.top() < fixture.primary_clip.bottom()
            })
    });
    assert!(first_visible);
}

#[test]
fn e_sas_07_all_ranges_format_and_undo_as_one_edit() {
    let mut fixture = Manuscript::new("Cue gap More");
    let body = fixture.body;
    fixture.apply(body, fixture.cue, "Cue");
    fixture.apply(body, fixture.cue, "More");
    fixture.draw(vec![], false);
    fixture.caret_in("More");
    select_all(&mut fixture);
    assert_eq!(phrases(&fixture), ["Cue", "More"]);
    fixture.draw(vec![Event::Paste("x".into())], false);
    assert_eq!(
        fixture.workspace.project.get(body).unwrap().text,
        "Cue gap More"
    );
    assert_eq!(phrases(&fixture), ["Cue", "More"]);
    let current_undo = |fixture: &Manuscript| {
        fixture
            .workspace
            .shared_text_history
            .can_replay(fixture.workspace.project.get(body).unwrap(), false)
    };
    assert!(!current_undo(&fixture));
    let color = TextColor::rgb(12, 30, 90);
    let other = fixture.workspace.project.formatting.save_style(
        "Other",
        StyleKind::Character,
        CharacterFormat {
            italic: true,
            ..Default::default()
        },
    );
    let changes = [
        Change::Format(FormatChange::Foreground(Some(color))),
        Change::Format(FormatChange::Foreground(None)),
        Change::Format(FormatChange::Highlight(Some(color))),
        Change::Format(FormatChange::Highlight(None)),
        Change::Named(other),
    ];
    let widget = scrivenings::body_id(body, false);
    let format = |fixture: &Manuscript, byte| {
        fixture
            .workspace
            .project
            .get(body)
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap()
            .format_at(byte)
    };
    for change in changes {
        assert!(style_selection::queue(&fixture.context, widget, change));
        fixture.draw(vec![], false);
        assert!(current_undo(&fixture));
        assert_eq!(format(&fixture, 0), format(&fixture, 8));
        assert_eq!(format(&fixture, 4), CharacterFormat::default());
        match change {
            Change::Format(FormatChange::Foreground(expected)) => {
                assert_eq!(format(&fixture, 0).foreground, expected)
            }
            Change::Format(FormatChange::Highlight(expected)) => {
                assert_eq!(format(&fixture, 0).highlight, expected)
            }
            Change::Named(id) => assert_eq!(format(&fixture, 0).named_style, Some(id)),
            _ => unreachable!(),
        }
    }
    fixture.draw(
        vec![Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
        false,
    );
    assert_eq!(format(&fixture, 0).named_style, Some(fixture.cue));
    assert_eq!(format(&fixture, 8).named_style, Some(fixture.cue));
    assert_eq!(phrases(&fixture), ["Cue", "More"]);
}

fn scrivenings_fixture() -> (Manuscript, Uuid, [Uuid; 3]) {
    let mut fixture = Manuscript::new("Leading Cue");
    let mut group = Item::new("Group", Kind::Folder);
    let group_id = group.id;
    group
        .children
        .push(fixture.workspace.project.items[0].children.remove(0));
    let mut middle = Item::new("Middle", Kind::Text);
    middle.text = "Unstyled".into();
    let mut last = Item::new("Last", Kind::Text);
    last.text = "Trailing cue".into();
    let documents = [fixture.body, middle.id, last.id];
    group.children.extend([middle, last]);
    fixture.workspace.project.items[0].children = vec![group];
    fixture.apply(documents[0], fixture.cue, "Cue");
    fixture.apply(documents[2], fixture.cue, "cue");
    fixture.workspace.open_in_pane(Some(group_id), false);
    fixture.workspace.continuous[0] = true;
    fixture.workspace.preferences.scrivenings.include_group_text = false;
    fixture.draw(vec![], false);
    (fixture, group_id, documents)
}

#[test]
fn e_sas_preflight_changed_view_cancels_pending_edits() {
    for change in 0..3 {
        let (mut fixture, group, [first, _, last]) = scrivenings_fixture();
        fixture.caret_in("Cue");
        select_all(&mut fixture);
        assert_eq!(phrases(&fixture), ["Cue", "cue"]);
        let before = fixture
            .workspace
            .project
            .get(last)
            .unwrap()
            .rich_text
            .clone();
        assert!(style_selection::queue(
            &fixture.context,
            scrivenings::body_id(first, false),
            Change::Format(FormatChange::Highlight(Some(TextColor::rgb(9, 10, 11)))),
        ));
        match change {
            0 => fixture.workspace.continuous[0] = false,
            1 => fixture
                .workspace
                .project
                .get_mut(group)
                .unwrap()
                .children
                .swap(0, 2),
            _ => fixture.writable = false,
        }
        fixture.draw(vec![], false);
        assert!(phrases(&fixture).is_empty());
        assert_eq!(
            fixture.workspace.project.get(last).unwrap().rich_text,
            before
        );
    }
}

fn press(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn e_sas_preflight_split_cannot_edit_primary_range_alone() {
    let mut fixture = Manuscript::new("First Cue and second cue");
    let body = fixture.body;
    fixture.apply(body, fixture.cue, "Cue");
    fixture.apply(body, fixture.cue, "cue");
    fixture.draw(vec![], false);
    fixture.caret_in("cue");
    select_all(&mut fixture);
    assert_eq!(phrases(&fixture), ["Cue", "cue"]);
    fixture.draw(
        vec![press(
            Key::K,
            Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT,
        )],
        false,
    );
    assert_eq!(phrases(&fixture), ["Cue", "cue"]);
    assert_eq!(fixture.workspace.project.items[0].children.len(), 1);
    fixture.click("Writing Tools");
    fixture.click("Split Using Selected Title");
    assert_eq!(fixture.workspace.project.items[0].children.len(), 1);
    assert_eq!(
        fixture.workspace.project.get(body).unwrap().text,
        "First Cue and second cue"
    );
}

#[test]
fn e_sas_preflight_scrivenings_group_undo_precedes_earlier_edits() {
    for through_menu in [false, true] {
        let (mut fixture, _, [first, middle, last]) = scrivenings_fixture();
        fixture.focus(middle, false, 2, 2);
        fixture.draw(vec![Event::Text("X".into())], false);
        assert_ne!(
            fixture.workspace.project.get(middle).unwrap().text,
            "Unstyled"
        );
        let earlier_edit = fixture.workspace.project.get(middle).unwrap().text.clone();
        fixture.caret_in("Cue");
        select_all(&mut fixture);
        assert_eq!(phrases(&fixture), ["Cue", "cue"]);
        let first_before = fixture
            .workspace
            .project
            .get(first)
            .unwrap()
            .rich_text
            .clone();
        let last_before = fixture
            .workspace
            .project
            .get(last)
            .unwrap()
            .rich_text
            .clone();
        assert!(style_selection::queue(
            &fixture.context,
            scrivenings::body_id(first, false),
            Change::Format(FormatChange::Highlight(Some(TextColor::rgb(9, 10, 11)))),
        ));
        fixture.draw(vec![], false);
        assert_ne!(
            fixture.workspace.project.get(first).unwrap().rich_text,
            first_before
        );
        assert_ne!(
            fixture.workspace.project.get(last).unwrap().rich_text,
            last_before
        );
        if through_menu {
            fixture.click("Edit");
            fixture.click("Undo Change Formatting");
        } else {
            fixture.draw(vec![press(Key::Z, Modifiers::COMMAND)], false);
        }
        assert_eq!(
            fixture.workspace.project.get(first).unwrap().rich_text,
            first_before
        );
        assert_eq!(
            fixture.workspace.project.get(last).unwrap().rich_text,
            last_before
        );
        assert_eq!(
            fixture.workspace.project.get(middle).unwrap().text,
            earlier_edit
        );
        fixture.draw(vec![press(Key::Z, Modifiers::COMMAND)], false);
        assert_eq!(
            fixture.workspace.project.get(middle).unwrap().text,
            "Unstyled"
        );
    }
}
