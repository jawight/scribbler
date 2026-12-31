use super::*;
use crate::{
    rich_clipboard::{CutClipboardFailure, ManuscriptSelection},
    style_selection::{self, Part, View},
};

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn cut(fixture: &mut Manuscript, menu: bool) -> egui::FullOutput {
    if menu {
        fixture.click("Edit");
        let output = fixture.click("Cut");
        if egui::Popup::is_any_open(&fixture.context) {
            fixture.draw(vec![key(Key::Escape, Modifiers::NONE)], false);
        }
        output
    } else {
        fixture.draw(vec![Event::Cut, key(Key::X, Modifiers::COMMAND)], false)
    }
}

fn select_all(fixture: &mut Manuscript, phrase: &str) {
    fixture.draw(vec![], false);
    fixture.caret_in(phrase);
    fixture.draw_command(vec![], Some(Command::AllStyle));
    fixture.draw(vec![], false);
    assert!(style_selection::selected_parts(&fixture.context).len() > 1);
}

fn style_words(fixture: &mut Manuscript, first: Uuid, last: Uuid) {
    fixture.apply(first, fixture.cue, "Alpha");
    fixture.apply(last, fixture.cue, "Beta");
}

fn item(fixture: &Manuscript, document: Uuid) -> &Item {
    fixture.workspace.project.get(document).unwrap()
}

fn snapshot(
    fixture: &Manuscript,
    document: Uuid,
) -> (String, String, Option<scribbler::rich_text::RichText>) {
    let item = item(fixture, document);
    (
        item.title.clone(),
        item.text.clone(),
        item.rich_text.clone(),
    )
}

fn clipboard(fixture: &Manuscript) -> ManuscriptSelection {
    fixture
        .context
        .data(|data| data.get_temp(Id::new("ordinary copy test")).unwrap())
}

fn set_witness(fixture: &Manuscript, witness: &str) {
    fixture.context.data_mut(|data| {
        data.insert_temp(
            Id::new("ordinary copy test"),
            ManuscriptSelection {
                text: witness.into(),
                word_selection: false,
                rich: None,
                styles: Vec::new(),
            },
        );
    });
}

fn clipboard_output(output: egui::FullOutput) -> Vec<String> {
    output
        .platform_output
        .commands
        .into_iter()
        .filter_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text),
            _ => None,
        })
        .collect()
}

fn replay(fixture: &mut Manuscript, redo: bool, expected_clipboard: &str) {
    let modifiers = if redo {
        Modifiers::COMMAND | Modifiers::SHIFT
    } else {
        Modifiers::COMMAND
    };
    assert!(clipboard_output(fixture.draw(vec![key(Key::Z, modifiers)], false)).is_empty());
    assert_eq!(clipboard(fixture).text, expected_clipboard);
}

fn scrivenings() -> (Manuscript, Uuid, [Uuid; 2]) {
    let mut fixture = Manuscript::new("before Alpha after");
    let mut group = Item::new("Group", Kind::Folder);
    let group_id = group.id;
    let mut last = Item::new("Last", Kind::Text);
    last.text = "before Beta after".into();
    let documents = [fixture.body, last.id];
    group
        .children
        .push(fixture.workspace.project.items[0].children.remove(0));
    group.children.push(last);
    fixture.workspace.project.items[0].children.push(group);
    fixture.workspace.open_in_pane(Some(group_id), false);
    fixture.workspace.continuous[0] = true;
    fixture.workspace.preferences.scrivenings.include_group_text = false;
    fixture.workspace.preferences.scrivenings.show_titles = true;
    fixture.workspace.preferences.scrivenings.folders_only = false;
    fixture.draw(vec![], false);
    (fixture, group_id, documents)
}

fn body_part(fixture: &Manuscript, document: Uuid, range: Range<usize>) -> Part {
    Part {
        document,
        widget: scrivenings::body_id(document, false),
        range,
        editable: true,
        text_hash: style_selection::text_hash(&item(fixture, document).text),
    }
}

