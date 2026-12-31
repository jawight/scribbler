use std::{collections::VecDeque, ops::Range};

use eframe::egui::{self, Id, Key, Modifiers, ViewportId};
use scribbler::project::Item;

use crate::find_view::{RegexUndoHistory, character_cursor, select_editor};

#[cfg(target_os = "macos")]
#[path = "spell_check_macos.rs"]
mod native;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Find,
    Show,
}

pub(super) fn shortcut(ctx: &egui::Context) -> (bool, Option<Command>) {
    if !cfg!(target_os = "macos") {
        return (false, None);
    }
    ctx.input_mut(|input| {
        let command = Modifiers::COMMAND;
        let toggle = input.consume_key(command, Key::Backslash);
        let panel = input.consume_key(command | Modifiers::SHIFT, Key::Semicolon)
            || input.consume_key(command | Modifiers::SHIFT, Key::Colon)
            || input.consume_key(command, Key::Colon);
        let action = if panel {
            Some(Command::Show)
        } else if input.consume_key(command, Key::Semicolon) {
            Some(Command::Find)
        } else {
            None
        };
        (toggle, action)
    })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Settings {
    pub live: bool,
    pub grammar: bool,
    pub automatic: bool,
}

impl Settings {
    pub(super) fn read(project: &scribbler::project::Project, automatic: bool) -> Self {
        Self {
            live: project.check_spelling_while_typing,
            grammar: project.check_grammar_with_spelling,
            automatic,
        }
    }

    pub(super) fn write(self, project: &mut scribbler::project::Project) {
        project.check_spelling_while_typing = self.live;
        project.check_grammar_with_spelling = self.grammar;
    }
}

pub(super) fn menu(ui: &mut egui::Ui, settings: &mut Settings) -> Option<Command> {
    ui.menu_button("Spelling and Grammar", |ui| {
        let mut action = None;
        ui.add_enabled_ui(cfg!(target_os = "macos"), |ui| {
            for (command, label, shortcut) in [
                (Command::Show, "Show Spelling and Grammar", "⌘:"),
                (Command::Find, "Check Document Now", "⌘;"),
            ] {
                if ui
                    .add(egui::Button::new(label).shortcut_text(shortcut))
                    .clicked()
                {
                    action = Some(command);
                    ui.close();
                }
            }
            ui.separator();
            ui.checkbox(&mut settings.live, "Check Spelling While Typing")
                .on_hover_text("⌘\\");
            ui.checkbox(&mut settings.grammar, "Check Grammar With Spelling");
            ui.checkbox(&mut settings.automatic, "Correct Spelling Automatically");
            ui.separator();
        });
        crate::linguistic_focus::menu(ui);
        action
    })
    .inner
    .flatten()
}

type Target = (ViewportId, Id);

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Spelling,
    Grammar,
}

struct Check {
    kind: Kind,
    range: Range<usize>,
}

struct Cached {
    source: String,
    checks: Vec<Check>,
    settings: Settings,
    dictionary: native::Revision,
}

#[derive(Default)]
pub(super) struct Session {
    pub(super) settings: Settings,
    service: native::Service,
    active: Option<(Target, uuid::Uuid)>,
    last_replacement: Option<(Target, uuid::Uuid, String)>,
    pending: Option<(ViewportId, Command)>,
    cache: VecDeque<(Target, Cached)>,
    popup: Option<(Target, Range<usize>, String)>,
    panel_result: Option<(Target, Range<usize>, String)>,
    undo: RegexUndoHistory,
}

impl Session {
    pub(super) fn request(&mut self, ctx: &egui::Context, command: Command) {
        self.pending = Some((ctx.viewport_id(), command));
        ctx.request_repaint();
    }

    pub(super) fn active_editor(&self, ctx: &egui::Context) -> Option<(Id, uuid::Uuid)> {
        let ((viewport, editor), document) = self.active?;
        (viewport == ctx.viewport_id()).then_some((editor, document))
    }

    pub(super) fn clear_document_history(&mut self, document: uuid::Uuid) {
        self.undo.clear_document(document);
    }

