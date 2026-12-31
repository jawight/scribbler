use std::{any::TypeId, ops::Range};

use crate::rich_view::{ordinal, sentence_capitalization};
use eframe::egui::{Event, Id, ImeEvent, TextBuffer, Ui, text::CCursor, text_edit::TextEditOutput};
use scribbler::preferences::{PunctuationPreferences, Substitutions};

pub(super) fn menu(ui: &mut Ui, settings: &mut Substitutions) -> bool {
    ui.menu_button("Substitutions", |ui| {
        let quotes = ui.checkbox(&mut settings.quotes, "Smart Quotes").changed();
        let dashes = ui
            .checkbox(&mut settings.dashes_ellipses, "Smart Dashes and Ellipses")
            .changed();
        quotes || dashes
    })
    .inner
    .unwrap_or(false)
}

pub(super) fn preferences(ui: &mut Ui, preferences: &mut PunctuationPreferences) -> bool {
    ui.collapsing("Punctuation", |ui| {
        let mut changed = ui
            .checkbox(
                &mut preferences.new_project.quotes,
                "Smart Quotes in new projects",
            )
            .changed();
        changed |= ui
            .checkbox(
                &mut preferences.new_project.dashes_ellipses,
                "Smart Dashes and Ellipses in new projects",
            )
            .changed();
        changed |= ui
            .checkbox(
                &mut preferences.script_overrides.quotes,
                "Disable Smart Quotes in Scriptwriting Mode",
            )
            .changed();
        changed |= ui
            .checkbox(
                &mut preferences.script_overrides.dashes_ellipses,
                "Disable Smart Dashes and Ellipses in Scriptwriting Mode",
            )
            .changed();
        changed |= ui
            .checkbox(
                &mut preferences.comment_anchor_punctuation,
                "Allow punctuation as a converted comment anchor",
            )
            .changed();
        changed
    })
    .body_returned
    .unwrap_or(false)
}

pub(super) fn edit(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    settings: Substitutions,
    programmatic: bool,
    draw: impl FnOnce(&mut Ui, &mut dyn TextBuffer) -> TextEditOutput,
) -> TextEditOutput {
    edit_with_insertions(
        ui,
        id,
        text,
        settings,
        programmatic,
        Insertions::default(),
        draw,
    )
}

pub(super) fn edit_with_insertions(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    settings: Substitutions,
    programmatic: bool,
    insertions: Insertions<'_>,
    draw: impl FnOnce(&mut Ui, &mut dyn TextBuffer) -> TextEditOutput,
) -> TextEditOutput {
    let key = id.with("smart typography dash");
    let pending = ui.data_mut(|data| data.remove_temp::<usize>(key));
    if programmatic
        || !ui.is_enabled()
        || (settings == Substitutions::default() && insertions.is_empty())
    {
        return draw(ui, text);
    }

    // TextEdit delegates typing, paste and IME to the same buffer method. Mark
    // only typed punctuation for this call, leaving its cursor and Undo in charge.
    let marker = ui.input_mut(|input| {
        if !input
            .events
            .iter()
            .any(|event| matches!(event, Event::Text(text) if eligible(text, settings)))
        {
            return None;
        }
        let size = input
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Text(text)
                | Event::Paste(text)
                | Event::Ime(ImeEvent::Preedit(text) | ImeEvent::Commit(text)) => {
                    Some(text.bytes().take_while(|byte| *byte == 0).count())
                }
                _ => None,
            })
            .max()
            .unwrap_or_default()
            + 1;
        let marker = "\0".repeat(size);
        for event in &mut input.events {
            if let Event::Text(text) = event
                && eligible(text, settings)
            {
                text.insert_str(0, &marker);
            }
        }
        Some(marker)
    });

    let mut buffer = Buffer {
        text,
        marker: marker.as_deref(),
        pending_dash: pending,
        quotes: None,
        insertions,
    };
    let output = draw(ui, &mut buffer);
    if let Some(marker) = &marker {
        ui.input_mut(|input| {
            for event in &mut input.events {
                if let Event::Text(text) = event
                    && text.starts_with(marker)
                {
                    text.drain(..marker.len());
                }
            }
        });
    }
    if let Some(pending) = buffer.pending_dash
        && output.response.has_focus()
        && output
            .cursor_range
            .is_some_and(|cursor| cursor.is_empty() && cursor.primary.index == pending)
    {
        ui.data_mut(|data| data.insert_temp(key, pending));
    }
    output
}

