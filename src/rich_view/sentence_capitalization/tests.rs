use eframe::egui::{self, Event, Id, ImeEvent, Key, Modifiers, TextEdit};
use scribbler::{preferences::Preferences, rich_text::FormatChange};
use uuid::Uuid;

use super::*;
use crate::{Workspace, rich_view};

struct Editor {
    workspace: Workspace,
    ctx: egui::Context,
    document: Uuid,
}

impl Editor {
    fn new(text: &str) -> Self {
        let mut workspace = Workspace::blank();
        workspace.preferences.correct_spelling_as_you_type = Some(false);
        let document = workspace.selected.unwrap();
        workspace.project.get_mut(document).unwrap().text = text.into();
        let mut editor = Self {
            workspace,
            ctx: egui::Context::default(),
            document,
        };
        editor.focus(false);
        editor.frame(vec![], true, false);
        editor
    }

    fn id(&self, secondary: bool) -> Id {
        Id::new(("body", self.document, secondary))
    }

    fn focus(&self, secondary: bool) {
        rich_view::place_caret(
            &self.ctx,
            self.id(secondary),
            self.item().text.chars().count(),
        );
    }

    fn item(&self) -> &Item {
        self.workspace.project.get(self.document).unwrap()
    }

    fn frame(&mut self, events: Vec<Event>, editable: bool, secondary: bool) {
        let _ = self.ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                if !editable {
                    ui.disable();
                }
                self.workspace.edit_text_item(ui, self.document, secondary);
            },
        );
    }

    fn event(&mut self, event: Event) {
        self.frame(vec![event], true, false);
    }

    fn type_text(&mut self, value: &str) {
        for c in value.chars() {
            self.event(Event::Text(c.to_string()));
        }
    }

    fn assert_caret_at_end(&self) {
        let cursor = TextEdit::load_state(&self.ctx, self.id(false))
            .unwrap()
            .cursor
            .char_range()
            .unwrap();
        assert!(cursor.is_empty());
        assert_eq!(cursor.primary.index, self.item().text.chars().count());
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

#[test]
fn e_asc_01_defaults_delayed_triggers_and_preference() {
    let old: Preferences = serde_json::from_str("{}").unwrap();
    assert!(old.capitalize_sentences);
    for (trigger, suffix) in [
        (Event::Text(" ".into()), " "),
        (Event::Text(",".into()), ","),
        (Event::Text(".".into()), "."),
        (Event::Text("\t".into()), "\t"),
        (key(Key::Enter, Modifiers::NONE), "\n"),
    ] {
        for enabled in [true, false] {
            let mut editor = Editor::new("");
            assert!(editor.workspace.preferences.capitalize_sentences);
            editor.workspace.preferences.capitalize_sentences = enabled;
            editor.type_text("hello");
            assert_eq!(editor.item().text, "hello");
            editor.event(trigger.clone());
            let word = if enabled { "Hello" } else { "hello" };
            assert_eq!(editor.item().text, format!("{word}{suffix}"));
        }
    }
    let mut editor = Editor::new("hello");
    editor.workspace.preferences.capitalize_sentences = false;
    editor.type_text(" ");
    editor.workspace.preferences.capitalize_sentences = true;
    editor.type_text("world ");
    assert_eq!(editor.item().text, "hello world ");
    for enabled in [true, false] {
        let mut editor = Editor::new("Maybe ");
        editor.workspace.preferences.capitalize_sentences = enabled;
        editor.type_text("i ");
        assert_eq!(editor.item().text, "Maybe i ");
    }
}

#[test]
fn e_asc_02_boundary_and_candidate_eligibility() {
    for (start, expected) in [
        ("One. hello", "One. Hello "),
        ("One! hello", "One! Hello "),
        ("One? hello", "One? Hello "),
        ("One\nhello", "One\nHello "),
        ("One\r hello", "One\r Hello "),
        ("One\x0c hello", "One\x0c Hello "),
        ("One.\" hello", "One.\" Hello "),
        ("One.” hello", "One.” Hello "),
        ("One.hello", "One.hello "),
        ("One?hello", "One?hello "),
        ("One. 2hello", "One. 2hello "),
        ("One. Hello", "One. Hello "),
        ("hello world", "hello world "),
        ("", " "),
    ] {
        let mut editor = Editor::new(start);
        editor.type_text(" ");
        assert_eq!(editor.item().text, expected, "{start:?}");
    }

    let mut editor = Editor::new("hello");
    editor.type_text("🍀");
    assert_eq!(editor.item().text, "hello🍀");
}

#[test]
fn e_asc_03_sentence_exceptions() {
    for (word, trigger) in [("e", "."), ("http", ":"), ("hTtPs", ":"), ("ftp", ":")] {
        let mut editor = Editor::new(word);
        editor.type_text(trigger);
        assert_eq!(editor.item().text, format!("{word}{trigger}"));
    }
    for prefix in ["i.e. ", "e.g. ", "… ", "\"-", "\"- ", "\"–", "“—"] {
        let mut editor = Editor::new(&format!("{prefix}hello"));
        editor.type_text(" ");
        assert_eq!(editor.item().text, format!("{prefix}hello "));
    }
    let mut editor = Editor::new("One. hello");
    editor.type_text(" ");
    assert_eq!(editor.item().text, "One. Hello ");
}

#[test]
fn e_asc_04_preserves_styles_and_expanded_cursor_across_undo_redo() {
    let mut editor = Editor::new("ﬃle");
    let item = editor.workspace.project.get_mut(editor.document).unwrap();
    let rich = item.rich_text.get_or_insert_with(Default::default);
    rich.apply(&item.text, 0.."ﬃ".len(), FormatChange::Bold(true));
    rich.apply(
        &item.text,
        "ﬃ".len()..item.text.len(),
        FormatChange::Italic(true),
    );
    editor.type_text(" ");
    assert_eq!(editor.item().text, "FFIle ");
    assert_eq!(
        editor
            .workspace
            .shared_text_history
            .action(editor.item(), false),
        Some(ACTION)
    );
    let rich = editor.item().rich_text.as_ref().unwrap();
    assert!((0..3).all(|byte| rich.format_at(byte).bold));
    assert!(rich.format_at(3).italic);
    assert!(!rich.format_at(3).bold);
    editor.assert_caret_at_end();

    editor.event(key(Key::Z, Modifiers::COMMAND));
    assert_eq!(editor.item().text, "ﬃle ");
    assert!(editor.item().rich_text.as_ref().unwrap().format_at(0).bold);
    editor.assert_caret_at_end();
    editor.event(key(Key::Z, Modifiers::COMMAND));
    assert_eq!(editor.item().text, "ﬃle");
    editor.event(key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT));
    assert_eq!(editor.item().text, "ﬃle ");
    editor.event(key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT));
    assert_eq!(editor.item().text, "FFIle ");
    editor.assert_caret_at_end();

    let mut disabled = Editor::new("hello");
    disabled.frame(vec![Event::Text(" ".into())], false, false);
    // The already focused widget still accepts the TextEdit event. Its disabled
    // container vetoes the separate automatic edit.
    assert_eq!(disabled.item().text, "hello ");
    let mut unfocused = Editor::new("hello");
    unfocused
        .ctx
        .memory_mut(|memory| memory.surrender_focus(unfocused.id(false)));
    unfocused.type_text(" ");
    assert_eq!(unfocused.item().text, "hello");
}

