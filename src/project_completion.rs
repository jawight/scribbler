use crate::ToolbarIcon;
use std::{cell::RefCell, collections::HashSet, ops::Range};

use eframe::egui::{self, Id, Key, Modifiers, Ui};
use scribbler::{
    preferences::{AutomaticCompletion, Preferences},
    project::{CompletionEntry, CompletionScope, Item, Project},
    scriptwriting::{
        CompletionAction, Element, ElementCompletions, PhraseCompletions, ScriptFormat,
    },
};
use uuid::Uuid;

pub(super) fn completion_button(ui: &mut Ui) -> egui::Response {
    let button = ui.add(egui::Button::new("").min_size(egui::vec2(24.0, 24.0)));
    ToolbarIcon::PencilSparkles.paint(ui, &button);
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), "Complete Text")
    });
    button.on_hover_text("Complete Text (Option–Escape)")
}

use crate::script_view::consume_exact;
use CompletionScope::{All, GeneralText};

thread_local! {
    static COPIED_VOCABULARY: RefCell<Vec<CompletionEntry>> = const { RefCell::new(Vec::new()) };
}

#[derive(Default)]
struct Vocabulary {
    project: Uuid,
    rows: Vec<CompletionEntry>,
    selected: Option<usize>,
    editing: Option<usize>,
    focus_term: bool,
    focus_list: bool,
}

impl Vocabulary {
    fn new(project: &Project) -> Self {
        Self {
            project: project.id,
            rows: project.completions.clone(),
            focus_list: true,
            ..Default::default()
        }
    }

    fn add_row(&mut self) {
        let index = self.selected.map_or(self.rows.len(), |index| index + 1);
        self.rows
            .insert(index, CompletionEntry::new(String::new(), GeneralText));
        self.edit(index);
    }

    fn edit(&mut self, index: usize) {
        self.selected = Some(index);
        self.editing = Some(index);
        self.focus_term = true;
    }

    fn remove_row(&mut self) {
        if let Some(index) = self.selected {
            self.rows.remove(index);
            self.editing = None;
            self.selected = (!self.rows.is_empty()).then(|| index.min(self.rows.len() - 1));
        }
    }

    fn return_key(&mut self, create: bool) -> bool {
        if create {
            self.add_row();
        } else if let Some(index) = self.selected {
            self.edit(index);
        } else {
            return false;
        }
        true
    }

    fn saved_rows(&self) -> Vec<CompletionEntry> {
        self.rows
            .iter()
            .filter_map(|row| {
                let term = row.term().trim();
                (!term.is_empty() && !term.contains(['\r', '\n']))
                    .then(|| CompletionEntry::new(term.to_owned(), row.scope()))
            })
            .collect()
    }
}

fn supplied(rows: &mut Vec<CompletionEntry>, term: &str, scope: CompletionScope) {
    let trimmed = term.trim();
    if trimmed.is_empty() || term.contains(['\r', '\n']) {
        return;
    }
    let normalized = trimmed.to_lowercase();
    if rows
        .iter()
        .any(|row| row.scope() == scope && row.term().trim().to_lowercase() == normalized)
    {
        return;
    }
    rows.push(CompletionEntry::new(trimmed.to_owned(), scope));
}

fn capture(rows: &mut Vec<CompletionEntry>, fragments: impl IntoIterator<Item = impl AsRef<str>>) {
    for fragment in fragments {
        supplied(rows, fragment.as_ref(), GeneralText);
    }
}

fn label(scope: CompletionScope, format: &ScriptFormat) -> &str {
    match scope {
        GeneralText => "General Text",
        All => "All (Text & Scripts)",
        CompletionScope::Unresolved(_) => "Unavailable Element",
        CompletionScope::Element(index) => format
            .ordered_elements()
            .get(index)
            .map(|&element| format.label(element))
            .map_or("Unavailable Element", |label| {
                if label.trim().is_empty() {
                    "Untitled Element"
                } else {
                    label
                }
            }),
    }
}

#[derive(Default)]
pub(super) struct CompletionUi {
    vocabulary: Option<Vocabulary>,
    popup: Option<Candidates>,
    active_editor: Option<(Uuid, Id)>,
}

impl CompletionUi {
    pub(super) fn open(&mut self, project: &Project) {
        if self
            .vocabulary
            .as_ref()
            .is_none_or(|draft| draft.project != project.id)
        {
            self.vocabulary = Some(Vocabulary::new(project));
        }
    }

    pub(super) fn draw_vocabulary(
        &mut self,
        ctx: &egui::Context,
        project: &mut Project,
        create_on_return: bool,
        selection: Option<&str>,
    ) -> bool {
        let Some(draft) = self.vocabulary.as_mut() else {
            return false;
        };
        if draft.project != project.id {
            self.vocabulary = None;
            return false;
        }

        let fallback = ScriptFormat::default();
        let format = project.script_format.as_ref().unwrap_or(&fallback);
        let elements = format.ordered_elements();
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("Project Completions")
            .id(Id::new(("project vocabulary", project.id)))
            .open(&mut open)
            .show(ctx, |ui| {
                let header = ui.horizontal(|ui| {
                    ui.strong("Term");
                    ui.strong("Scope");
                });
                let list_id = ui.id().with("list");
                let list = ui.interact(header.response.rect, list_id, egui::Sense::click());
                list.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        list.enabled(),
                        "Clear completion row selection",
                    )
                });
                if std::mem::take(&mut draft.focus_list) {
                    list.request_focus();
                }
                let term_focused = draft
                    .editing
                    .is_some_and(|index| ui.memory(|memory| memory.has_focus(list_id.with(index))));
                let listen = term_focused || list.has_focus();
                let return_pressed = listen && consume_exact(ui, Modifiers::NONE, Key::Enter);
                if return_pressed {
                    if term_focused && !create_on_return {
                        draft.editing = None;
                        list.request_focus();
                    } else if !draft.return_key(create_on_return) {
                        super::beep();
                    }
                }
                if listen && !term_focused && consume_exact(ui, Modifiers::NONE, Key::Delete) {
                    draft.remove_row();
                }
                if list.clicked() && !return_pressed {
                    draft.selected = None;
                    draft.editing = None;
                    list.request_focus();
                }

                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for (index, entry) in draft.rows.iter_mut().enumerate() {
                            ui.push_id(index, |ui| {
                                ui.horizontal(|ui| {
                                    let mut term = entry.term().to_owned();
                                    let mut scope = entry.scope();
                                    if draft.editing == Some(index) {
                                        let response = ui.add(
                                            egui::TextEdit::singleline(&mut term)
                                                .id(list_id.with(index))
                                                .hint_text("Completion text"),
                                        );
                                        if std::mem::take(&mut draft.focus_term) {
                                            response.request_focus();
                                        }
                                    } else {
                                        let response = ui.selectable_label(
                                            draft.selected == Some(index),
                                            if term.is_empty() { "(Blank)" } else { &term },
                                        );
                                        if response.clicked() {
                                            draft.selected = Some(index);
                                            draft.editing = None;
                                            list.request_focus();
                                        }
                                        if response.double_clicked() {
                                            draft.selected = Some(index);
                                            draft.editing = Some(index);
                                            draft.focus_term = true;
                                        }
                                    }
                                    egui::ComboBox::from_id_salt("scope")
                                        .selected_text(label(scope, format))
                                        .show_ui(ui, |ui| {
                                            for choice in [GeneralText, All].into_iter().chain(
                                                (0..elements.len()).map(CompletionScope::Element),
                                            ) {
                                                ui.selectable_value(
                                                    &mut scope,
                                                    choice,
                                                    label(choice, format),
                                                );
                                            }
                                        });
                                    if term != entry.term() || scope != entry.scope() {
                                        *entry = CompletionEntry::new(term, scope);
                                    }
                                });
                            });
                        }
                    });

                ui.horizontal_wrapped(|ui| {
                    if ui.button("Add").clicked() {
                        draft.add_row();
                    }
                    if ui
                        .add_enabled(selection.is_some(), egui::Button::new("Add Selection"))
                        .clicked()
                        && let Some(selection) = selection
                    {
                        capture(&mut draft.rows, [selection]);
                    }
                    if ToolbarIcon::Trash.action(ui, "Remove", draft.selected.is_some())
                        .clicked()
                    {
                        draft.remove_row();
                        list.request_focus();
                    }
                    if ui.button("Copy List").clicked() {
                        COPIED_VOCABULARY.replace(draft.saved_rows());
                    }
                    if ui
                        .add_enabled(
                            COPIED_VOCABULARY.with_borrow(|copied| !copied.is_empty()),
                            egui::Button::new("Paste List"),
                        )
                        .clicked()
                    {
                        COPIED_VOCABULARY.with_borrow(|copied| {
                            for row in copied {
                                supplied(&mut draft.rows, row.term(), row.scope());
                            }
                        });
                    }
                });
                ui.horizontal(|ui| {
                    save = ui.button("Save").clicked();
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if save {
            let rows = draft.saved_rows();
            self.vocabulary = None;
            if project.completions != rows {
                project.completions = rows;
                return true;
            }
        } else if !open || cancel {
            self.vocabulary = None;
        }
        false
    }

    pub(super) fn add_selection(&mut self, project: &mut Project, fragment: &str) -> bool {
        if let Some(draft) = self
            .vocabulary
            .as_mut()
            .filter(|draft| draft.project == project.id)
        {
            capture(&mut draft.rows, [fragment]);
            return false;
        }
        let before = project.completions.len();
        capture(&mut project.completions, [fragment]);
        project.completions.len() != before
    }
}

