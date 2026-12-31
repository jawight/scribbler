use std::cell::Cell;

use eframe::egui::{self, Event, Id, ImeEvent, Key, Modifiers};
use scribbler::{preferences::Preferences, rich_text::CharacterFormat};
use uuid::Uuid;

use super::*;
use crate::{Workspace, rich_view, style_selection};

thread_local! {
    pub(super) static LOCALE: Cell<Option<&'static str>> = const { Cell::new(None) };
}

struct Editor {
    workspace: Workspace,
    ctx: egui::Context,
    document: Uuid,
    body: Id,
}

impl Editor {
    fn new(text: &str) -> Self {
        LOCALE.set(Some("en-US"));
        let mut workspace = Workspace::blank();
        workspace.preferences.correct_spelling_as_you_type = Some(false);
        workspace.preferences.capitalize_sentences = false;
        let document = workspace.selected.unwrap();
        workspace.project.get_mut(document).unwrap().text = text.into();
        let body = Id::new(("body", document, false));
        let ctx = egui::Context::default();
        rich_view::place_caret(&ctx, body, text.chars().count());
        let mut editor = Self {
            workspace,
            ctx,
            document,
            body,
        };
        editor.frame(vec![], true);
        editor
    }

    fn item(&self) -> &Item {
        self.workspace.project.get(self.document).unwrap()
    }

    fn item_mut(&mut self) -> &mut Item {
        self.workspace.project.get_mut(self.document).unwrap()
    }

    fn frame(&mut self, events: Vec<Event>, editable: bool) {
        let _ = self.ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                if !editable {
                    ui.disable();
                }
                self.workspace.edit_text_item(ui, self.document, false);
            },
        );
    }

    fn event(&mut self, event: Event) {
        self.frame(vec![event], true);
    }

    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.event(Event::Text(c.to_string()));
        }
    }

    fn format(&self, byte: usize) -> CharacterFormat {
        self.item()
            .rich_text
            .as_ref()
            .map_or_else(CharacterFormat::default, |rich| rich.format_at(byte))
    }

    fn assert_superscript(&self, expected: Range<usize>) {
        for (byte, _) in self.item().text.char_indices() {
            assert_eq!(
                self.format(byte).superscript,
                i8::from(expected.contains(&byte)),
                "unexpected level at {byte} in {:?}",
                self.item().text
            );
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        LOCALE.set(None);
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
fn e_aos_01_single_unit_delimiters_trigger_after_last_letter() {
    for (ordinal, delimiter, expected) in [
        ("1st", Event::Text(" ".into()), "1st "),
        ("2nd", Event::Text(",".into()), "2nd,"),
        ("3rd", Event::Text(".".into()), "3rd."),
        ("1st", key(Key::Enter, Modifiers::NONE), "1st\n"),
        ("1st", Event::Text("\t".into()), "1st\t"),
    ] {
        let mut editor = Editor::new("");
        assert!(editor.workspace.preferences.superscript_ordinals);
        editor.keys(ordinal);
        editor.assert_superscript(0..0);
        editor.event(delimiter);
        assert_eq!(editor.item().text, expected);
        editor.assert_superscript(1..3);
    }
    let mut editor = Editor::new("1st");
    editor.event(key(Key::Tab, Modifiers::NONE));
    let inserted_tab = editor.item().text == "1st\t";
    assert!(inserted_tab || editor.item().text == "1st");
    editor.assert_superscript(if inserted_tab { 1..3 } else { 0..0 });
}

#[test]
fn e_aos_02_requires_an_exact_ordinal_with_delimiter_boundaries() {
    for (ordinal, expected) in [
        ("11th", 2..4),
        ("11st", 0..0),
        ("2ND", 0..0),
        ("02nd", 0..0),
        ("x1st", 0..0),
        ("x-1st", 3..5),
    ] {
        let mut editor = Editor::new("");
        editor.keys(ordinal);
        editor.keys(" ");
        assert_eq!(editor.item().text, format!("{ordinal} "));
        editor.assert_superscript(expected);
    }

    let mut editor = Editor::new("1sttail");
    rich_view::place_caret(&editor.ctx, editor.body, 3);
    editor.keys(" ");
    assert_eq!(editor.item().text, "1st tail");
    editor.assert_superscript(1..3);
}

#[test]
fn e_aos_03_preferred_language_regional_variants_and_disabled_preference() {
    for (locale, number) in [
        ("fr", "1"),
        ("fr", "2"),
        ("fr-CA", "1"),
        ("fr-CA", "2"),
        ("en-GB", "1"),
    ] {
        let spelling = localized_ordinal(number, locale).unwrap();
        let mut editor = Editor::new(&spelling);
        LOCALE.set(Some(locale));
        editor.keys(" ");
        editor.assert_superscript(number.len()..spelling.len());
    }
    for (locale, eligible) in [("en-US", true), ("es-MX", false), ("fr-CA", false)] {
        let mut editor = Editor::new("1st");
        LOCALE.set(Some(locale));
        editor.keys(" ");
        editor.assert_superscript(if eligible { 1..3 } else { 0..0 });
    }
    let current = || "fr-FR".into();
    let french = localized_ordinal("2", "fr-FR").unwrap();
    assert_eq!(
        suffix_at(&format!("{french} "), french.len(), 1, || {
            preferred_or_current(None, current)
        }),
        Some(1..french.len())
    );
    assert_eq!(preferred_or_current(None, current), "fr-FR");
    assert_eq!(preferred_or_current(Some("en-US".into()), current), "en-US");
    let mut editor = Editor::new("1st");
    let old_preferences: Preferences = serde_json::from_str("{}").unwrap();
    assert!(old_preferences.superscript_ordinals);
    editor.workspace.preferences.superscript_ordinals = false;
    editor.keys(" ");
    editor.assert_superscript(0..0);
}

#[test]
fn e_aos_04_preserves_suffix_traits_and_respects_prior_level_or_refusal() {
    let prepare = |editor: &mut Editor, existing_level| {
        let item = editor.item_mut();
        let rich = item.rich_text.get_or_insert_with(Default::default);
        rich.apply(&item.text, 0..3, FormatChange::Italic(true));
        rich.apply(&item.text, 1..3, FormatChange::Superscript(existing_level));
        rich.apply_font(
            &item.text,
            0..3,
            FontFormat {
                family: "Helvetica".into(),
                half_points: 26,
            },
        );
    };
    for existing_level in [0, 2] {
        let mut control = Editor::new("1st");
        control.workspace.preferences.superscript_ordinals = false;
        prepare(&mut control, existing_level);
        control.keys(" ");

        let mut editor = Editor::new("1st");
        prepare(&mut editor, existing_level);
        editor.keys(" ");
        let rich = editor.item().rich_text.as_ref().unwrap();
        assert_eq!(editor.item().text, "1st ");
        assert_eq!(rich.format_at(0).superscript, 0);
        for at in 1..3 {
            assert!(rich.format_at(at).italic);
            assert_eq!(rich.format_at(at).superscript, existing_level.max(1));
            assert_eq!(
                rich.fonts()
                    .iter()
                    .find(|font| font.range.contains(&at))
                    .unwrap()
                    .format
                    .half_points,
                if existing_level > 0 { 26 } else { 18 }
            );
        }
        assert_eq!(rich.fonts()[0].format.half_points, 26);
        assert_eq!(rich.format_at(3), control.format(3));
        let _ = editor.ctx.run_ui(Default::default(), |ui| {
            let layout = rich_view::document_layout(ui, &editor.item().text, Some(rich), 200.0);
            let section = layout
                .sections
                .iter()
                .find(|part| part.byte_range.start == 1 && part.byte_range.end >= 3)
                .unwrap();
            assert_eq!(section.format.valign, egui::Align::TOP);
            assert_eq!(
                section.format.font_id.size,
                if existing_level > 0 {
                    26.0 * (2.0 / 3.0)
                } else {
                    12.0
                }
            );
        });
    }
    let mut editor = Editor::new("1st");
    editor.workspace.preferences.superscript_ordinals = false;
    editor.keys(" ");
    assert!(!apply(editor.item_mut(), 1..3, |range| {
        assert_eq!(*range, 1..3);
        false
    }));
    assert_eq!(editor.item().text, "1st ");
    editor.assert_superscript(0..0);
}

#[test]
fn e_aos_05_superscript_has_its_own_replayable_history_action() {
    for later_typing in [false, true] {
        let mut editor = Editor::new("near 1st");
        editor.keys(" ");
        assert_eq!(
            editor
                .workspace
                .shared_text_history
                .action(editor.item(), false),
            Some("Superscript")
        );
        if later_typing {
            editor.keys("x");
            editor.event(key(Key::Z, Modifiers::COMMAND));
        }
        assert_eq!(editor.item().text, "near 1st ");
        editor.assert_superscript(6..8);
        editor.event(key(Key::Z, Modifiers::COMMAND));
        assert_eq!(editor.item().text, "near 1st ");
        editor.assert_superscript(0..0);
        editor.event(key(Key::Z, Modifiers::COMMAND));
        assert_eq!(editor.item().text, "near 1st");
        editor.event(key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT));
        assert_eq!(editor.item().text, "near 1st ");
        editor.assert_superscript(0..0);
        editor.event(key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT));
        editor.assert_superscript(6..8);
        if later_typing {
            editor.event(key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT));
            assert_eq!(editor.item().text, "near 1st x");
            editor.assert_superscript(6..8);
        }
    }
}