#[test]
fn e_asc_05_uses_fallback_with_either_spelling_setting() {
    for automatic in [false, true] {
        for capitalize in [false, true] {
            let mut editor = Editor::new("hello");
            editor.workspace.preferences.correct_spelling_as_you_type = Some(automatic);
            editor.workspace.preferences.capitalize_sentences = capitalize;
            editor.type_text(" ");
            let expected = if capitalize { "Hello " } else { "hello " };
            assert_eq!(editor.item().text, expected);
        }
    }
    assert!(is_sentence_case_proposal("One. hello ", &(5..10), "Hello"));
    assert!(!is_sentence_case_proposal("a hello ", &(2..7), "Hello"));
    assert!(!is_sentence_case_proposal("teh ", &(0..3), "The"));
    assert!(is_sentence_case_proposal("i.e. hello ", &(5..10), "Hello"));
}

#[test]
fn e_asc_06_committed_input_and_split_panes() {
    let mut editor = Editor::new("");
    editor.event(Event::Paste("hello ".into()));
    assert_eq!(editor.item().text, "hello ");

    let mut editor = Editor::new("hello");
    editor.event(Event::Paste(" ".into()));
    assert_eq!(editor.item().text, "Hello ");

    let mut editor = Editor::new("hello");
    editor.event(Event::Ime(ImeEvent::Enabled));
    editor.event(Event::Ime(ImeEvent::Preedit(" ".into())));
    assert_eq!(editor.item().text, "hello ");
    editor.event(Event::Ime(ImeEvent::Commit(" ".into())));
    assert_eq!(editor.item().text, "Hello ");

    // The widget receives two separate events in one frame.
    let mut editor = Editor::new("hello");
    editor.frame(
        vec![
            Event::Text(".".into()),
            Event::Text(" ".into()),
            Event::Text("another".into()),
            Event::Text(" ".into()),
        ],
        true,
        false,
    );
    assert_eq!(editor.item().text, "Hello. Another ");

    let mut editor = Editor::new("hello");
    let mut second_item = Item::new("Second", scribbler::project::Kind::Text);
    second_item.text = "another".into();
    let second = editor
        .workspace
        .project
        .add_after(second_item, editor.document)
        .unwrap();
    for (document, secondary, expected_first, expected_second) in [
        (editor.document, false, "Hello ", "another"),
        (second, true, "Hello ", "Another "),
    ] {
        let id = Id::new(("body", document, secondary));
        let caret = editor
            .workspace
            .project
            .get(document)
            .unwrap()
            .text
            .chars()
            .count();
        rich_view::place_caret(&editor.ctx, id, caret);
        let _ = editor.ctx.run_ui(
            egui::RawInput {
                events: vec![Event::Text(" ".into())],
                ..Default::default()
            },
            |ui| {
                ui.columns(2, |columns| {
                    editor
                        .workspace
                        .edit_text_item(&mut columns[0], editor.document, false);
                    editor
                        .workspace
                        .edit_text_item(&mut columns[1], second, true);
                });
            },
        );
        assert_eq!(editor.item().text, expected_first);
        assert_eq!(
            editor.workspace.project.get(second).unwrap().text,
            expected_second
        );
    }
}