pub(super) fn preferences(ui: &mut Ui, settings: &mut Preferences) -> bool {
    let before = settings.automatic_completion;
    ui.horizontal(|ui| {
        ui.label("Automatic Completion");
        egui::ComboBox::from_id_salt("automatic completion")
            .selected_text(match settings.automatic_completion {
                AutomaticCompletion::Off => "Off",
                AutomaticCompletion::Scripts => "Scripts Only",
                AutomaticCompletion::Everywhere => "Text & Scripts",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut settings.automatic_completion,
                    AutomaticCompletion::Off,
                    "Off",
                );
                ui.selectable_value(
                    &mut settings.automatic_completion,
                    AutomaticCompletion::Scripts,
                    "Scripts Only",
                );
                ui.selectable_value(
                    &mut settings.automatic_completion,
                    AutomaticCompletion::Everywhere,
                    "Text & Scripts",
                );
            });
    });
    let custom = ui
        .checkbox(
            &mut settings.completion_custom_list_only,
            "Use custom lists only for automatic completion",
        )
        .changed();
    let create = ui
        .checkbox(
            &mut settings.completion_create_on_return,
            "Add project completion row on Return",
        )
        .changed();
    before != settings.automatic_completion || custom || create
}

#[derive(Clone)]
struct Candidates {
    item: Uuid,
    editor: Id,
    range: Range<usize>,
    typed: String,
    terms: Vec<String>,
    selected: usize,
    action: CompletionAction,
    literal_actions: Option<Vec<CompletionAction>>,
}

#[derive(Clone, Copy)]
struct ScriptContext<'a> {
    rules: &'a ElementCompletions,
    position: Option<usize>,
    sources: CompletionSources,
}

#[derive(Clone, Copy)]
enum CompletionSources {
    Both,
    Local,
    Project,
}

impl ScriptContext<'_> {
    fn includes_project(self, scope: CompletionScope) -> bool {
        self.rules.include_project
            && match scope {
                All => true,
                GeneralText | CompletionScope::Unresolved(_) => false,
                CompletionScope::Element(index) => self.position == Some(index),
            }
    }

    fn select_sources(&mut self, text: &str, partial: &Range<usize>, entries: &[CompletionEntry]) {
        if let Some(phrase) = &self.rules.phrase
            && phrase.learn
            && (!phrase.start.is_empty() || !phrase.end.is_empty())
            && entries
                .iter()
                .any(|entry| self.includes_project(entry.scope()))
        {
            let line_start = text[..partial.start].rfind('\n').map_or(0, |at| at + 1);
            let open =
                phrase_start(&text[line_start..partial.start], phrase).is_some_and(|start| {
                    phrase.end.is_empty()
                        || !text[line_start + start..partial.end].contains(&phrase.end)
                });
            self.sources = if open {
                CompletionSources::Project
            } else {
                CompletionSources::Local
            };
        }
    }

    fn literal_actions(self, terms: &[String]) -> Option<Vec<CompletionAction>> {
        let phrase = self.rules.phrase.as_ref()?;
        let local: HashSet<_> = self
            .rules
            .terms
            .iter()
            .map(|term| term.to_lowercase())
            .collect();
        let newline: HashSet<_> = phrase
            .newline_terms
            .iter()
            .map(|term| term.to_lowercase())
            .collect();
        Some(
            terms
                .iter()
                .map(|term| {
                    let normalized = term.to_lowercase();
                    if local.contains(&normalized) {
                        if newline.contains(&normalized) {
                            CompletionAction::Return
                        } else {
                            CompletionAction::None
                        }
                    } else {
                        self.rules.action
                    }
                })
                .collect(),
        )
    }
}

fn script_context<'a>(
    item: &Item,
    caret: usize,
    format: &'a ScriptFormat,
) -> Option<ScriptContext<'a>> {
    let start = item.text[..caret].rfind('\n').map_or(0, |index| index + 1);
    let paragraph = item.text[..start]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count();
    let element =
        item.script
            .as_ref()?
            .formatted_kind(paragraph, start, item.rich_text.as_ref(), format);
    if Element::GENERAL.contains(&element) {
        return None;
    }
    Some(ScriptContext {
        rules: &format.element(element).completions,
        position: format
            .ordered_elements()
            .iter()
            .position(|kind| *kind == element),
        sources: CompletionSources::Both,
    })
}

fn phrase_start(line: &str, phrase: &PhraseCompletions) -> Option<usize> {
    if phrase.start.is_empty() {
        return Some(0);
    }
    let at = line.find(&phrase.start)?;
    let end = at + phrase.start.len();
    if phrase.start.starts_with(['.', ')']) && decimal_digits(&line[..at]) {
        Some(end + line[end..].find(&phrase.start)? + phrase.start.len())
    } else {
        Some(end)
    }
}