#[test]
fn e_aos_06_accepted_paste_composition_and_primary_only_typing() {
    let mut editor = Editor::new("");
    editor.event(Event::Paste("1st ".into()));
    assert_eq!(editor.item().text, "1st ");
    editor.assert_superscript(0..0);

    for event in [Event::Text(" ".into()), Event::Paste(" ".into())] {
        let mut editor = Editor::new("1st");
        editor.event(event);
        assert_eq!(editor.item().text, "1st ");
        editor.assert_superscript(1..3);
    }

    let mut editor = Editor::new("1st");
    for event in [
        ImeEvent::Enabled,
        ImeEvent::Preedit(" ".into()),
        ImeEvent::Commit(" ".into()),
        ImeEvent::Disabled,
    ] {
        editor.event(Event::Ime(event));
    }
    assert_eq!(editor.item().text, "1st ");
    editor.assert_superscript(1..3);

    let mut editor = Editor::new("1st");
    editor
        .ctx
        .memory_mut(|memory| memory.surrender_focus(editor.body));
    editor.frame(vec![Event::Text(" ".into())], false);
    assert_eq!(editor.item().text, "1st");
    editor.assert_superscript(0..0);

    let mut editor = Editor::new("1stAlpha GAP Beta");
    let text = editor.item().text.clone();
    let hash = style_selection::text_hash(&text);
    let parts = [3..8, 13..17]
        .into_iter()
        .map(|range| style_selection::Part {
            document: editor.document,
            widget: editor.body,
            range,
            editable: true,
            text_hash: hash,
        })
        .collect();
    style_selection::install(
        &editor.ctx,
        editor.workspace.project.id,
        style_selection::View::Single(editor.body),
        parts,
        &text,
    );
    editor.keys(" ");
    assert_eq!(editor.item().text, "1st  GAP Beta");
    editor.assert_superscript(1..3);
}