    pub(super) fn prepare_undo(&self, ui: &egui::Ui, id: Id, item: &Item) {
        let ctx = ui.ctx();
        let Some((target, document, text)) = &self.last_replacement else {
            return;
        };
        if *target != (ctx.viewport_id(), id)
            || *document != item.id
            || *text != item.text
            || !ui.is_enabled()
            || !ui.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event, egui::Event::Key { key: Key::Z, pressed: true, modifiers, .. }
                            if modifiers.matches_logically(Modifiers::COMMAND) && !modifiers.shift
                    )
                })
            })
        {
            return;
        }

        // Find Next can move the selection away from the replacement caret.
        // Fold cursor-only undo points into the replacement before TextEdit
        // processes Undo, preserving the edit's original text and selection.
        if self.active == Some((*target, *document))
            && ui.memory(|memory| memory.focused().is_none())
            && !self.service.panel_visible()
        {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        if ui.memory(|memory| memory.has_focus(id)) {
            align_undo_selection(ctx, id, text);
        }
    }

    pub(super) fn restore(
        &self,
        ui: &egui::Ui,
        id: Id,
        item: &Item,
    ) -> Option<(&str, &Option<scribbler::rich_text::RichText>)> {
        self.undo.restore(ui, id, item)
    }

    pub(super) fn underline(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        text: &str,
        layout: &mut egui::text::LayoutJob,
    ) {
        if !self.settings.live && !self.settings.grammar {
            return;
        }
        let target = (ctx.viewport_id(), id);
        let dictionary = self.service.revision();
        let index = self.cache.iter().position(|(key, _)| *key == target);
        let cached = index.and_then(|index| self.cache.remove(index));
        let (_, mut cached) = cached.unwrap_or_else(|| {
            (
                target,
                Cached {
                    source: String::new(),
                    checks: Vec::new(),
                    settings: Settings::default(),
                    dictionary: dictionary.clone(),
                },
            )
        });
        if cached.source != text
            || cached.settings.live != self.settings.live
            || cached.settings.grammar != self.settings.grammar
            || cached.dictionary != dictionary
        {
            cached.checks = self
                .service
                .check(text, self.settings.live, self.settings.grammar);
            text.clone_into(&mut cached.source);
            cached.settings = self.settings;
            cached.dictionary = dictionary;
        }
        add_underlines(layout, &cached.checks);
        self.cache.push_front((target, cached));
        self.cache.truncate(12);
    }

    pub(super) fn after_edit(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        item: &mut Item,
        typing_baseline: Option<&str>,
        output: &egui::text_edit::TextEditOutput,
        before_autocorrection: Option<&mut Option<crate::rich_view::TextSnapshot>>,
    ) -> bool {
        if !cfg!(target_os = "macos") || !ui.is_enabled() {
            return false;
        }
        let ctx = ui.ctx();
        let target = (ctx.viewport_id(), id);
        if output.response.has_focus() {
            self.active = Some((target, item.id));
            self.service.attach(ctx, id);
        }
        let selection = output
            .cursor_range
            .or_else(|| output.state.cursor.char_range())
            .and_then(|cursor| {
                let range = cursor.as_sorted_char_range();
                Some(
                    crate::char_byte(&item.text, range.start)?
                        ..crate::char_byte(&item.text, range.end)?,
                )
            });
        let caret = selection.as_ref().map_or(0, |range| range.end);
        if self.service.panel_visible() {
            // Native Learn and language changes can originate inside the panel.
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        if let Some(action) = self.service.take_action(target) {
            match action {
                native::PanelAction::Find => self.find(ui, id, item, output, caret, true),
                native::PanelAction::Change(replacement) => {
                    if let Some((_, range, _)) = self
                        .valid_panel_result(target, &item.text, selection.as_ref())
                        .cloned()
                    {
                        let changed = self.replace(ctx, id, item, range, &replacement);
                        if changed {
                            self.panel_result = None;
                            self.service.show_word("");
                        }
                        return changed;
                    }
                }
                native::PanelAction::Ignore(word) => {
                    if let Some((_, range, original)) = self
                        .valid_panel_result(target, &item.text, selection.as_ref())
                        .cloned()
                        && (word.is_empty() || word == original)
                    {
                        let end = range.end;
                        self.service.ignore(&original);
                        self.invalidate(ctx);
                        self.find(ui, id, item, output, end, true);
                    }
                }
            }
        }
        if self
            .pending
            .is_some_and(|(viewport, _)| viewport == target.0)
            && (output.response.has_focus()
                || self.active == Some((target, item.id))
                || self.active.is_none())
        {
            let (_, command) = self.pending.take().unwrap();
            if matches!(command, Command::Show) {
                self.service.attach(ctx, id);
                self.service.show_panel();
                if let Some(range) = selection.as_ref()
                    && self
                        .service
                        .check(&item.text, true, false)
                        .iter()
                        .any(|check| check.range == *range)
                {
                    self.show_result(target, range.clone(), &item.text);
                    return false;
                }
            }
            self.find(ui, id, item, output, caret, self.service.panel_visible());
            return false;
        }

        if output.response.secondary_clicked()
            && let Some(pointer) = output.response.interact_pointer_pos()
        {
            let cursor = output.galley.cursor_from_pos(pointer - output.galley_pos);
            let index = crate::char_byte(&item.text, cursor.index).unwrap_or(item.text.len());
            self.popup = self
                .context_word(&item.text, index)
                .map(|range| (target, range.clone(), item.text[range].to_owned()));
            if let Some((_, range, _)) = &self.popup {
                select_editor(ctx, id, &item.text, range.clone());
            }
        }
        if let Some((_, range, word)) = self.popup.clone().filter(|(key, range, word)| {
            *key == target && item.text.get(range.clone()) == Some(word)
        }) {
            let mut replacement = None;
            let mut dictionary_action = None;
            output.response.context_menu(|ui| {
                if self.service.learned(&word) {
                    if ui.button("Unlearn Spelling").clicked() {
                        dictionary_action = Some(DictionaryAction::Unlearn);
                        ui.close();
                    }
                } else {
                    let guesses = self.service.guesses(&item.text, range.clone());
                    if guesses.is_empty() {
                        ui.label("No Spelling Suggestions");
                    }
                    for guess in guesses {
                        if ui.button(&guess).clicked() {
                            replacement = Some(guess);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("Ignore Spelling").clicked() {
                        dictionary_action = Some(DictionaryAction::Ignore);
                        ui.close();
                    }
                    if ui.button("Learn Spelling").clicked() {
                        dictionary_action = Some(DictionaryAction::Learn);
                        ui.close();
                    }
                }
            });
            if let Some(action) = dictionary_action {
                match action {
                    DictionaryAction::Ignore => self.service.ignore(&word),
                    DictionaryAction::Learn => self.service.learn(&word),
                    DictionaryAction::Unlearn => self.service.unlearn(&word),
                }
                self.popup = None;
                self.invalidate(ctx);
            }
            if let Some(replacement) = replacement {
                self.popup = None;
                return self.replace(ctx, id, item, range, &replacement);
            }
        }
        if self.settings.automatic
            && output.response.changed()
            && output.response.has_focus()
            && selection.as_ref().is_some_and(Range::is_empty)
            && let Some(baseline) = typing_baseline
            && let Some(range) =
                ui.input(|input| completed_word(baseline, &item.text, caret, &input.events))
            // Use the text up to the word. A trailing period can make the native checker
            // treat the finished token as an abbreviation and skip a correctable typo.
            && let Some(replacement) = self.service.correction(&item.text[..range.end], range.clone())
            && !crate::rich_view::sentence_capitalization::is_sentence_case_proposal(
                &item.text,
                &range,
                &replacement,
            )
        {
            let after = caret - range.len() + replacement.len();
            return self.replace_with_cursor(
                ctx,
                id,
                item,
                range,
                &replacement,
                (caret..caret, after, before_autocorrection),
            );
        }
        false
    }

    fn valid_panel_result(
        &self,
        target: Target,
        text: &str,
        selected: Option<&Range<usize>>,
    ) -> Option<&(Target, Range<usize>, String)> {
        self.panel_result.as_ref().filter(|(key, range, word)| {
            *key == target && Some(range) == selected && text.get(range.clone()) == Some(word)
        })
    }

    fn show_result(&mut self, target: Target, range: Range<usize>, text: &str) {
        let word = &text[range.clone()];
        self.service.show_word(word);
        self.panel_result = Some((target, range, word.to_owned()));
    }

    fn find(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        item: &Item,
        output: &egui::text_edit::TextEditOutput,
        caret: usize,
        panel: bool,
    ) {
        let ctx = ui.ctx();
        let checks = self.service.check(&item.text, true, false);
        if let Some(check) = next_misspelling(&checks, caret) {
            let range = check.range.clone();
            select_editor(ctx, id, &item.text, range.clone());
            if let Some(character) = output
                .galley
                .text()
                .get(..range.start)
                .map(|text| text.chars().count())
            {
                let caret = output
                    .galley
                    .pos_from_cursor(egui::text::CCursor::new(character))
                    .translate(output.galley_pos.to_vec2());
                ui.scroll_to_rect(caret, None);
            }
            if panel {
                self.show_result((ctx.viewport_id(), id), range, &item.text);
            }
        } else if panel {
            self.panel_result = None;
            self.service.show_word("");
        }
        ctx.request_repaint();
    }

    fn context_word(&mut self, text: &str, index: usize) -> Option<Range<usize>> {
        if self.settings.live {
            let checks = self.service.check(text, true, false);
            if let Some(check) = checks
                .into_iter()
                .find(|check| check.range.contains(&index) || check.range.end == index)
            {
                return Some(check.range);
            }
        }
        let range = word_at(text, index)?;
        self.service.learned(&text[range.clone()]).then_some(range)
    }

    fn replace(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        item: &mut Item,
        range: Range<usize>,
        replacement: &str,
    ) -> bool {
        let after = range.start + replacement.len();
        self.replace_with_cursor(
            ctx,
            id,
            item,
            range.clone(),
            replacement,
            (range, after, None),
        )
    }

    fn replace_with_cursor(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        item: &mut Item,
        range: Range<usize>,
        replacement: &str,
        (before_cursor, after, before_autocorrection): (
            Range<usize>,
            usize,
            Option<&mut Option<crate::rich_view::TextSnapshot>>,
        ),
    ) -> bool {
        if item
            .text
            .get(range.clone())
            .is_none_or(|word| word == replacement)
        {
            return false;
        }
        let local_undo = before_autocorrection.is_none().then(|| {
            (
                character_cursor(&item.text, before_cursor),
                item.text.clone(),
                item.rich_text.clone(),
            )
        });
        if let Some(snapshot) = before_autocorrection {
            *snapshot = Some(crate::rich_view::TextSnapshot::capture(ctx, id, item));
        }
        if let Some(rich) = &mut item.rich_text {
            rich.reconcile_edit(&item.text, range.clone(), replacement);
        }
        item.text.replace_range(range, replacement);
        if let Some(before) = local_undo {
            let cursor = character_cursor(&item.text, after..after);
            self.undo.record_edit(ctx, id, item, before, cursor);
            self.last_replacement = Some(((ctx.viewport_id(), id), item.id, item.text.clone()));
        } else {
            self.last_replacement = None;
            select_editor(ctx, id, &item.text, after..after);
        }
        ctx.request_repaint();
        true
    }

    fn invalidate(&mut self, ctx: &egui::Context) {
        self.cache.clear();
        for viewport in ctx.input(|input| input.raw.viewports.keys().copied().collect::<Vec<_>>()) {
            ctx.request_repaint_of(viewport);
        }
    }
}

#[derive(Clone, Copy)]
enum DictionaryAction {
    Ignore,
    Learn,
    Unlearn,
}

fn align_undo_selection(ctx: &egui::Context, id: Id, text: &str) {
    let Some(mut state) = egui::TextEdit::load_state(ctx, id) else {
        return;
    };
    let Some(cursor) = state.cursor.char_range() else {
        return;
    };
    let current = (cursor, text.to_owned());
    let mut candidate = current.clone();
    let mut undoer = state.undoer();
    if undoer.has_redo(&current) {
        return;
    }
    let mut cursor_only = false;
    while let Some(previous) = undoer.undo(&candidate).cloned() {
        if previous.1 != text {
            if cursor_only {
                // Clear the cursor-only redo points generated while probing.
                undoer.feed_state(ctx.input(|input| input.time), &current);
                undoer.add_undo(&current);
                state.set_undoer(undoer);
                state.store(ctx, id);
            }
            return;
        }
        cursor_only = true;
        candidate = previous;
    }
}

fn next_misspelling(checks: &[Check], caret: usize) -> Option<&Check> {
    checks
        .iter()
        .find(|check| check.range.end > caret)
        .or_else(|| checks.first())
}

pub(crate) fn word_at(text: &str, index: usize) -> Option<Range<usize>> {
    let word_char = |ch: char| {
        ch.is_alphabetic()
            || matches!(ch, '\'' | '’')
            || unicode_normalization::char::is_combining_mark(ch)
    };
    let prefix = text.get(..index)?;
    let suffix = text.get(index..)?;
    let start = prefix
        .char_indices()
        .rev()
        .find(|&(_, ch)| !word_char(ch))
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    let end = index + suffix.find(|ch| !word_char(ch)).unwrap_or(suffix.len());
    (start < end && text[start..end].chars().any(char::is_alphabetic)).then_some(start..end)
}

fn completed_word(
    before: &str,
    text: &str,
    caret: usize,
    events: &[egui::Event],
) -> Option<Range<usize>> {
    let inserted_bytes = text.len().checked_sub(before.len())?;
    let start = caret.checked_sub(inserted_bytes)?;
    let mut typed = text.get(start..caret)?;
    let delimiter = typed.chars().next_back()?;
    let end = caret - delimiter.len_utf8();
    if !matches!(
        delimiter,
        ' ' | '.' | ',' | ';' | ':' | '!' | '?' | '\n' | '\t'
    ) || before.get(..start)? != &text[..start]
        || before.get(start..)? != &text[caret..]
    {
        return None;
    }
    for event in events {
        match event {
            egui::Event::Paste(_)
            | egui::Event::Ime(_)
            | egui::Event::Key {
                key: Key::Escape,
                pressed: true,
                ..
            } => return None,
            egui::Event::Text(value) if !matches!(value.as_str(), "\n" | "\r") => {
                typed = typed.strip_prefix(value.as_str())?;
            }
            egui::Event::Key {
                key: Key::Enter,
                pressed: true,
                modifiers: Modifiers::NONE,
                ..
            } => {
                typed = typed.strip_prefix('\n')?;
            }
            egui::Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers: Modifiers::NONE,
                ..
            } => {
                typed = typed.strip_prefix('\t')?;
            }
            _ => {}
        }
    }
    if !typed.is_empty() {
        return None;
    }
    word_at(&text[..end], end)
}

fn add_underlines(layout: &mut egui::text::LayoutJob, checks: &[Check]) {
    if checks.is_empty() {
        return;
    }
    let mut first = 0;
    let mut sections = Vec::with_capacity(layout.sections.len() + checks.len() * 2);
    for section in std::mem::take(&mut layout.sections) {
        let mut start = section.byte_range.start;
        let mut leading = section.leading_space;
        while start < section.byte_range.end {
            while checks
                .get(first)
                .is_some_and(|check| check.range.end <= start)
            {
                first += 1;
            }
            let mut end = section.byte_range.end;
            let mut format = section.format.clone();
            for check in &checks[first..] {
                if check.range.start >= end {
                    break;
                }
                if check.range.start > start {
                    end = check.range.start;
                    break;
                }
                if check.range.end > start {
                    end = end.min(check.range.end);
                    let color = match check.kind {
                        Kind::Spelling => egui::Color32::from_rgb(224, 54, 53),
                        Kind::Grammar => egui::Color32::from_rgb(64, 137, 232),
                    };
                    format.underline = egui::Stroke::new(1.0_f32, color);
                }
            }
            sections.push(egui::text::LayoutSection {
                leading_space: leading,
                byte_range: start..end,
                format,
            });
            leading = 0.0;
            start = end;
        }
    }
    layout.sections = sections;
}

#[cfg(not(target_os = "macos"))]
mod native {
    use super::*;

    #[derive(Clone, PartialEq)]
    pub(super) struct Revision;

    #[derive(Default)]
    pub(super) struct Service;

    #[allow(dead_code)]
    pub(super) enum PanelAction {
        Find,
        Change(String),
        Ignore(String),
    }

    impl Service {
        pub(super) fn revision(&self) -> Revision {
            Revision
        }
        pub(super) fn check(&mut self, _: &str, _: bool, _: bool) -> Vec<Check> {
            Vec::new()
        }
        pub(super) fn attach(&mut self, _: &egui::Context, _: Id) {}
        pub(super) fn panel_visible(&self) -> bool {
            false
        }
        pub(super) fn take_action(&self, _: Target) -> Option<PanelAction> {
            None
        }
        pub(super) fn show_panel(&self) {}
        pub(super) fn show_word(&self, _: &str) {}
        pub(super) fn ignore(&mut self, _: &str) {}
        pub(super) fn learn(&self, _: &str) {}
        pub(super) fn unlearn(&self, _: &str) {}
        pub(super) fn learned(&self, _: &str) -> bool {
            false
        }
        pub(super) fn guesses(&mut self, _: &str, _: Range<usize>) -> Vec<String> {
            Vec::new()
        }
        pub(super) fn correction(&mut self, _: &str, _: Range<usize>) -> Option<String> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn editor_autocorrection_a02_only_typed_delimiters() {
        for (delimiter, event) in [
            (' ', egui::Event::Text(" ".into())),
            ('.', egui::Event::Text(".".into())),
            ('\n', key(Key::Enter, Modifiers::NONE)),
            ('\t', key(Key::Tab, Modifiers::NONE)),
        ] {
            let after = format!("é speling{delimiter}suffix");
            assert_eq!(
                completed_word("é spelingsuffix", &after, 11, &[event]),
                Some(3..10),
            );
        }
        assert_eq!(
            completed_word(
                "spelin",
                "speling ",
                8,
                &[egui::Event::Text("g".into()), egui::Event::Text(" ".into())],
            ),
            Some(0..7),
        );
        for events in [
            vec![],
            vec![egui::Event::Paste(" ".into())],
            vec![egui::Event::Ime(egui::ImeEvent::Commit(" ".into()))],
            vec![
                egui::Event::Text(" ".into()),
                key(Key::Escape, Modifiers::NONE),
            ],
        ] {
            assert_eq!(completed_word("speling", "speling ", 8, &events), None);
        }
        assert_eq!(
            completed_word("other", "speling ", 8, &[egui::Event::Text(" ".into())]),
            None,
        );
        assert_eq!(
            completed_word("speling ", "speling  ", 9, &[egui::Event::Text(" ".into())]),
            None,
        );
    }

    #[cfg(target_os = "macos")]
    fn native_fixture() -> (String, String) {
        let mut service = native::Service::default();
        [
            "speling",
            "mispelled",
            "recieve",
            "teh",
            "adress",
            "seperate",
        ]
        .into_iter()
        .find_map(|word| {
            service
                .correction(word, 0..word.len())
                .filter(|candidate| candidate != word && candidate.starts_with(char::is_lowercase))
                .map(|candidate| (word.to_owned(), candidate))
        })
        .expect("macOS spelling service returned no correction for the fixture")
    }

    #[cfg(target_os = "macos")]
    fn manuscript_frame(
        workspace: &mut crate::Workspace,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) {
        let id = workspace.selected.unwrap();
        workspace.rich_editor.spelling.settings = workspace.spelling_settings();
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                if workspace.focus.is_some() {
                    workspace.focus_view(ui);
                } else {
                    workspace.edit_text_item(ui, id, false);
                }
            },
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "requires access to the macOS spelling service"]
    fn editor_autocorrection_a01_native_preference_and_underlines() {
        let (typo, corrected) = native_fixture();
        let mut workspace = crate::Workspace::blank();
        workspace.preferences.capitalize_sentences = false;
        let id = workspace.selected.unwrap();
        let body = Id::new(("body", id, false));
        let directory = std::env::temp_dir().join(format!(
            "scribbler-native-corrections-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&directory).unwrap();
        let project_path = directory.join("Manuscript.scbr");
        for automatic in [false, true] {
            for live in [false, true] {
                // Reuse the open workspace and change both settings between trials.
                workspace.preferences.correct_spelling_as_you_type = Some(automatic);
                workspace.project.check_spelling_while_typing = live;
                let ctx = egui::Context::default();
                workspace.project.get_mut(id).unwrap().text.clear();
                workspace.rich_editor.spelling = Default::default();
                manuscript_frame(&mut workspace, &ctx, vec![]);
                ctx.memory_mut(|memory| memory.request_focus(body));
                manuscript_frame(&mut workspace, &ctx, vec![egui::Event::Text(typo.clone())]);
                assert_eq!(workspace.project.get(id).unwrap().text, typo);
                assert_eq!(
                    workspace
                        .rich_editor
                        .spelling
                        .cache
                        .iter()
                        .any(|((_, editor), cached)| {
                            *editor == body
                                && cached.source == typo
                                && cached
                                    .checks
                                    .iter()
                                    .any(|check| check.kind == Kind::Spelling)
                        }),
                    live,
                );
                manuscript_frame(&mut workspace, &ctx, vec![egui::Event::Text(" ".into())]);
                let expected = if automatic { &corrected } else { &typo };
                workspace.project.write(&project_path).unwrap();
                let saved = scribbler::project::Project::read(&project_path).unwrap();
                assert_eq!(saved.get(id).unwrap().text, format!("{expected} "));
                assert_eq!(saved.check_spelling_while_typing, live);
            }
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "requires access to the macOS spelling service"]
    fn editor_autocorrection_a02_native_modes_and_triggers() {
        let (typo, corrected) = native_fixture();
        for (script, composition) in [(false, false), (true, false), (false, true)] {
            for (name, event) in [
                ("space", egui::Event::Text(" ".into())),
                ("punctuation", egui::Event::Text(".".into())),
                ("return", key(Key::Enter, Modifiers::NONE)),
                ("tab", key(Key::Tab, Modifiers::NONE)),
                ("paste", egui::Event::Paste(format!("{typo} "))),
                (
                    "input method",
                    egui::Event::Ime(egui::ImeEvent::Commit(format!("{typo} "))),
                ),
            ] {
                let ctx = egui::Context::default();
                let mut workspace = crate::Workspace::blank();
                workspace.preferences.capitalize_sentences = false;
                workspace.preferences.correct_spelling_as_you_type = Some(true);
                let id = workspace.selected.unwrap();
                let item = workspace.project.get_mut(id).unwrap();
                item.text.clear();
                if script {
                    item.set_script_mode(true, &scribbler::scriptwriting::ScriptFormat::default());
                }
                if composition {
                    workspace.focus = Some(crate::FocusView {
                        previous_fullscreen: false,
                        paper_width: 650.0,
                        dim: 0.5,
                    });
                }
                manuscript_frame(&mut workspace, &ctx, vec![]);
                ctx.memory_mut(|memory| memory.request_focus(Id::new(("body", id, false))));
                if name == "input method" {
                    manuscript_frame(
                        &mut workspace,
                        &ctx,
                        vec![
                            egui::Event::Ime(egui::ImeEvent::Enabled),
                            egui::Event::Ime(egui::ImeEvent::Preedit(typo.clone())),
                        ],
                    );
                } else if name != "paste" {
                    manuscript_frame(&mut workspace, &ctx, vec![egui::Event::Text(typo.clone())]);
                }
                manuscript_frame(&mut workspace, &ctx, vec![event]);
                let actual = &workspace.project.get(id).unwrap().text;
                println!("script={script} composition={composition} {name}: {actual:?}");
                if !script {
                    match name {
                        "space" => assert_eq!(actual, &format!("{corrected} ")),
                        "punctuation" => assert_eq!(actual, &format!("{corrected}.")),
                        "return" => assert_eq!(actual, &format!("{corrected}\n")),
                        "tab" if actual.ends_with('\t') => {
                            assert_eq!(actual, &format!("{corrected}\t"))
                        }
                        "tab" => assert_eq!(actual, &typo),
                        "paste" | "input method" => assert_eq!(actual, &format!("{typo} ")),
                        _ => unreachable!(),
                    }
                } else {
                    assert!(!actual.starts_with(&corrected));
                }
            }
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "requires access to the macOS spelling service"]
    fn editor_autocorrection_a03_native_escape_undo_redo() {
        let (typo, corrected) = native_fixture();
        for escape in [true, false] {
            let ctx = egui::Context::default();
            let mut workspace = crate::Workspace::blank();
            workspace.preferences.capitalize_sentences = false;
            let id = workspace.selected.unwrap();
            let body = Id::new(("body", id, false));
            workspace.preferences.correct_spelling_as_you_type = Some(true);
            workspace.project.get_mut(id).unwrap().text.clear();
            manuscript_frame(&mut workspace, &ctx, vec![]);
            ctx.memory_mut(|memory| memory.request_focus(body));
            manuscript_frame(&mut workspace, &ctx, vec![egui::Event::Text(typo.clone())]);
            if escape {
                manuscript_frame(
                    &mut workspace,
                    &ctx,
                    vec![key(Key::Escape, Modifiers::NONE)],
                );
                assert_eq!(workspace.project.get(id).unwrap().text, typo);
                continue;
            }
            let item = workspace.project.get_mut(id).unwrap();
            item.rich_text.get_or_insert_with(Default::default).apply(
                &item.text,
                0..typo.len(),
                scribbler::rich_text::FormatChange::Bold(true),
            );
            manuscript_frame(&mut workspace, &ctx, vec![egui::Event::Text(" ".into())]);
            let check = |workspace: &crate::Workspace, expected_word: &str| {
                let item = workspace.project.get(id).unwrap();
                let expected = format!("{expected_word} ");
                assert_eq!(item.text, expected);
                assert!(item.rich_text.as_ref().unwrap().spans().iter().any(|span| {
                    span.format.bold
                        && span.range.start == 0
                        && span.range.end >= expected_word.len()
                }));
                assert_eq!(
                    crate::rich_view::cursor_bytes(&ctx, body, &item.text),
                    Some(expected.len()..expected.len())
                );
            };
            check(&workspace, &corrected);
            manuscript_frame(&mut workspace, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
            check(&workspace, &typo);
            manuscript_frame(
                &mut workspace,
                &ctx,
                vec![key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT)],
            );
            check(&workspace, &corrected);
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "requires access to the macOS spelling service"]
    fn editor_autocorrection_a04_sentence_capitalization_has_independent_history() {
        let (typo, corrected) = native_fixture();
        let mut letters = corrected.chars();
        let sentence =
            letters.next().unwrap().to_uppercase().collect::<String>() + letters.as_str();
        assert_ne!(sentence, corrected);
        let mut workspace = crate::Workspace::blank();
        workspace.preferences.correct_spelling_as_you_type = Some(true);
        let id = workspace.selected.unwrap();
        workspace.project.get_mut(id).unwrap().text = typo.clone();
        let body = Id::new(("body", id, false));
        let ctx = egui::Context::default();
        crate::rich_view::place_caret(&ctx, body, typo.chars().count());
        manuscript_frame(&mut workspace, &ctx, vec![egui::Event::Text(" ".into())]);
        assert_eq!(
            workspace.project.get(id).unwrap().text,
            format!("{sentence} ")
        );

        for expected in [&corrected, &typo] {
            manuscript_frame(&mut workspace, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
            assert_eq!(
                workspace.project.get(id).unwrap().text,
                format!("{expected} ")
            );
        }
        for expected in [&corrected, &sentence] {
            manuscript_frame(
                &mut workspace,
                &ctx,
                vec![key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT)],
            );
            assert_eq!(
                workspace.project.get(id).unwrap().text,
                format!("{expected} ")
            );
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "requires access to the macOS spelling service"]
    fn spell_check_a01_shortcuts_and_live_underlines() {
        let ctx = egui::Context::default();
        let event = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![event(Key::Backslash, Modifiers::COMMAND)],
                ..Default::default()
            },
            |ui| {
                assert!(shortcut(ui.ctx()).0);
            },
        );
        let text = "The quizzlndorf is here.";
        let layout = || {
            egui::text::LayoutJob::simple(
                text.to_owned(),
                egui::FontId::default(),
                egui::Color32::WHITE,
                300.0,
            )
        };
        let mut session = Session::default();
        let mut off = layout();
        session.underline(&ctx, Id::new("a01"), text, &mut off);
        assert!(
            off.sections
                .iter()
                .all(|section| section.format.underline.is_empty())
        );
        session.settings.live = true;
        let mut on = layout();
        session.underline(&ctx, Id::new("a01"), text, &mut on);
        assert!(on.sections.iter().any(|section| {
            &text[section.byte_range.clone()] == "quizzlndorf"
                && !section.format.underline.is_empty()
        }));
    }

    #[test]
    fn spell_check_a02_wrap_and_undo() {
        let text = "speling and mispelled";
        let checks = [
            Check {
                kind: Kind::Spelling,
                range: 0..7,
            },
            Check {
                kind: Kind::Spelling,
                range: 12..21,
            },
        ];
        assert_eq!(next_misspelling(&checks, 10).unwrap().range, 12..21);
        assert_eq!(next_misspelling(&checks, 21).unwrap().range, 0..7);
        assert!(next_misspelling(&[], 0).is_none());

        let ctx = egui::Context::default();
        let id = Id::new("spelling-undo-test");
        let mut item = Item::new("Test", scribbler::project::Kind::Text);
        item.text = text.into();
        let mut session = Session::default();
        for (range, replacement, expected) in [
            (0..7, "spelling", "spelling and mispelled"),
            (12..21, "misspelled", "speling and misspelled"),
        ] {
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert!(session.replace(ui.ctx(), id, &mut item, range.clone(), replacement));
                ui.add(egui::TextEdit::multiline(&mut item.text).id(id));
            });
            assert_eq!(item.text, expected);
            let _ = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: Key::Z,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::COMMAND,
                    }],
                    ..Default::default()
                },
                |ui| {
                    ui.add(egui::TextEdit::multiline(&mut item.text).id(id));
                },
            );
            assert_eq!(item.text, text);
        }
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn spell_check_panel_navigation_undo_redo_restores_rich_text() {
        use crate::rich_view::{BodyView, RichEditor};
        use scribbler::{
            preferences::TextPalette,
            rich_text::{FormatChange, FormattingLibrary},
        };

        let ctx = egui::Context::default();
        let id = Id::new("panel-undo");
        let mut item = Item::new("Test", scribbler::project::Kind::Text);
        item.text = "eror and mispelled".into();
        item.rich_text.get_or_insert_with(Default::default).apply(
            &item.text,
            9..18,
            FormatChange::Bold(true),
        );
        let original_rich = item.rich_text.clone();
        let mut editor = RichEditor::default();
        let mut palette = TextPalette::default();
        let mut formatting = FormattingLibrary::default();
        let regex_undo = RegexUndoHistory::default();
        let mut draw = |ui: &mut egui::Ui, editor: &mut RichEditor, item: &mut Item| {
            let mut baseline = item.text.clone();
            editor.draw(
                ui,
                item,
                id,
                BodyView::Continuous(Default::default(), None),
                &mut baseline,
                (
                    &mut palette,
                    &mut formatting,
                    &regex_undo,
                    None,
                    false,
                    None,
                    None,
                ),
            );
        };

        let _ = ctx.run_ui(Default::default(), |ui| {
            assert!(
                editor
                    .spelling
                    .replace(ui.ctx(), id, &mut item, 0..4, "error")
            );
            draw(ui, &mut editor, &mut item);
            select_editor(ui.ctx(), id, &item.text, 10..19);
        });
        assert_eq!(item.text, "error and mispelled");
        let replaced_rich = item.rich_text.clone();
        assert_ne!(original_rich, replaced_rich);
        let _ = ctx.run_ui(Default::default(), |ui| {
            draw(ui, &mut editor, &mut item);
            ui.memory_mut(|memory| memory.surrender_focus(id));
        });

        for (redo, expected, rich) in [
            (false, "eror and mispelled", original_rich),
            (true, "error and mispelled", replaced_rich),
        ] {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::Z,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: if redo {
                        Modifiers::COMMAND | Modifiers::SHIFT
                    } else {
                        Modifiers::COMMAND
                    },
                }],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| draw(ui, &mut editor, &mut item));
            assert_eq!(item.text, expected);
            assert_eq!(item.rich_text, rich);
        }
    }
}