pub(super) fn learn_on_return(
    entries: &mut Vec<CompletionEntry>,
    format: &ScriptFormat,
    element: Element,
    line: &str,
) -> bool {
    let rules = &format.element(element).completions;
    let Some(phrase) = rules
        .phrase
        .as_ref()
        .filter(|phrase| rules.include_project && phrase.learn)
    else {
        return false;
    };
    let Some(position) = format
        .ordered_elements()
        .iter()
        .position(|kind| *kind == element)
    else {
        return false;
    };
    let Some(start) = phrase_start(line, phrase) else {
        return false;
    };
    let suffix = &line[start..];
    let end = if phrase.end.is_empty() {
        suffix.len()
    } else {
        suffix.find(&phrase.end).unwrap_or(suffix.len())
    };
    let term = trim_phrase_punctuation(&suffix[..end]).trim();
    if term.is_empty() {
        return false;
    }
    let context = ScriptContext {
        rules,
        position: Some(position),
        sources: CompletionSources::Both,
    };
    let normalized = term.to_lowercase();
    if rules
        .terms
        .iter()
        .any(|local| local.to_lowercase() == normalized)
        || entries.iter().any(|entry| {
            context.includes_project(entry.scope()) && entry.term().to_lowercase() == normalized
        })
    {
        return false;
    }
    let term = if term.chars().any(char::is_uppercase) && !term.chars().any(char::is_lowercase) {
        title_case(term)
    } else {
        term.to_owned()
    };
    entries.push(CompletionEntry::new(
        term,
        CompletionScope::Element(position),
    ));
    true
}

fn title_case(term: &str) -> String {
    let mut word_start = true;
    let mut title = String::new();
    for ch in term.chars() {
        if word_start {
            title.extend(ch.to_uppercase());
        } else {
            title.extend(ch.to_lowercase());
        }
        word_start = !ch.is_alphanumeric() && !matches!(ch, '\'' | '’');
    }
    title
}

#[cfg(target_os = "macos")]
fn decimal_digits(text: &str) -> bool {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    unsafe {
        let digits: Retained<AnyObject> =
            msg_send![class!(NSCharacterSet), decimalDigitCharacterSet];
        text.chars()
            .all(|ch| msg_send![&*digits, longCharacterIsMember: u32::from(ch)])
    }
}

#[cfg(not(target_os = "macos"))]
fn decimal_digits(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(target_os = "macos")]
fn trim_phrase_punctuation(text: &str) -> &str {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    unsafe {
        let punctuation: Retained<AnyObject> =
            msg_send![class!(NSCharacterSet), punctuationCharacterSet];
        text.trim_matches(|ch: char| -> bool {
            msg_send![&*punctuation, longCharacterIsMember: u32::from(ch)]
        })
    }
}

#[cfg(not(target_os = "macos"))]
fn trim_phrase_punctuation(text: &str) -> &str {
    text.trim_matches(|ch: char| ch.is_ascii_punctuation())
}

fn completion_range(text: &str, range: Range<usize>, delimiters: &str) -> Range<usize> {
    if !range.is_empty() {
        return range;
    }
    let before = &text[..range.end];
    let fragment = before
        .rsplit_once(|ch| {
            if delimiters.is_empty() {
                !(char::is_alphanumeric(ch) || ch == '_')
            } else {
                ch == '\n' || delimiters.contains(ch)
            }
        })
        .map_or(before, |(_, term)| term);
    range.end - fragment.trim_start().len()..range.end
}

fn matching(
    typed: &str,
    entries: &[CompletionEntry],
    script: Option<ScriptContext<'_>>,
    platform: impl IntoIterator<Item = String>,
) -> Vec<String> {
    if typed.is_empty() {
        return Vec::new();
    }
    let prefix = typed.to_lowercase();
    let eligible = |term: &str| {
        let normalized = term.to_lowercase();
        normalized.starts_with(&prefix) && normalized.len() > prefix.len()
    };
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    if let Some(context) = script
        && !matches!(context.sources, CompletionSources::Project)
    {
        for term in &context.rules.terms {
            if eligible(term) && seen.insert(term.to_lowercase()) {
                result.push(term.clone());
            }
        }
    }
    let include = |scope| match script {
        None => matches!(scope, GeneralText | All),
        Some(context) => {
            !matches!(context.sources, CompletionSources::Local) && context.includes_project(scope)
        }
    };
    let mut project: Vec<_> = entries
        .iter()
        .filter(|row| include(row.scope()) && eligible(row.term()))
        .map(CompletionEntry::term)
        .collect();
    project.sort_by_cached_key(|term| term.to_lowercase());
    for term in project {
        if seen.insert(term.to_lowercase()) {
            result.push(term.to_owned());
        }
    }
    if script.is_none() {
        for term in platform {
            if eligible(&term) && seen.insert(term.to_lowercase()) {
                result.push(term);
            }
        }
    }
    result
}

#[cfg(target_os = "macos")]
fn platform_terms(text: &str, range: Range<usize>) -> Vec<String> {
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSRange, NSString};

    let start = text[..range.start].encode_utf16().count();
    let length = text[range].encode_utf16().count();
    let string = NSString::from_str(text);
    NSSpellChecker::sharedSpellChecker()
        .completionsForPartialWordRange_inString_language_inSpellDocumentWithTag(
            NSRange::new(start, length),
            &string,
            None,
            0,
        )
        .map(|terms| terms.iter().map(|term| term.to_string()).collect())
        .unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
fn platform_terms(_text: &str, _range: Range<usize>) -> Vec<String> {
    Vec::new()
}

pub(super) struct EditorSettings<'a> {
    pub entries: &'a [CompletionEntry],
    pub format: Option<&'a ScriptFormat>,
    pub automatic: AutomaticCompletion,
    pub custom_only: bool,
}

impl EditorSettings<'_> {
    fn candidates(
        &self,
        ctx: &egui::Context,
        item: &Item,
        editor: Id,
        manual: bool,
    ) -> Option<Candidates> {
        let cursor = crate::rich_view::cursor_bytes(ctx, editor, &item.text)
            .unwrap_or(item.text.len()..item.text.len());
        let mut script = self
            .format
            .and_then(|format| script_context(item, cursor.end, format));
        let range = completion_range(
            &item.text,
            cursor,
            script.map_or("", |context| context.rules.delimiters.as_str()),
        );
        let typed = &item.text[range.clone()];
        if typed.is_empty() {
            return None;
        }
        let platform = if script.is_none() && self.allows_platform(manual) {
            platform_terms(&item.text, range.clone())
        } else {
            Vec::new()
        };
        if let Some(context) = &mut script {
            context.select_sources(&item.text, &range, self.entries);
        }
        let terms = matching(typed, self.entries, script, platform);
        let literal_actions = script.and_then(|context| context.literal_actions(&terms));
        (!terms.is_empty()).then(|| Candidates {
            item: item.id,
            editor,
            range,
            typed: typed.to_owned(),
            terms,
            selected: 0,
            action: script.map_or(CompletionAction::None, |context| context.rules.action),
            literal_actions,
        })
    }

    fn allows_platform(&self, manual: bool) -> bool {
        manual || !self.custom_only
    }

    pub(super) fn automatic(&self) -> bool {
        match self.automatic {
            AutomaticCompletion::Off => false,
            AutomaticCompletion::Scripts => self.format.is_some(),
            AutomaticCompletion::Everywhere => true,
        }
    }
}

impl CompletionUi {
    pub(super) fn active_editor(&self) -> Option<(Uuid, Id)> {
        self.active_editor
    }

    pub(super) fn track_editor(&mut self, item: Uuid, editor: Id) {
        self.active_editor = Some((item, editor));
    }

    pub(super) fn request_for(ctx: &egui::Context, editor: Id) {
        ctx.data_mut(|data| data.insert_temp(editor.with("request completion"), true));
        ctx.request_repaint();
    }

    pub(super) fn request(&mut self, ctx: &egui::Context) {
        if let Some((_, editor)) = self.active_editor {
            Self::request_for(ctx, editor);
        }
    }