fn title_part(fixture: &Manuscript, document: Uuid, range: Range<usize>) -> Part {
    Part {
        widget: scrivenings::title_id(document, false),
        text_hash: style_selection::text_hash(&item(fixture, document).title),
        ..body_part(fixture, document, range)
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
fn e_cts_01_menu_and_shortcut_preserve_order_gaps_and_emphasis() {
    for action in 0..3 {
        let menu = action == 0;
        let mut fixture = Manuscript::new("before Alpha GAP Beta after");
        let body = fixture.body;
        style_words(&mut fixture, body, body);
        let source = fixture.workspace.project.get_mut(body).unwrap();
        assert!(source.rich_text.as_mut().unwrap().apply(
            &source.text,
            8..11,
            FormatChange::Italic(true)
        ));
        select_all(&mut fixture, if menu { "Beta" } else { "Alpha" });
        set_witness(&fixture, &format!("Cut witness {action}"));

        let output = match action {
            0 => cut(&mut fixture, true),
            1 => fixture.draw(vec![key(Key::X, Modifiers::COMMAND)], false),
            _ => fixture.draw(vec![Event::Cut], false),
        };
        assert_eq!(clipboard_output(output), ["Alpha\nBeta"]);
        assert_eq!(item(&fixture, body).text, "before  GAP  after");
        let copied = clipboard(&fixture).rich.unwrap();
        assert!(copied.format_at(1).italic);
        assert!(!copied.format_at(6).italic);
        assert_eq!(fixture.selection(body, false), 7..7);
    }
}

#[test]
fn e_cts_02_terminators_and_grouped_history_preserve_clipboard() {
    let mut fixture = Manuscript::new("Alpha\nGAP\nBeta\nLast");
    let body = fixture.body;
    fixture.apply(body, fixture.quote, "Alpha");
    fixture.apply(body, fixture.quote, "Beta");
    select_all(&mut fixture, "Alpha");
    set_witness(&fixture, "paragraph witness");
    let before = snapshot(&fixture, body);

    let expected = "Alpha\n\nBeta\n";
    assert_eq!(clipboard_output(cut(&mut fixture, false)), [expected]);
    assert_eq!(item(&fixture, body).text, "GAP\nLast");
    replay(&mut fixture, false, expected);
    assert_eq!(snapshot(&fixture, body), before);
    assert!(
        !fixture
            .workspace
            .shared_text_history
            .can_replay(item(&fixture, body), false)
    );
    replay(&mut fixture, true, expected);
    assert_eq!(item(&fixture, body).text, "GAP\nLast");
}

#[test]
fn e_cts_03_scrivenings_bodies_and_displayed_title_share_history() {
    for title in [false, true] {
        let (mut fixture, _, documents @ [first, last]) = scrivenings();
        style_words(&mut fixture, first, last);
        if title {
            let parts = vec![
                title_part(&fixture, first, 0..5),
                body_part(&fixture, last, 7..11),
            ];
            install(&mut fixture, &documents, parts);
        } else {
            select_all(&mut fixture, "Alpha");
        }
        set_witness(
            &fixture,
            if title {
                "title witness"
            } else {
                "bodies witness"
            },
        );
        let before = documents.map(|id| snapshot(&fixture, id));

        let expected = if title { "Style\nBeta" } else { "Alpha\nBeta" };
        assert_eq!(clipboard_output(cut(&mut fixture, title)), [expected]);
        assert_eq!(
            item(&fixture, first).title,
            if title { " witness" } else { "Style witness" }
        );
        assert_eq!(
            item(&fixture, first).text,
            if title {
                "before Alpha after"
            } else {
                "before  after"
            }
        );
        assert_eq!(item(&fixture, last).text, "before  after");
        let after = documents.map(|id| snapshot(&fixture, id));
        replay(&mut fixture, false, expected);
        assert_eq!(documents.map(|id| snapshot(&fixture, id)), before);
        assert!(
            !fixture.workspace.scrivenings_sessions[0]
                .history
                .can_replay_session(&fixture.workspace.project, false)
        );
        replay(&mut fixture, true, expected);
        assert_eq!(documents.map(|id| snapshot(&fixture, id)), after);
    }
}

#[test]
fn e_cts_04_later_boundary_or_locked_target_rejects_all_ranges() {
    for menu in [true, false] {
        for variant in 0..3 {
            let (mut fixture, _, documents @ [first, last]) = scrivenings();
            let mut late = match variant {
                0 => body_part(&fixture, last, 7..25),
                1 => title_part(&fixture, last, 1..8),
                _ => body_part(&fixture, last, 7..11),
            };
            late.editable = variant != 2;
            let early = body_part(&fixture, first, 7..12);
            install(&mut fixture, &documents, vec![early, late]);
            let witness = format!("rejection {menu} {variant}");
            set_witness(&fixture, &witness);
            let before = fixture.workspace.project.clone();

            assert!(clipboard_output(cut(&mut fixture, menu)).is_empty());
            assert_eq!(clipboard(&fixture).text, witness);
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
fn e_cts_05_caret_or_stale_view_never_cuts_the_primary_range() {
    for menu in [true, false] {
        for variant in 0..5 {
            let (mut fixture, group, [first, last]) = scrivenings();
            style_words(&mut fixture, first, last);
            if variant != 0 {
                select_all(&mut fixture, "Alpha");
            } else {
                fixture.caret_in("Alpha");
            }
            match variant {
                1 => {
                    fixture.workspace.open_in_pane(Some(first), false);
                    fixture.workspace.continuous[0] = false;
                }
                2 => fixture
                    .workspace
                    .project
                    .get_mut(group)
                    .unwrap()
                    .children
                    .swap(0, 1),
                3 => {
                    fixture.workspace.project.get_mut(last).unwrap().text =
                        "Before Zeta after".into()
                }
                4 => fixture.workspace.project.get_mut(first).unwrap().text = "short".into(),
                _ => {}
            }
            let witness = format!("stale {menu} {variant}");
            set_witness(&fixture, &witness);
            let before = fixture.workspace.project.clone();

            assert!(clipboard_output(cut(&mut fixture, menu)).is_empty());
            assert_eq!(clipboard(&fixture).text, witness);
            assert_eq!(fixture.workspace.project, before);
            assert!(
                !fixture
                    .workspace
                    .shared_text_history
                    .can_replay(item(&fixture, first), false)
            );
            assert!(
                !fixture.workspace.scrivenings_sessions[0]
                    .history
                    .can_replay_session(&fixture.workspace.project, false)
            );
        }
    }
}

#[test]
fn e_cts_06_clipboard_prepare_and_write_failures_keep_manuscript_and_history() {
    for (failure, witness) in [
        (CutClipboardFailure::Prepare, "prepare witness"),
        (CutClipboardFailure::Write, "write witness"),
    ] {
        let (mut fixture, _, [first, last]) = scrivenings();
        style_words(&mut fixture, first, last);
        select_all(&mut fixture, "Alpha");
        set_witness(&fixture, witness);
        fixture
            .context
            .data_mut(|data| data.insert_temp(Id::new("cut clipboard failure"), failure));
        let before = fixture.workspace.project.clone();
        let selected = style_selection::selected_parts(&fixture.context);

        assert!(clipboard_output(cut(&mut fixture, false)).is_empty());
        assert_eq!(clipboard(&fixture).text, witness);
        assert_eq!(fixture.workspace.project, before);
        assert_eq!(style_selection::selected_parts(&fixture.context), selected);
        assert!(
            !fixture.workspace.scrivenings_sessions[0]
                .history
                .can_replay_session(&fixture.workspace.project, false)
        );
    }
}