fn eligible(input: &str, settings: Substitutions) -> bool {
    match input {
        "\"" | "'" => settings.quotes,
        "-" | "." => settings.dashes_ellipses,
        _ => false,
    }
}

type QuoteStyle = [(String, String); 2];

#[derive(Default)]
pub(super) struct Insertions<'a> {
    pub(super) ordinals: Option<&'a mut ordinal::Insertions>,
    pub(super) sentences: Option<&'a mut sentence_capitalization::Insertions>,
}

impl Insertions<'_> {
    fn is_empty(&self) -> bool {
        self.ordinals.is_none() && self.sentences.is_none()
    }

    fn changed(&mut self, text: &str, replaced: Range<usize>, inserted_bytes: usize) {
        if let Some(ordinals) = &mut self.ordinals {
            ordinals.changed(text, replaced.clone(), inserted_bytes);
        }
        if let Some(sentences) = &mut self.sentences {
            sentences.changed(text, replaced, inserted_bytes);
        }
    }

    fn clear(&mut self) {
        if let Some(ordinals) = &mut self.ordinals {
            ordinals.clear();
        }
        if let Some(sentences) = &mut self.sentences {
            sentences.clear();
        }
    }
}

struct Buffer<'a> {
    text: &'a mut String,
    marker: Option<&'a str>,
    pending_dash: Option<usize>,
    quotes: Option<QuoteStyle>,
    insertions: Insertions<'a>,
}

impl TextBuffer for Buffer<'_> {
    fn is_mutable(&self) -> bool {
        true
    }

    fn as_str(&self) -> &str {
        self.text
    }

    fn insert_text(&mut self, text: &str, char_index: usize) -> usize {
        self.pending_dash = None;
        let at = self.byte_index_from_char_index(char_index);
        let inserted = self.text.insert_text(text, char_index);
        self.insertions.changed(self.text, at..at, text.len());
        inserted
    }

    fn delete_char_range(&mut self, range: Range<usize>) {
        if !range.is_empty() {
            self.pending_dash = None;
            let replaced = self.byte_index_from_char_index(range.start)
                ..self.byte_index_from_char_index(range.end);
            self.text.delete_char_range(range);
            self.insertions.changed(self.text, replaced, 0);
        }
    }

    fn replace_with(&mut self, text: &str) {
        self.pending_dash = None;
        self.text.replace_with(text);
        self.insertions.clear();
    }

    fn insert_text_at(&mut self, caret: &mut CCursor, text: &str, char_limit: usize) {
        let Some(input) = self.marker.and_then(|marker| text.strip_prefix(marker)) else {
            let at = self.byte_index_from_char_index(caret.index);
            let before = self.text.len();
            self.text.insert_text_at(caret, text, char_limit);
            self.insertions
                .changed(self.text, at..at, self.text.len() - before);
            self.pending_dash = None;
            return;
        };
        let pending = self.pending_dash.take();
        let at = self.byte_index_from_char_index(caret.index);
        let before = &self.text[..at];
        let (remove, replacement) = match input {
            "-" if pending == Some(caret.index) && before.ends_with('—') => return,
            "-" if before.ends_with('-') => (1, "—"),
            "." if before.ends_with("..") => (2, "…"),
            "\"" | "'" => {
                let quotes = self.quotes.get_or_insert_with(system_quotes);
                (0, quote(quotes, before, input))
            }
            _ => (0, input),
        };
        let replaced = at - remove..at;
        self.text.replace_range(replaced.clone(), replacement);
        self.insertions
            .changed(self.text, replaced, replacement.len());
        caret.index = caret.index - remove + replacement.chars().count();
        if replacement == "—" {
            self.pending_dash = Some(caret.index);
        }
    }

    fn type_id(&self) -> TypeId {
        TypeId::of::<Buffer<'static>>()
    }
}

fn quote<'a>(quotes: &'a QuoteStyle, before: &str, input: &str) -> &'a str {
    let (open, close) = &quotes[usize::from(input == "'")];
    let opening = before
        .chars()
        .next_back()
        .is_none_or(|last| last.is_whitespace() || matches!(last, '(' | '[' | '{' | '—' | '–'))
        || quotes.iter().any(|(open, _)| before.ends_with(open));
    if opening { open } else { close }
}