    pub(super) fn request_automatic(
        &mut self,
        ctx: &egui::Context,
        item: &Item,
        editor: Id,
        settings: &EditorSettings<'_>,
    ) {
        self.popup = settings.candidates(ctx, item, editor, false);
        if self.popup.is_some() {
            ctx.request_repaint();
        }
    }

    pub(super) fn complete(
        &mut self,
        ui: &mut Ui,
        item: &mut Item,
        editor: Id,
        settings: &EditorSettings<'_>,
        toolbar: bool,
    ) -> bool {
        let focused = ui.is_enabled() && ui.memory(|memory| memory.has_focus(editor));
        let anchor = toolbar.then(|| completion_button(ui));
        let queued = ui
            .data_mut(|data| data.remove_temp::<bool>(editor.with("request completion")))
            .is_some();
        let manual = ui.is_enabled()
            && (queued
                || anchor.as_ref().is_some_and(egui::Response::clicked)
                || (focused && consume_exact(ui, Modifiers::ALT, Key::Escape)));
        if manual {
            self.popup = settings.candidates(ui.ctx(), item, editor, true);
            ui.memory_mut(|memory| memory.request_focus(editor));
            if self.popup.is_none() {
                super::beep();
                return false;
            }
        }
        let Some(popup) = self
            .popup
            .as_mut()
            .filter(|popup| popup.item == item.id && popup.editor == editor)
        else {
            return false;
        };
        let caret = crate::rich_view::cursor_bytes(ui.ctx(), editor, &item.text);
        if (!manual && !focused)
            || item.text.get(popup.range.clone()) != Some(popup.typed.as_str())
            || caret.is_some_and(|caret| {
                caret != popup.range && caret != (popup.range.end..popup.range.end)
            })
            || consume_exact(ui, Modifiers::NONE, Key::Escape)
        {
            self.popup = None;
            return false;
        }
        let down = consume_exact(ui, Modifiers::NONE, Key::ArrowDown);
        let up = consume_exact(ui, Modifiers::NONE, Key::ArrowUp);
        if down {
            popup.selected = (popup.selected + 1).min(popup.terms.len() - 1);
        }
        if up {
            popup.selected = popup.selected.saturating_sub(1);
        }
        let enter = consume_exact(ui, Modifiers::NONE, Key::Enter);
        let tab = consume_exact(ui, Modifiers::NONE, Key::Tab);
        if tab {
            ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
        }
        let mut accepted = (enter || tab).then_some(popup.selected);
        let mut popup_open = true;
        let anchor = anchor.as_ref().map_or(
            egui::Rect::from_min_size(ui.next_widget_position(), egui::Vec2::ZERO),
            |response| response.rect,
        );
        egui::Popup::new(
            editor.with("completions"),
            ui.ctx().clone(),
            anchor,
            ui.layer_id(),
        )
        .open_bool(&mut popup_open)
        .show(|ui| {
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    for (index, term) in popup.terms.iter().enumerate() {
                        let selected = index == popup.selected;
                        let response = ui.selectable_label(selected, term);
                        if selected && (down || up) {
                            response.scroll_to_me(None);
                        }
                        if response.clicked() {
                            accepted = Some(index);
                        }
                    }
                });
        });
        if let Some(index) = accepted {
            let popup = self.popup.take().unwrap();
            let mut choice = popup.terms[index].clone();
            if enter && let Some(actions) = &popup.literal_actions {
                match actions[index] {
                    CompletionAction::None => {}
                    CompletionAction::Return => choice.push('\n'),
                    CompletionAction::Tab => choice.push('\t'),
                }
            }
            let caret = popup.range.start + choice.len();
            accept_completion(item, popup.range, &choice);
            let mut state =
                egui::text_edit::TextEditState::load(ui.ctx(), editor).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(item.text[..caret].chars().count()),
                )));
            state.store(ui.ctx(), editor);
            ui.memory_mut(|memory| memory.request_focus(editor));
            let action = match popup.action {
                CompletionAction::None => None,
                CompletionAction::Return => Some(Key::Enter),
                CompletionAction::Tab => Some(Key::Tab),
            };
            if popup.literal_actions.is_none()
                && let Some(key) = action
            {
                ui.input_mut(|input| {
                    input.events.push(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    })
                });
            }
            true
        } else {
            if !popup_open {
                self.popup = None;
            }
            false
        }
    }
}

fn accept_completion(item: &mut Item, range: Range<usize>, choice: &str) {
    if let Some(rich) = &mut item.rich_text {
        rich.reconcile_edit(&item.text, range.clone(), choice);
    }
    item.text.replace_range(range, choice);
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::project::Kind;

    fn entry(term: &str, scope: CompletionScope) -> CompletionEntry {
        CompletionEntry::new(term.to_owned(), scope)
    }

    fn key(key: Key, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn caret(ctx: &egui::Context, id: Id, index: usize) {
        let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(index),
            )));
        state.store(ctx, id);
        ctx.memory_mut(|memory| memory.request_focus(id));
    }

    fn click_events(position: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(position),
            egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]
    }

    fn drawn_label(output: egui::FullOutput, term: &str) -> egui::Pos2 {
        output
            .shapes
            .into_iter()
            .find_map(|shape| match shape.shape {
                egui::Shape::Text(text) if text.galley.text() == term => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing label {term}"))
    }

    #[test]
    fn project_auto_completion_a01_editing_scopes_and_duplicates() {
        let mut project = Project::new("Vocabulary");
        project.completions = vec![
            entry("First", All),
            entry("Second", All),
            entry("Third", All),
        ];
        let mut draft = Vocabulary::new(&project);
        draft.edit(1);
        draft.add_row();
        assert_eq!(draft.rows[2], entry("", GeneralText));
        assert_eq!(draft.editing, Some(2));
        assert!(draft.focus_term);
        draft.selected = None;
        assert!(!draft.return_key(false));
        assert!(draft.return_key(true));
        assert_eq!(draft.rows.last(), Some(&entry("", GeneralText)));
        assert_eq!(draft.editing, Some(4));

        draft.remove_row();
        assert_eq!(draft.selected, Some(3));
        assert_eq!(draft.editing, None);
        assert!(draft.return_key(false));
        assert_eq!(draft.editing, Some(3));
        supplied(&mut draft.rows, "second", All);
        assert_eq!(draft.rows.len(), 4);
        supplied(&mut draft.rows, "Second", GeneralText);
        assert_eq!(draft.rows.len(), 5);
        draft.rows[3] = entry("First", All);
        assert_eq!(
            draft.saved_rows(),
            [
                entry("First", All),
                entry("Second", All),
                entry("First", All),
                entry("Second", GeneralText),
            ]
        );
    }

    #[test]
    fn project_auto_completion_a01_edits_and_saves_from_the_list_ui() {
        let mut project = Project::new("Vocabulary");
        project.completions = vec![
            entry("First", All),
            entry("Second", All),
            entry("Third", All),
        ];
        let mut completion = CompletionUi::default();
        completion.open(&project);
        let ctx = egui::Context::default();
        #[cfg(target_os = "macos")]
        ctx.enable_accesskit();
        let mut run = |events, project: &mut Project, create| {
            let output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    completion.draw_vocabulary(ui.ctx(), project, create, None);
                },
            );
            #[cfg(target_os = "macos")]
            {
                let tree = output.platform_output.accesskit_update.as_ref().unwrap();
                assert!(
                    tree.nodes.iter().any(|(id, _)| *id == tree.focus),
                    "focused ID {:?} missing from vocabulary accessibility tree",
                    tree.focus,
                );
            }
            output
        };

        run(Vec::new(), &mut project, false);
        let middle = drawn_label(run(Vec::new(), &mut project, false), "Second");
        run(click_events(middle, true), &mut project, false);
        run(click_events(middle, false), &mut project, false);
        run(vec![key(Key::Enter, Modifiers::NONE)], &mut project, true);
        run(vec![egui::Event::Text("New".into())], &mut project, true);
        let save = drawn_label(run(Vec::new(), &mut project, true), "Save");
        run(click_events(save, true), &mut project, true);
        run(click_events(save, false), &mut project, true);
        assert_eq!(
            project.completions,
            [
                entry("First", All),
                entry("Second", All),
                entry("New", GeneralText),
                entry("Third", All),
            ]
        );
        assert!(completion.vocabulary.is_none());
    }

    #[test]
    fn project_auto_completion_a02_captures_project_selection() {
        let mut active = Project::new("Active");
        let control = Project::new("Control");
        capture(
            &mut active.completions,
            ["One", "Two", "First\nSecond", "one", "Other\rLine"],
        );
        assert_eq!(
            active.completions,
            [entry("One", GeneralText), entry("Two", GeneralText)]
        );
        assert!(control.completions.is_empty());

        let mut workspace = crate::Workspace::blank();
        let item = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(item).unwrap().text = "First\nSecond".into();
        let editor = Id::new(("body", item, false));
        let ctx = egui::Context::default();
        workspace.completion.track_editor(item, editor);
        for (start, end) in [(0, 5), (6, 12), (0, 12), (0, 5)] {
            let mut state = egui::text_edit::TextEditState::load(&ctx, editor).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(start),
                    egui::text::CCursor::new(end),
                )));
            state.store(&ctx, editor);
            let selected = workspace.completion_selection(&ctx).unwrap();
            workspace
                .completion
                .add_selection(&mut workspace.project, &selected);
        }
        assert_eq!(
            workspace.project.completions,
            [entry("First", GeneralText), entry("Second", GeneralText),]
        );

        let mut settings = CompletionUi::default();
        settings.open(&active);
        assert!(!settings.add_selection(&mut active, "Draft"));
        assert_eq!(active.completions.len(), 2);
        assert_eq!(
            settings.vocabulary.unwrap().rows.last(),
            Some(&entry("Draft", GeneralText))
        );
    }

    #[test]
    fn project_auto_completion_a03_orders_and_accepts_proper_prefixes() {
        let entries = [
            entry("Asteroid", All),
            entry("Aster Harbor", GeneralText),
            entry("Aster Harbor", All),
            entry("Ast", All),
            entry("Ast Script", CompletionScope::Element(0)),
        ];
        let suggestions = ["Aster Harbor".to_owned(), "Astonish".to_owned()];
        assert_eq!(
            matching("AST", &entries, None, suggestions),
            ["Aster Harbor", "Asteroid", "Astonish",]
        );
        assert!(matching("", &entries, None, []).is_empty());
        assert!(matching("Aster Harbor", &entries, None, []).is_empty());
        assert!(matching("Harbor", &entries, None, []).is_empty());

        let ctx = egui::Context::default();
        let mut completion = CompletionUi::default();
        let mut item = Item::new("Prose", Kind::Text);
        item.text = "📘 AST returned".into();
        let editor = Id::new("editor");
        let settings = EditorSettings {
            entries: &entries,
            format: None,
            automatic: AutomaticCompletion::Off,
            custom_only: true,
        };
        assert!(settings.allows_platform(true));
        assert!(!settings.allows_platform(false));
        assert!(!settings.automatic());
        let mut run = |events, text: &mut Item| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    completion.complete(ui, text, editor, &settings, true);
                    ui.add(
                        egui::TextEdit::multiline(&mut text.text)
                            .id(editor)
                            .lock_focus(true),
                    );
                },
            );
        };
        run(Vec::new(), &mut item);
        caret(&ctx, editor, 5);
        run(vec![key(Key::Escape, Modifiers::ALT)], &mut item);
        run(vec![key(Key::ArrowDown, Modifiers::NONE)], &mut item);
        run(vec![key(Key::Tab, Modifiers::NONE)], &mut item);
        assert_eq!(item.text, "📘 Asteroid returned");
    }

    #[test]
    fn project_auto_completion_a03_automatic_setting_and_manual_command_are_independent() {
        let mut workspace = crate::Workspace::blank();
        let item = workspace.project.items[0].children[0].id;
        workspace.project.completions = vec![entry("Aster Harbor", GeneralText)];
        workspace.preferences.completion_custom_list_only = true;
        assert_eq!(
            workspace.preferences.automatic_completion,
            AutomaticCompletion::Scripts
        );
        let editor = Id::new(("body", item, false));
        let ctx = egui::Context::default();
        let run = |workspace: &mut crate::Workspace, events| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.edit_text_item(ui, item, false);
                },
            );
        };

        run(&mut workspace, Vec::new());
        caret(&ctx, editor, 0);
        run(&mut workspace, vec![egui::Event::Text("ast".into())]);
        assert!(workspace.completion.popup.is_none());
        workspace.preferences.automatic_completion = AutomaticCompletion::Off;
        workspace.completion.request(&ctx);
        run(&mut workspace, Vec::new());
        assert_eq!(
            workspace.completion.popup.as_ref().unwrap().terms[0],
            "Aster Harbor"
        );
        run(&mut workspace, vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(workspace.project.get(item).unwrap().text, "Aster Harbor");

        workspace.project.get_mut(item).unwrap().text.clear();
        caret(&ctx, editor, 0);
        workspace.preferences.automatic_completion = AutomaticCompletion::Everywhere;
        run(&mut workspace, vec![egui::Event::Text("AST".into())]);
        assert_eq!(
            workspace.completion.popup.as_ref().unwrap().terms,
            ["Aster Harbor"]
        );
        run(&mut workspace, vec![key(Key::Tab, Modifiers::NONE)]);
        assert_eq!(workspace.project.get(item).unwrap().text, "Aster Harbor");
    }

    #[test]
    fn project_auto_completion_a04_applies_script_scope_and_actions() {
        let mut format = ScriptFormat::default();
        let rules = &mut format.element_mut(Element::Scene).completions;
        rules.include_project = true;
        rules.terms = vec!["Aster Local".into()];
        rules.delimiters = ";".into();
        rules.action = CompletionAction::Return;
        let entries = [
            entry("Aster Text", GeneralText),
            entry("Aster Scene", CompletionScope::Element(0)),
            entry("Aster All", All),
        ];
        let mut item = Item::new("Script", Kind::Text);
        item.text = "intro;  AST".into();
        item.set_script_mode(false, &format);
        for (kind, expected) in [
            (Element::GeneralText, vec!["Aster All", "Aster Text"]),
            (
                Element::GeneralTextCentered,
                vec!["Aster All", "Aster Text"],
            ),
            (
                Element::Scene,
                vec!["Aster Local", "Aster All", "Aster Scene"],
            ),
            (Element::Dialogue, vec![]),
        ] {
            item.script.as_mut().unwrap().set_kind(0, kind, &item.text);
            let context = script_context(&item, item.text.len(), &format);
            assert_eq!(matching("AST", &entries, context, []), expected);
        }
        item.script
            .as_mut()
            .unwrap()
            .set_kind(0, Element::Scene, &item.text);
        format
            .element_mut(Element::Scene)
            .completions
            .include_project = false;
        let context = script_context(&item, item.text.len(), &format);
        assert_eq!(matching("AST", &entries, context, []), ["Aster Local"]);
        let range = completion_range(&item.text, 11..11, ";");
        assert_eq!(&item.text[range], "AST");
        assert_eq!(completion_range("start; AST PH", 13..13, ";"), 7..13);

        // Exercise acceptance through the normal script transition handler.
        let ctx = egui::Context::default();
        let mut completion = CompletionUi::default();
        let editor = Id::new(("body", item.id, false));
        let mut view = crate::script_view::ScriptView::default();
        let mut run = |events| {
            let settings = EditorSettings {
                entries: &entries,
                format: Some(&format),
                automatic: AutomaticCompletion::Scripts,
                custom_only: true,
            };
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    completion.complete(ui, &mut item, editor, &settings, true);
                    view.draw(
                        ui,
                        &mut item,
                        &format,
                        false,
                        crate::rich_view::BodyView::Pane {
                            secondary: false,
                            scroll: Default::default(),
                            line_numbers: Default::default(),
                        },
                        |_, _| {},
                    );
                },
            );
        };
        run(Vec::new());
        caret(&ctx, editor, 11);
        run(vec![key(Key::Escape, Modifiers::ALT)]);
        run(vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(item.text, "intro;  Aster Local\n");
        assert_eq!(item.script.unwrap().kind(1), Element::Action);
    }

    fn imported_completion_format() -> ScriptFormat {
        use scribbler::scriptwriting::{CustomElement, ElementFormat};
        let cue = Element::Custom(0);
        let body = Element::Custom(1);
        let mut format = ScriptFormat::custom(
            "Phrases".into(),
            [(0, "Cue", 360), (1, "Body", 720)]
                .into_iter()
                .map(|(id, label, inset)| CustomElement {
                    id,
                    label: label.into(),
                    shortcut: None,
                    rules: ElementFormat::new(0, false, body, body),
                    paragraph: scribbler::rich_text::ParagraphFormat {
                        left_inset_twips: inset,
                        ..Default::default()
                    },
                    details: Default::default(),
                })
                .collect(),
        )
        .unwrap();
        let cue = format.element_mut(cue);
        cue.populated_tab_insert = "[normal Tab]".into();
        cue.completions = ElementCompletions {
            terms: vec!["Aster Local".into(), "Aster Line".into()],
            include_project: true,
            action: CompletionAction::Tab,
            phrase: Some(PhraseCompletions {
                learn: true,
                start: "[[".into(),
                end: "]]".into(),
                newline_terms: vec!["Aster Line".into()],
            }),
            ..Default::default()
        };
        format
    }

    fn phrase_project_terms() -> Vec<CompletionEntry> {
        vec![
            entry("Aster Project", CompletionScope::Element(0)),
            entry("Aster Global", All),
            entry("Aster Prose", GeneralText),
            entry("Aster Body", CompletionScope::Element(1)),
        ]
    }

    #[test]
    fn ssfi_t08_phrase_windows_switch_sources_without_widening_the_partial_range() {
        #[cfg(target_os = "macos")]
        {
            assert!(decimal_digits("١٢"));
            assert_eq!(trim_phrase_punctuation("“North Harbor”"), "North Harbor");
        }
        let entries = phrase_project_terms();
        let cue = Element::Custom(0);
        let mut format = imported_completion_format();
        let mut item = Item::new("Script", Kind::Text);
        item.set_script_mode(true, &format);
        let ctx = egui::Context::default();
        let editor = Id::new("phrase windows");
        for (include, learn, start, end, text, expected) in [
            (
                true,
                true,
                "A",
                "]]",
                "As",
                vec!["Aster Local", "Aster Line"],
            ),
            (
                true,
                true,
                "[[",
                "s",
                "[[As",
                vec!["Aster Local", "Aster Line"],
            ),
            (
                true,
                true,
                "[[",
                "]]",
                "[[As",
                vec!["Aster Global", "Aster Project"],
            ),
            (
                true,
                true,
                "[[",
                "]]",
                "As",
                vec!["Aster Local", "Aster Line"],
            ),
            (
                true,
                true,
                "[[",
                "]]",
                "[[Done]] As",
                vec!["Aster Local", "Aster Line"],
            ),
            (
                false,
                true,
                "[[",
                "]]",
                "[[As",
                vec!["Aster Local", "Aster Line"],
            ),
            (
                true,
                false,
                "[[",
                "]]",
                "[[As",
                vec!["Aster Local", "Aster Line", "Aster Global", "Aster Project"],
            ),
            (
                true,
                true,
                "",
                "]]",
                "As",
                vec!["Aster Global", "Aster Project"],
            ),
            (
                true,
                true,
                "",
                "]]",
                "Done]] As",
                vec!["Aster Local", "Aster Line"],
            ),
            (
                true,
                true,
                "[[",
                "",
                "[[As",
                vec!["Aster Global", "Aster Project"],
            ),
            (
                true,
                true,
                "[[",
                "",
                "As",
                vec!["Aster Local", "Aster Line"],
            ),
            (
                true,
                true,
                "",
                "",
                "As",
                vec!["Aster Local", "Aster Line", "Aster Global", "Aster Project"],
            ),
            (
                true,
                true,
                ".",
                "",
                "12. As",
                vec!["Aster Local", "Aster Line"],
            ),
            (
                true,
                true,
                ".",
                "",
                "12. INT. As",
                vec!["Aster Global", "Aster Project"],
            ),
            (
                true,
                true,
                ")",
                "",
                "12) As",
                vec!["Aster Local", "Aster Line"],
            ),
            (
                true,
                true,
                ")",
                "",
                "12) INT) As",
                vec!["Aster Global", "Aster Project"],
            ),
        ] {
            let rules = &mut format.element_mut(cue).completions;
            rules.include_project = include;
            let phrase = rules.phrase.as_mut().unwrap();
            phrase.learn = learn;
            phrase.start = start.into();
            phrase.end = end.into();
            item.text = text.into();
            item.script.as_mut().unwrap().set_kind(0, cue, text);
            caret(&ctx, editor, text.chars().count());
            let suggestions = EditorSettings {
                entries: &entries,
                format: Some(&format),
                automatic: AutomaticCompletion::Scripts,
                custom_only: true,
            }
            .candidates(&ctx, &item, editor, false)
            .unwrap();
            assert_eq!(suggestions.terms, expected, "{text}");
            assert_eq!(&item.text[suggestions.range], "As", "{text}");
        }
        let prose = EditorSettings {
            entries: &entries,
            format: None,
            automatic: AutomaticCompletion::Everywhere,
            custom_only: true,
        }
        .candidates(&ctx, &item, editor, false)
        .unwrap();
        assert_eq!(prose.terms, ["Aster Global", "Aster Prose"]);
        assert!(!learn_on_return(
            &mut Vec::new(),
            &format,
            cue,
            "12) NORTH HARBOR"
        ));
    }

    #[test]
    fn ssfi_t10_imports_and_reopens_scoped_project_vocabulary() {
        use sha2::{Digest, Sha256};
        use std::{fs, path::PathBuf};

        struct FixtureDirectory(PathBuf);
        impl Drop for FixtureDirectory {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let fixture = FixtureDirectory(
            std::env::temp_dir().join(format!("scribbler-ssfi-t10-{}", Uuid::new_v4())),
        );
        let package = fixture.0.join("Vocabulary.scriv");
        let manifest = package.join("Vocabulary.scrivx");
        let format_path = package.join("Settings/scriptformat.xml");
        fs::create_dir_all(package.join("Files")).unwrap();
        fs::create_dir_all(format_path.parent().unwrap()).unwrap();
        let draft = Uuid::new_v4();
        let research = Uuid::new_v4();
        let trash = Uuid::new_v4();
        fs::write(
            &manifest,
            format!(
                r#"<ScrivenerProject Version="2.0">
  <Binder><BinderItem UUID="{draft}" Type="DraftFolder"/>
          <BinderItem UUID="{research}" Type="ResearchFolder"/>
          <BinderItem UUID="{trash}" Type="TrashFolder"/></Binder>
  <Other><AutoCompleteList><Completion>Aster Nested List</Completion></AutoCompleteList></Other>
  <AutoCompleteList>
    <Completion Scope="-2">Aster All</Completion>
    <Completion Scope="-1">Aster Prose</Completion>
    <Completion Scope="0">Aster Cue</Completion>
    <Completion Scope="1">Aster Body</Completion>
    <Completion>Aster Missing</Completion>
    <Completion Scope="&#9; +1suffix">Aster Prefix</Completion>
    <Completion Scope="invalid">Aster Invalid</Completion>
    <Completion Scope="">Aster Empty Scope</Completion>
    <Completion Scope="50">Aster Out of Range</Completion>
    <Completion Scope="-3">Aster Negative</Completion>
    <Completion>  Space &amp; punctuation  </Completion>
    <Completion/>
    <Other>Aster Other</Other>
    <Other><Completion>Aster Nested Row</Completion></Other>
  </AutoCompleteList>
  <AutoCompleteList><Completion>Aster Second List</Completion></AutoCompleteList>
</ScrivenerProject>"#
            ),
        )
        .unwrap();
        fs::write(
            &format_path,
            r#"<ScrivenerScriptFormat Version="1.0"><Units>Points</Units><ScriptElements>
  <Element><Title>Cue</Title><ParagraphFormat><Indent>18</Indent></ParagraphFormat>
    <AutoCompleteList>
      <Completions><Completion>Aster Local</Completion></Completions>
      <AppendProjectAutoCompleteList>Yes</AppendProjectAutoCompleteList>
      <AutomaticallyAddPhrasesToProjectList>Yes</AutomaticallyAddPhrasesToProjectList>
      <PhraseStartDelimiter>([[)</PhraseStartDelimiter>
      <PhraseEndDelimiter>(]])</PhraseEndDelimiter>
    </AutoCompleteList>
  </Element>
  <Element><Title>Body</Title><ParagraphFormat><Indent>36</Indent></ParagraphFormat>
    <AutoCompleteList><AppendProjectAutoCompleteList>Yes</AppendProjectAutoCompleteList></AutoCompleteList>
  </Element>
  <Element><Title>Aside</Title><ParagraphFormat><Indent>54</Indent></ParagraphFormat>
    <AutoCompleteList><Completions><Completion>Aster Aside</Completion></Completions></AutoCompleteList>
  </Element>
</ScriptElements></ScrivenerScriptFormat>"#,
        )
        .unwrap();

        let source_hashes =
            || [&manifest, &format_path].map(|path| Sha256::digest(fs::read(path).unwrap()));
        let hashes = source_hashes();
        let expected_entries = [
            entry("Aster All", All),
            entry("Aster Prose", GeneralText),
            entry("Aster Cue", CompletionScope::Element(0)),
            entry("Aster Body", CompletionScope::Element(1)),
            entry("Aster Missing", All),
            entry("Aster Prefix", CompletionScope::Element(1)),
            entry("Aster Invalid", CompletionScope::Element(0)),
            entry("Aster Empty Scope", CompletionScope::Element(0)),
            entry("Aster Out of Range", CompletionScope::Element(50)),
            entry("Aster Negative", CompletionScope::Unresolved(-3)),
            entry("  Space & punctuation  ", All),
        ];
        let check = |project: &Project| {
            assert_eq!(project.completions, expected_entries);
            let format = project.script_format.as_ref().unwrap();
            let [cue, body, aside] = format.ordered_elements() else {
                panic!("expected Cue, Body and Aside");
            };
            let settings = EditorSettings {
                entries: &project.completions,
                format: Some(format),
                automatic: AutomaticCompletion::Everywhere,
                custom_only: true,
            };
            let ctx = egui::Context::default();
            let editor = Id::new("imported project vocabulary");
            for (role, text, expected) in [
                (
                    None,
                    "As",
                    &["Aster All", "Aster Missing", "Aster Prose"][..],
                ),
                (Some(*cue), "As", &["Aster Local"][..]),
                (
                    Some(*cue),
                    "[[As",
                    &[
                        "Aster All",
                        "Aster Cue",
                        "Aster Empty Scope",
                        "Aster Invalid",
                        "Aster Missing",
                    ][..],
                ),
                (
                    Some(*body),
                    "As",
                    &["Aster All", "Aster Body", "Aster Missing", "Aster Prefix"][..],
                ),
                (Some(*aside), "As", &["Aster Aside"][..]),
            ] {
                let mut item = Item::new("Completion witness", Kind::Text);
                if let Some(role) = role {
                    item.set_script_mode(true, format);
                    item.script.as_mut().unwrap().set_kind(0, role, text);
                }
                item.text = text.into();
                caret(&ctx, editor, text.chars().count());
                let suggestions = settings.candidates(&ctx, &item, editor, false).unwrap();
                assert_eq!(suggestions.terms, expected, "{role:?}: {text}");
                assert_eq!(&item.text[suggestions.range], "As");
            }
        };
        for (index, source) in [&package, &manifest].into_iter().enumerate() {
            let project = scribbler::interchange::import_scrivener(source).unwrap();
            check(&project);
            let output = fixture.0.join(format!("Converted-{index}.scbr"));
            project.write(&output).unwrap();
            check(&Project::read(output).unwrap());
            assert_eq!(source_hashes(), hashes);
        }
    }

    #[test]
    fn ssfi_t08_learns_on_ordinary_return_and_persists_role_scope() {
        let mut workspace = crate::Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        let editor = Id::new(("body", id, false));
        let ctx = egui::Context::default();
        let mut format = imported_completion_format();
        workspace.project.script_format = Some(format.clone());
        workspace.project.completions = phrase_project_terms();
        workspace.preferences.automatic_completion = AutomaticCompletion::Off;
        let run = |workspace: &mut crate::Workspace, events| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.edit_text_item(ui, id, false);
                },
            );
        };
        let cue = Element::Custom(0);
        let set_text = |workspace: &mut crate::Workspace, text: &str, format: &ScriptFormat| {
            let item = workspace.project.get_mut(id).unwrap();
            item.text = text.into();
            item.rich_text = None;
            item.set_script_mode(true, format);
            item.script.as_mut().unwrap().set_kind(0, cue, text);
            run(workspace, Vec::new());
            caret(&ctx, editor, text.chars().count());
        };
        set_text(&mut workspace, "[[NORTH HARBOR]", &format);
        run(&mut workspace, vec![egui::Event::Text("]".into())]);
        assert_eq!(workspace.project.completions.len(), 4);
        run(&mut workspace, vec![egui::Event::Text(" trailing".into())]);
        assert_eq!(workspace.project.completions.len(), 4);
        run(&mut workspace, vec![key(Key::Enter, Modifiers::NONE)]);
        assert!(
            workspace
                .project
                .completions
                .contains(&entry("North Harbor", CompletionScope::Element(0)))
        );
        for text in [
            "[[SOUTH PIER",
            "MISSING START",
            "[[]]",
            "[[Aster Local]]",
            "[[ASTER GLOBAL]]",
            "[[NORTH HARBOR]]",
            "[[SAILOR'S WATCH]]",
        ] {
            set_text(&mut workspace, text, &format);
            run(&mut workspace, vec![key(Key::Enter, Modifiers::NONE)]);
        }
        let phrase = format.element_mut(cue).completions.phrase.as_mut().unwrap();
        phrase.start = ".".into();
        phrase.end.clear();
        workspace.project.script_format = Some(format.clone());
        for text in ["12. WEST SHORE", "12. INT. WEST SHORE"] {
            set_text(&mut workspace, text, &format);
            run(&mut workspace, vec![key(Key::Enter, Modifiers::NONE)]);
            if text == "12. WEST SHORE" {
                assert_eq!(workspace.project.completions.len(), 7);
            }
        }
        assert_eq!(
            &workspace.project.completions[4..],
            [
                entry("North Harbor", CompletionScope::Element(0)),
                entry("South Pier", CompletionScope::Element(0)),
                entry("Sailor's Watch", CompletionScope::Element(0)),
                entry("West Shore", CompletionScope::Element(0)),
            ]
        );
        let path = std::env::temp_dir().join(format!("scribbler-phrase-{}.project", Uuid::new_v4()));
        workspace.project.write_new(&path).unwrap();
        let reopened = Project::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(reopened.completions, workspace.project.completions);
        assert_eq!(reopened.script_format, workspace.project.script_format);
    }

    #[test]
    fn ssfi_t08_accepts_literal_actions_on_return_only_and_keeps_local_precedence() {
        for (text, selection, acceptance, project_action, duplicate, expected) in [
            (
                "As",
                0,
                Key::Enter,
                CompletionAction::Tab,
                false,
                "Aster Local",
            ),
            (
                "As",
                1,
                Key::Enter,
                CompletionAction::None,
                false,
                "Aster Line\n",
            ),
            (
                "As",
                1,
                Key::Tab,
                CompletionAction::Tab,
                false,
                "Aster Line",
            ),
            (
                "[[As",
                1,
                Key::Enter,
                CompletionAction::Tab,
                false,
                "[[Aster Project\t",
            ),
            (
                "[[As",
                1,
                Key::Tab,
                CompletionAction::Tab,
                false,
                "[[Aster Project",
            ),
            (
                "[[As",
                1,
                Key::Enter,
                CompletionAction::Return,
                false,
                "[[Aster Project\n",
            ),
            (
                "[[As",
                1,
                Key::Enter,
                CompletionAction::None,
                false,
                "[[Aster Project",
            ),
            (
                "[[As",
                1,
                Key::Enter,
                CompletionAction::Tab,
                true,
                "[[Aster Project\n",
            ),
            ("[[As", 0, Key::Escape, CompletionAction::Tab, false, "[[As"),
        ] {
            let mut workspace = crate::Workspace::blank();
            let id = workspace.project.items[0].children[0].id;
            let editor = Id::new(("body", id, false));
            let ctx = egui::Context::default();
            let cue = Element::Custom(0);
            let mut format = imported_completion_format();
            let rules = &mut format.element_mut(cue).completions;
            rules.action = project_action;
            if duplicate {
                rules.terms.push("ASTER PROJECT".into());
                rules
                    .phrase
                    .as_mut()
                    .unwrap()
                    .newline_terms
                    .push("ASTER PROJECT".into());
            }
            let item = workspace.project.get_mut(id).unwrap();
            item.text = text.into();
            item.set_script_mode(true, &format);
            item.script.as_mut().unwrap().set_kind(0, cue, text);
            workspace.project.script_format = Some(format);
            workspace.project.completions = phrase_project_terms();
            workspace.preferences.completion_custom_list_only = true;
            let run = |workspace: &mut crate::Workspace, events| {
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        workspace.edit_text_item(ui, id, false);
                    },
                );
            };
            run(&mut workspace, Vec::new());
            caret(&ctx, editor, text.len());
            run(&mut workspace, vec![key(Key::Escape, Modifiers::ALT)]);
            for _ in 0..selection {
                run(&mut workspace, vec![key(Key::ArrowDown, Modifiers::NONE)]);
            }
            run(&mut workspace, vec![key(acceptance, Modifiers::NONE)]);
            let item = workspace.project.get(id).unwrap();
            assert_eq!(item.text, expected);
            assert_eq!(
                crate::rich_view::cursor_bytes(&ctx, editor, &item.text),
                Some(item.text.len()..item.text.len())
            );
            assert_eq!(workspace.project.completions.len(), 4);
            if expected.ends_with('\n') {
                assert_eq!(item.script.as_ref().unwrap().kind(1), cue);
            }
            if acceptance != Key::Escape {
                run(&mut workspace, vec![key(Key::Z, Modifiers::COMMAND)]);
                assert_eq!(
                    workspace.project.get(id).unwrap().text,
                    text,
                    "undo after {expected:?}"
                );
            }
        }
    }

    #[test]
    fn project_auto_completion_a05_saves_order_and_preserves_scope_positions() {
        let mut project = Project::new("Vocabulary");
        let mut draft = Vocabulary::new(&project);
        draft.rows = vec![
            entry("General", GeneralText),
            entry("Shared", All),
            entry("Scene", CompletionScope::Element(0)),
        ];
        draft.edit(2);
        draft.rows[2] = entry("Edited", CompletionScope::Element(0));
        project.completions = draft.saved_rows();
        let path = std::env::temp_dir().join(format!(
            "scribbler-completions-{}.scbr",
            Uuid::new_v4()
        ));
        project.write(&path).unwrap();
        let reopened = Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(reopened.completions, project.completions);

        let mut format = ScriptFormat::default();
        assert_eq!(
            label(reopened.completions[2].scope(), &format),
            "Scene Heading"
        );
        assert!(format.move_element(1, 0));
        assert_eq!(label(reopened.completions[2].scope(), &format), "Action");
        assert_eq!(
            label(CompletionScope::Element(40), &format),
            "Unavailable Element"
        );
        let mut destination = Project::new("Destination");
        destination.completions = vec![entry("Edited", CompletionScope::Element(0))];
        for row in reopened.completions {
            supplied(&mut destination.completions, row.term(), row.scope());
        }
        assert_eq!(
            destination.completions,
            [
                entry("Edited", CompletionScope::Element(0)),
                entry("General", GeneralText),
                entry("Shared", All),
            ]
        );
        assert_eq!(
            serde_json::from_str::<CompletionEntry>(r#""Legacy""#)
                .unwrap()
                .scope(),
            All
        );
        assert_eq!(
            serde_json::from_str::<CompletionEntry>(r#"{"term":"Legacy"}"#)
                .unwrap()
                .scope(),
            All
        );
    }

    #[test]
    fn writing_utilities_a01_accepts_a_saved_project_completion() {
        let mut project = Project::new("Novel");
        supplied(&mut project.completions, " Élodie ", GeneralText);
        supplied(&mut project.completions, "élodie", GeneralText);
        let saved = serde_json::to_vec(&project).unwrap();
        let project: Project = serde_json::from_slice(&saved).unwrap();
        assert_eq!(project.completions.len(), 1);
        let mut item = Item::new("Scene", Kind::Text);
        item.text = "📘 él returned".into();
        let caret = "📘 él".len();
        let range = completion_range(&item.text, caret..caret, "");
        let choices = matching(&item.text[range.clone()], &project.completions, None, []);
        accept_completion(&mut item, range, &choices[0]);
        assert_eq!(item.text, "📘 Élodie returned");
    }
}