pub(crate) fn system_quotes() -> QuoteStyle {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::NSLocale;

        let configured = super::proofreading::configured_smart_quotes();
        if let Ok(quotes) = configured.try_into() {
            return quotes;
        }
        let locale = NSLocale::autoupdatingCurrentLocale();
        let quotes = [
            (
                locale.quotationBeginDelimiter().to_string(),
                locale.quotationEndDelimiter().to_string(),
            ),
            (
                locale.alternateQuotationBeginDelimiter().to_string(),
                locale.alternateQuotationEndDelimiter().to_string(),
            ),
        ];
        if quotes
            .iter()
            .all(|(open, close)| !open.is_empty() && !close.is_empty())
        {
            return quotes;
        }
    }
    [("“".into(), "”".into()), ("‘".into(), "’".into())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FocusView, ReferenceBodyView, Workspace};
    use eframe::egui::{self, Key, Modifiers, TextEdit};
    use scribbler::{preferences::PageViewChoice, rich_text::FormatChange};
    use uuid::Uuid;

    const BOTH: Substitutions = Substitutions {
        quotes: true,
        dashes_ellipses: true,
    };

    struct Editor {
        workspace: Workspace,
        ctx: egui::Context,
        item: Uuid,
        body: Id,
    }

    impl Editor {
        fn new(settings: Substitutions) -> Self {
            let mut workspace = Workspace::blank();
            workspace.preferences.capitalize_sentences = false;
            workspace.project.substitutions = settings;
            let item = workspace.selected.unwrap();
            workspace.project.get_mut(item).unwrap().text.clear();
            let body = Id::new(("body", item, false));
            let ctx = egui::Context::default();
            ctx.memory_mut(|memory| memory.request_focus(body));
            let mut editor = Self {
                workspace,
                ctx,
                item,
                body,
            };
            editor.frame(Vec::new());
            editor
        }

        fn frame(&mut self, events: Vec<Event>) {
            let _ = self.ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    if self.workspace.focus.is_some() {
                        self.workspace.focus_view(ui);
                    } else {
                        self.workspace.edit_text_item(ui, self.item, false);
                    }
                },
            );
        }

        fn type_keys(&mut self, characters: &str) {
            for key in characters.chars() {
                self.frame(vec![Event::Text(key.to_string())]);
            }
        }

        fn text(&self) -> &str {
            &self.workspace.project.get(self.item).unwrap().text
        }

        fn caret(&self) -> usize {
            TextEdit::load_state(&self.ctx, self.body)
                .unwrap()
                .cursor
                .char_range()
                .unwrap()
                .primary
                .index
        }

        fn undo(&mut self) {
            self.frame(vec![Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }]);
        }
    }

    #[test]
    fn editor_smart_typography_a01_timing_quotes_and_independent_switches() {
        let [(double_open, double_close), (single_open, single_close)] = system_quotes();
        let mut editor = Editor::new(BOTH);
        for (input, expected) in [
            ("-", "-"),
            ("-", "—"),
            ("-", "—"),
            (".", "—."),
            (".", "—.."),
            (".", "—…"),
        ] {
            editor.type_keys(input);
            assert_eq!(editor.text(), expected);
        }
        editor.type_keys(" \"word\" 'word' can't");
        assert_eq!(
            editor.text(),
            format!(
                "—… {double_open}word{double_close} {single_open}word{single_close} can{single_close}t"
            )
        );

        editor.workspace.project.substitutions.quotes = false;
        editor.type_keys(" \"word\" --...");
        assert!(editor.text().ends_with(" \"word\" —…"));
        editor.workspace.project.substitutions = Substitutions {
            quotes: true,
            dashes_ellipses: false,
        };
        editor.type_keys(" \"word\" --...");
        assert!(
            editor
                .text()
                .ends_with(&format!(" {double_open}word{double_close} --..."))
        );
        assert_eq!(editor.caret(), editor.text().chars().count());
    }

    #[test]
    fn editor_smart_typography_a02_modes_and_quotation_delimiters() {
        let [(open, close), _] = system_quotes();
        for (script, overrides, expected) in [
            (false, BOTH, format!("{open}Word{close} —…")),
            (
                true,
                Substitutions::default(),
                format!("{open}Word{close} —…"),
            ),
            (
                true,
                Substitutions {
                    quotes: true,
                    dashes_ellipses: false,
                },
                "\"Word\" —…".to_owned(),
            ),
            (
                true,
                Substitutions {
                    quotes: false,
                    dashes_ellipses: true,
                },
                format!("{open}Word{close} --..."),
            ),
            (true, BOTH, "\"Word\" --...".to_owned()),
        ] {
            let mut editor = Editor::new(BOTH);
            editor.workspace.preferences.punctuation.script_overrides = overrides;
            editor
                .workspace
                .project
                .get_mut(editor.item)
                .unwrap()
                .set_script_mode(script, &scribbler::scriptwriting::ScriptFormat::default());
            editor.type_keys("\"Word\" --...");
            assert_eq!(editor.text(), expected);
            assert_eq!(editor.workspace.project.substitutions, BOTH);
        }

        let mut editor = Editor::new(BOTH);
        editor.workspace.focus = Some(FocusView {
            previous_fullscreen: false,
            paper_width: 650.0,
            dim: 0.5,
        });
        editor.type_keys("\"Word\" --...");
        assert_eq!(editor.text(), format!("{open}Word{close} —…"));

        let body = Id::new("quick reference punctuation");
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(
            egui::RawInput {
                events: [' ', '-', '-', '.', '.', '.']
                    .map(|c| Event::Text(c.to_string()))
                    .into(),
                ..Default::default()
            },
            |ui| {
                editor.workspace.draw_reference_body(
                    ui,
                    editor.item,
                    body,
                    true,
                    true,
                    ReferenceBodyView::QuickReference(PageViewChoice::default(), &mut false),
                );
            },
        );
        assert_eq!(editor.text(), format!("{open}Word{close} —… —…"));

        let alternate = [
            ("«\u{202f}".into(), "\u{202f}»".into()),
            ("‹".into(), "›".into()),
        ];
        assert_eq!(quote(&alternate, "", "\""), "«\u{202f}");
        assert_eq!(quote(&alternate, "«\u{202f}", "'"), "‹");
        assert_eq!(quote(&alternate, "can", "'"), "›");
        assert_eq!(quote(&alternate, "word", "\""), "\u{202f}»");
    }

    #[test]
    fn editor_smart_typography_a03_undo_rich_format_and_input_paths() {
        let [(open, _), _] = system_quotes();
        for (sequence, substituted) in [("\"", open.as_str()), ("--", "—"), ("...", "…")] {
            for suffix in ["", "a"] {
                let mut editor = Editor::new(BOTH);
                editor.type_keys(sequence);
                editor.type_keys(suffix);
                assert_eq!(editor.text(), format!("{substituted}{suffix}"));
                editor.undo();
                assert_eq!(editor.text(), "");
                assert_eq!(editor.caret(), 0);
            }
        }

        let mut editor = Editor::new(BOTH);
        editor.frame(vec![Event::Paste("\" -- ...".into())]);
        for event in [
            ImeEvent::Enabled,
            ImeEvent::Preedit("'".into()),
            ImeEvent::Commit("'".into()),
            ImeEvent::Disabled,
        ] {
            editor.frame(vec![Event::Ime(event)]);
        }
        assert_eq!(editor.text(), "\" -- ...'");
        editor.type_keys("..");
        let _ = editor.ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::rich_view::queue_timestamp(ui, editor.body, "\" -- ...'..", ".".into());
            editor.workspace.edit_text_item(ui, editor.item, false);
        });
        assert_eq!(editor.text(), "\" -- ...'...");

        let mut editor = Editor::new(BOTH);
        editor.type_keys("éa-");
        let item = editor.workspace.project.get_mut(editor.item).unwrap();
        item.rich_text.get_or_insert_with(Default::default).apply(
            &item.text,
            0..item.text.len(),
            FormatChange::Bold(true),
        );
        editor.type_keys("-");
        assert_eq!(editor.text(), "éa—");
        assert_eq!(editor.caret(), 3);
        let item = editor.workspace.project.get(editor.item).unwrap();
        assert!(item.rich_text.as_ref().unwrap().format_at("éa".len()).bold);
    }
}
