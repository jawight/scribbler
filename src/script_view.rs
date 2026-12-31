use crate::ToolbarIcon;
use std::ops::Range;

use crate::page_view::Canvas;
use crate::rich_clipboard::{self, ManuscriptSelection};
use crate::rich_view::{BodyView, EditorToolbar};
use eframe::egui::{self, FontId, Id, Key, Modifiers, TextEdit, Ui};
use scribbler::preferences::PageViewPreferences;
use scribbler::{
    project::Item,
    rich_text::{
        FontFormat, FormatChange, NamedStyle, RevisionLevel, RevisionSettings, RichText,
        WritingDirection,
    },
    scriptwriting::{
        CompletionAction, CustomElement, Element, EmptyTabAction, ScriptDocument, ScriptFormat,
        expand_transcript_tab,
    },
};

pub(crate) mod screenplay_paste;

struct RoleUndo {
    body: String,
    previous_rich: Option<RichText>,
    previous_script: ScriptDocument,
    applied_rich: Option<RichText>,
    applied_script: ScriptDocument,
}

struct ScriptEditState {
    text: String,
    rich: Option<RichText>,
    script: ScriptDocument,
    plain_caret: Option<usize>,
    cursor: Option<egui::text::CCursorRange>,
    screenplay_cursor: Option<egui::text::CCursorRange>,
}

impl ScriptEditState {
    fn capture(
        text: &str,
        rich: Option<&RichText>,
        script: &ScriptDocument,
        plain_caret: Option<usize>,
    ) -> Self {
        Self {
            text: text.to_owned(),
            rich: rich.cloned(),
            script: script.clone(),
            plain_caret,
            cursor: None,
            screenplay_cursor: None,
        }
    }
}

#[derive(Default)]
pub(super) struct ScriptView {
    role_undo: std::collections::HashMap<Id, Vec<RoleUndo>>,
    text_edit_history: std::collections::HashMap<Id, Vec<(ScriptEditState, ScriptEditState)>>,
    plain_caret: std::collections::HashMap<Id, usize>,
    pub(super) clipboard_styles: Vec<NamedStyle>,
    pub(super) completion_return: Option<(Element, String)>,
    pub(super) substitutions: scribbler::preferences::Substitutions,
    pub(super) opposing_playback_seconds: Option<f64>,
    pub(super) timestamp_pattern: String,
    pub(super) picker_on_empty_return: bool,
    pub(super) footer_preferences: PageViewPreferences,
    pub(super) revision: Option<RevisionLevel>,
    pub(super) hide_markup: bool,
    pub(super) revision_settings: RevisionSettings,
    pub(super) session_revision_removal: Option<FormatChange>,
}

impl ScriptView {
    pub(super) fn clear_edit_history(&mut self) {
        self.role_undo.clear();
        self.text_edit_history.clear();
        self.plain_caret.clear();
    }

    pub(super) fn clear_editor_history(&mut self, editor: Id) {
        self.role_undo.remove(&editor);
        self.text_edit_history.remove(&editor);
        self.plain_caret.remove(&editor);
    }

    pub(super) fn screenplay_history_action(
        &self,
        ctx: &egui::Context,
        id: Id,
        item: &Item,
        redo: bool,
    ) -> Option<&'static str> {
        let state = TextEdit::load_state(ctx, id)?;
        let cursor = state.cursor.char_range()?;
        let current = (cursor, item.text.clone());
        let mut undoer = state.undoer();
        let (target_cursor, target_text) = if redo {
            undoer.redo(&current)?
        } else {
            undoer.undo(&current)?
        };
        self.text_edit_history
            .get(&id)?
            .iter()
            .rev()
            .find_map(|(old, new)| {
                let (from, to) = if redo { (old, new) } else { (new, old) };
                (from.screenplay_cursor.is_some()
                    && from.text == item.text
                    && from.rich == item.rich_text
                    && Some(&from.script) == item.script.as_ref()
                    && to.text == *target_text
                    && to.screenplay_cursor == Some(*target_cursor))
                .then_some(screenplay_paste::ACTION)
            })
    }

    #[cfg(test)]
    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        item: &mut Item,
        format: &ScriptFormat,
        secondary: bool,
        view: BodyView<'_>,
        zoom: impl FnOnce(&mut Ui, bool),
    ) -> bool {
        self.draw_with_toolbar(ui, item, format, secondary, view, EditorToolbar::Inline, zoom)
    }

    pub(super) fn draw_with_toolbar(
        &mut self,
        ui: &mut Ui,
        item: &mut Item,
        format: &ScriptFormat,
        secondary: bool,
        view: BodyView<'_>,
        mut toolbar: EditorToolbar<'_>,
        zoom: impl FnOnce(&mut Ui, bool),
    ) -> bool {
        self.completion_return = None;
        let continuous = matches!(view, BodyView::Continuous(..));
        let scroll = match view {
            BodyView::Pane { scroll, .. } => scroll,
            BodyView::Continuous(_, tracking) => {
                tracking.map_or_else(Default::default, |(scroll, _)| scroll)
            }
            BodyView::Pages(_) => Default::default(),
        };
        let Some(script) = &mut item.script else {
            return false;
        };
        let id = Id::new(("body", item.id, secondary));
        let typing_role_id = id.with("script typing role");
        let preserve_typing = super::rich_view::caret_preservation(ui.ctx(), id);
        let timestamp_edit = super::rich_view::take_timestamp_edit(ui.ctx(), id);
        let state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        let mut changed_by_undo = false;
        if ui.is_enabled()
            && ui.memory(|memory| memory.has_focus(id))
            && let Some(history) = self.role_undo.get_mut(&id)
            && history.last().is_some_and(|entry| {
                entry.body == item.text
                    && entry.applied_rich == item.rich_text
                    && entry.applied_script == *script
            })
            && consume_exact(ui, Modifiers::COMMAND, Key::Z)
            && let Some(entry) = history.pop()
        {
            item.rich_text = entry.previous_rich;
            *script = entry.previous_script;
            ui.ctx()
                .data_mut(|data| data.remove::<(usize, Element)>(typing_role_id));
            changed_by_undo = true;
        }
        let caret = state.cursor.char_range().unwrap_or_default();
        let primary = byte_at(&item.text, caret.primary.index);
        let selection = caret.as_sorted_char_range();
        let range = byte_at(&item.text, selection.start)..byte_at(&item.text, selection.end);
        let color_settings = self.revision_settings;
        let selected = (!range.is_empty()).then_some(&range);
        let can_remove = color_settings.can_remove_current(
            self.revision,
            selected,
            item.rich_text.as_ref().map_or(&[], RichText::spans),
        );
        let change = toolbar.show(ui, |ui| {
            super::rich_view::revision_menu(
                ui,
                id,
                &mut self.revision,
                color_settings,
                selected.is_some(),
                can_remove,
            )
        }).flatten();
        let revision = self.revision;
        let mut revision_changed = false;
        if let Some(change) = change {
            if selected.is_none() && continuous {
                self.session_revision_removal = Some(change);
            } else {
                revision_changed = item.rich_text.get_or_insert_with(Default::default).apply(
                    &item.text,
                    selected.cloned().unwrap_or(0..item.text.len()),
                    change,
                );
            }
        }
        let start = item.text[..primary]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let line = item.text[start..].split('\n').next().unwrap_or_default();
        let paragraph = item.text[..start]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        let empty = line.trim().is_empty();
        let mut transcript = script.transcript();
        let (mut changed, match_style_clicked) = toolbar
            .show(ui, |ui| ui.horizontal(|ui| {
                (
                    ui.checkbox(&mut transcript, "Transcript mode").changed(),
                    cfg!(target_os = "macos")
                        && ui
                            .add_enabled(
                                !crate::style_selection::active(ui.ctx(), id),
                                egui::Button::new("Paste and Match Style"),
                            )
                            .clicked(),
                )
            }).inner)
            .unwrap_or_default();
        if changed {
            script.set_transcript(transcript);
        }
        changed |= revision_changed || changed_by_undo;
        let current = script.formatted_kind(paragraph, start, item.rich_text.as_ref(), format);
        let matched = if !line.is_empty() {
            script.matched_kind(paragraph, start, item.rich_text.as_ref(), format)
        } else {
            current
        };
        let mut kind = current;
        let focused = ui.is_enabled() && ui.memory(|memory| memory.has_focus(id));
        let mut open_picker =
            focused && consume_exact(ui, Modifiers::COMMAND | Modifiers::SHIFT, Key::Y);
        let tab = focused && consume_exact(ui, Modifiers::NONE, Key::Tab);
        if tab {
            ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
        }
        let dismiss_picker = egui::Popup::is_id_open(ui.ctx(), id.with("script element popup"))
            && ui.input(|input| input.key_pressed(Key::Escape));
        let mut edit = None;
        let mut edit_range = range.clone();
        let mut return_opening = false;
        let mut skeleton_tab = false;
        let mut empty_tab_role = false;
        let mut extra_tab_break = false;
        let automatic = !transcript && format.automatic_parentheses(kind);
        let line_end = start + line.len();
        let populated = !line.is_empty();
        let ordinary_selection = range.start >= start && range.end <= start + line.len();
        let clipboard = focused.then(|| take_paste_event(ui)).flatten();
        let cut = if focused && clipboard.is_none() {
            self.copy_selection(
                ui,
                id,
                &item.text,
                item.rich_text.as_ref(),
                script,
                format,
                range.clone(),
            )
        } else {
            None
        };
        if transcript && tab {
            let template = match (kind, line.is_empty()) {
                (Element::TimeText, true) => Some(&format.transcript_tabs.empty_time_line),
                (Element::SpeakerTimeText, false) => Some(&format.transcript_tabs.after_speaker),
                (Element::SpeakerTimeText, true) => {
                    kind = Element::TimeText;
                    None
                }
                _ => {
                    kind = format.element(kind).tab;
                    None
                }
            };
            if let Some(template) = template {
                let text = expand_transcript_tab(
                    template,
                    self.opposing_playback_seconds,
                    &self.timestamp_pattern,
                );
                ui.input_mut(|input| input.events.push(egui::Event::Paste(text)));
            }
        } else if !transcript && ordinary_selection {
            let enter = !tab && focused && consume_exact(ui, Modifiers::NONE, Key::Enter);
            let command_kind = if (tab || enter)
                && !continuous
                && range.is_empty()
                && !line.is_empty()
                && (tab || (!empty && primary == start + line.len()))
                && !ui.input(|input| {
                    input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::Ime(_)))
                })
                && script
                    .character_completions(&item.text, paragraph)
                    .is_empty()
            {
                matched
            } else {
                kind
            };
            let style = item
                .rich_text
                .as_ref()
                .and_then(|rich| rich.paragraph_style_at(start));
            let rules = format.keyboard_element(command_kind, style);
            if tab && automatic && matches!(line, "()" | "(" | ")") {
                kind = available_destination(format, rules.tab);
                skeleton_tab = true;
            } else if tab {
                let caret_relative = !continuous && range.is_empty();
                let before_typing = if automatic && line.starts_with('(') && line.ends_with(')') {
                    false
                } else if caret_relative {
                    primary == start
                } else {
                    empty
                };
                let insert = if before_typing {
                    &rules.empty_tab_insert
                } else {
                    &rules.populated_tab_insert
                };
                let target = if before_typing {
                    rules.tab
                } else {
                    rules.tab_after_text.unwrap_or(rules.tab)
                };
                if rules.allow_tabs {
                    edit = Some(("\t".into(), kind));
                } else if before_typing && (caret_relative || line.is_empty()) {
                    match rules.empty_tab_action() {
                        EmptyTabAction::Insert => {
                            let text = if insert.is_empty() {
                                "\t".into()
                            } else {
                                insert.clone()
                            };
                            edit = Some((text, kind));
                        }
                        EmptyTabAction::GoTo => {
                            kind = available_destination(format, target);
                            empty_tab_role = line.is_empty() && format.automatic_parentheses(kind);
                        }
                    }
                } else if !insert.is_empty() && !line.contains(insert) {
                    edit = Some((insert.clone(), kind));
                } else if before_typing {
                    kind = available_destination(format, target);
                } else {
                    let target = available_destination(format, target);
                    extra_tab_break = start < range.start
                        && range.end < line_end
                        && format.automatic_parentheses(target);
                    edit = Some(("\n".into(), target));
                }
            } else if enter {
                if rules.completions.include_project
                    && rules
                        .completions
                        .phrase
                        .as_ref()
                        .is_some_and(|phrase| phrase.learn)
                {
                    self.completion_return = Some((command_kind, line.to_owned()));
                }
                let midline_split = (Element::SCREENPLAY.contains(&kind)
                    || format.custom_element(kind).is_some())
                    && !empty
                    && start < primary
                    && primary < line_end
                    && item
                        .rich_text
                        .as_ref()
                        .is_none_or(|rich| rich.format_at(start).named_style.is_none());
                let literal_line_end = primary == line_end
                    && (line == "\t" || (rules.append_colon && line.ends_with(':')));
                let bounded_return = !continuous
                    && range.is_empty()
                    && (midline_split || literal_line_end)
                    && !ui.input(|input| {
                        input
                            .events
                            .iter()
                            .any(|event| matches!(event, egui::Event::Ime(_)))
                    })
                    && script
                        .character_completions(&item.text, paragraph)
                        .is_empty();
                let colon = !empty
                    && rules.append_colon
                    && (bounded_return || !item.text[start..range.start].trim_end().ends_with(':'));
                let return_target = available_destination(format, rules.enter);
                if automatic && colon && range.is_empty() {
                    edit = Some((":\n".into(), return_target));
                } else if automatic
                    && !line.is_empty()
                    && range.is_empty()
                    && !(primary == line_end && line.starts_with('(') && line.ends_with(')'))
                {
                    let prefix = &item.text[start..primary];
                    return_opening = !prefix.starts_with('(');
                    if item.text[primary..line_end].starts_with(')') {
                        edit_range.end += 1;
                    }
                    let closing = if prefix.ends_with(')') { "\n" } else { ")\n" };
                    edit = Some((closing.into(), return_target));
                } else if bounded_return && midline_split {
                    edit = Some(("\n".into(), kind));
                } else if empty && self.picker_on_empty_return && !bounded_return {
                    open_picker = true;
                } else {
                    let text = if colon { ":\n" } else { "\n" };
                    let next = if empty
                        && !(line.is_empty() && format.automatic_parentheses(return_target))
                    {
                        kind
                    } else {
                        return_target
                    };
                    edit = Some((text.into(), next));
                }
            } else if focused
                && automatic
                && range.is_empty()
                && line == "()"
                && primary == start + 1
                && consume_exact(ui, Modifiers::NONE, Key::Delete)
                && start > 0
            {
                edit_range = start - 1..line_end;
                edit = Some((String::new(), kind));
            }
        }

        let elements = picker_elements(format, transcript);
        let numbered = focused.then(|| numbered_element(ui, &elements)).flatten();
        if let Some(selected) = numbered {
            kind = selected;
        }
        // Matching supplies the picker and ordinary key destinations. It does
        // not rewrite the stored role used for the source paragraph and export.
        let picker_kind = if !transcript
            && !line.is_empty()
            && edit.is_none()
            && kind == current
            && numbered.is_none()
        {
            matched
        } else {
            kind
        };
        let mut selected = None;
        let mut picker = |ui: &mut Ui| {
            selected = draw_picker(ui, id, picker_kind, &elements, open_picker, format);
        };
        if continuous {
            zoom(ui, false);
            toolbar.show(ui, |ui| ui.horizontal(picker));
        } else {
            crate::page_view::footer_with(
                ui,
                id,
                &item.text,
                &self.footer_preferences,
                matches!(view, BodyView::Pages(_)),
                true,
                |ui| {
                    zoom(ui, true);
                    picker(ui);
                },
            );
        }
        let scale = crate::editor_zoom::configured(ui, id).map_or(1.0, |(scale, _)| scale);
        if let Some(selected) = selected {
            kind = selected;
        }
        let mut refocus = dismiss_picker || selected.is_some();
        let explicit = (selected.is_some() || numbered.is_some()) && ui.is_enabled();
        if explicit {
            edit = None;
            skeleton_tab = false;
        }
        let apply_role = explicit || kind != current || skeleton_tab || empty_tab_role;
        let enabled_role = !transcript && format.automatic_parentheses(kind);
        let wrap_destination = !transcript
            && edit.as_ref().is_some_and(|(text, role)| {
                text.ends_with('\n')
                    && format.automatic_parentheses(*role)
                    && (edit_range.end == line_end || extra_tab_break)
            });
        let track_edit = apply_role || wrap_destination || automatic && edit.is_some();
        let initial = track_edit.then(|| {
            ScriptEditState::capture(
                &item.text,
                item.rich_text.as_ref(),
                script,
                self.plain_caret.get(&id).copied(),
            )
        });
        let mut cursor = caret;
        let mut text_edited = false;
        if apply_role {
            let first = if explicit && !transcript {
                paragraph_start(&item.text, range.start)
            } else {
                start
            };
            let last = if explicit && !transcript && !range.is_empty() {
                paragraph_start(&item.text, range.end - 1)
            } else {
                start
            };
            let mut row = item.text[..first]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count();
            let mut at = first;
            let mut limit = last.max(first);
            loop {
                let line = item.text[at..].split('\n').next().unwrap_or_default();
                let mut end = at + line.len();
                let edges = if !transcript && (explicit || skeleton_tab || line.is_empty()) {
                    if skeleton_tab {
                        vec![(at..end, if enabled_role { "()" } else { "" })]
                    } else {
                        parenthesis_edges(line, at, enabled_role)
                    }
                } else {
                    Vec::new()
                };
                let empty_pair = enabled_role && (line.is_empty() || skeleton_tab);
                let old_end = end;
                for (edge, replacement) in edges {
                    let delta = replacement.len() as isize - edge.len() as isize;
                    let edge_start = item.text[..edge.start].chars().count();
                    let edge_end = edge_start + edge.len();
                    for position in [&mut cursor.primary, &mut cursor.secondary] {
                        if position.index > edge_end {
                            position.index = position.index.saturating_add_signed(delta);
                        } else if position.index >= edge_start {
                            position.index =
                                edge_start + usize::from(empty_pair || replacement == "(");
                        }
                    }
                    replace_script_text(
                        &mut item.text,
                        &mut item.rich_text,
                        script,
                        edge,
                        replacement,
                        kind,
                    );
                    end = end.saturating_add_signed(delta);
                    text_edited = true;
                }
                changed |= script.set_kind(row, kind, &item.text);
                if !transcript {
                    apply_element_style(&mut item.rich_text, &item.text, at, kind, format);
                    if let Some(foreground) = format
                        .custom_element(kind)
                        .and_then(|custom| custom.details.foreground)
                        && let Some(rich) = &mut item.rich_text
                    {
                        rich.apply(
                            &item.text,
                            at..end,
                            FormatChange::Foreground(Some(foreground)),
                        );
                    }
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(typing_role_id, (row, kind)));
                    changed = true;
                }
                if at >= limit {
                    break;
                }
                limit = limit.saturating_add_signed(end as isize - old_end as isize);
                row += 1;
                at = end + 1;
            }
        }
        if let Some((mut text, next)) = edit {
            if wrap_destination {
                text.push_str("()");
            }
            let end = edit_range.start + text.len();
            let destination = end - if wrap_destination { 2 } else { 0 };
            if extra_tab_break {
                text.push('\n');
            }
            replace_script_text(
                &mut item.text,
                &mut item.rich_text,
                script,
                edit_range.clone(),
                &text,
                next,
            );
            let mut caret_byte = end - usize::from(wrap_destination);
            let mut destination = destination;
            if return_opening {
                replace_script_text(
                    &mut item.text,
                    &mut item.rich_text,
                    script,
                    start..start,
                    "(",
                    kind,
                );
                caret_byte += 1;
                destination += 1;
            }
            if let Some(preserve) = preserve_typing {
                item.rich_text
                    .get_or_insert_with(Default::default)
                    .set_preserved_typing(&item.text, edit_range.start..caret_byte, preserve);
            }
            if text.contains('\n') {
                apply_element_style(&mut item.rich_text, &item.text, destination, next, format);
                let row = item.text[..destination]
                    .bytes()
                    .filter(|byte| *byte == b'\n')
                    .count();
                if extra_tab_break {
                    let suffix = destination + 3;
                    script.set_kind(row + 1, kind, &item.text);
                    apply_element_style(&mut item.rich_text, &item.text, suffix, kind, format);
                }
                ui.ctx()
                    .data_mut(|data| data.insert_temp(typing_role_id, (row, next)));
            }
            cursor = egui::text::CCursorRange::one(egui::text::CCursor::new(
                item.text[..caret_byte].chars().count(),
            ));
            text_edited = true;
            changed = true;
        }
        if text_edited {
            let mut state = state.clone();
            if let Some(initial) = initial.filter(|initial| initial.text != item.text) {
                let mut undoer = state.undoer();
                undoer.add_undo(&(caret, initial.text.clone()));
                undoer.add_undo(&(cursor, item.text.clone()));
                state.set_undoer(undoer);
                self.remember_text_edit(
                    id,
                    initial,
                    ScriptEditState::capture(&item.text, item.rich_text.as_ref(), script, None),
                );
            }
            state.cursor.set_char_range(Some(cursor));
            state.store(ui.ctx(), id);
        } else if explicit
            && !transcript
            && (format.custom_element(kind).is_some() || populated)
            && let Some(initial) = initial
            && (initial.rich != item.rich_text || initial.script != *script)
        {
            let mut state = state.clone();
            let mut undoer = state.undoer();
            undoer.add_undo(&(caret, item.text.clone()));
            state.set_undoer(undoer);
            state.store(ui.ctx(), id);
            let history = self.role_undo.entry(id).or_default();
            if history.len() >= egui::util::undoer::Settings::default().max_undos {
                history.remove(0);
            }
            history.push(RoleUndo {
                body: item.text.clone(),
                previous_rich: initial.rich,
                previous_script: initial.script,
                applied_rich: item.rich_text.clone(),
                applied_script: script.clone(),
            });
        }
        let custom = format
            .custom_element(kind)
            .filter(|custom| !transcript && !custom.details.style_delimiter.is_empty());
        let mut plain_caret = self.plain_caret.remove(&id).filter(|&at| range == (at..at));
        refocus |= match_style_clicked;
        let pasted = match (clipboard, match_style_clicked) {
            (_, true) => read_script_clipboard(ui, true, ""),
            (Some((match_style, text)), false) => read_script_clipboard(ui, match_style, &text),
            _ => None,
        };
        if let Some((mut selection, match_style)) =
            pasted.filter(|_| !text_edited && !timestamp_edit)
        {
            let mut previous =
                ScriptEditState::capture(&item.text, item.rich_text.as_ref(), script, plain_caret);
            previous.cursor = Some(caret);
            let mut state = state.clone();
            let mut undoer = state.undoer();
            undoer.add_undo(&(caret, item.text.clone()));

            let first = paragraph_start(&item.text, range.start);
            let first_row = item.text[..first]
                .bytes()
                .filter(|&byte| byte == b'\n')
                .count();
            let destination_kind =
                script.formatted_kind(first_row, first, item.rich_text.as_ref(), format);
            let destination = item
                .rich_text
                .as_ref()
                .and_then(|rich| rich.paragraph_style_at(first))
                .unwrap_or_else(|| format.paragraph_format(destination_kind));
            if !match_style {
                crate::smart_clipboard::pad(
                    ui,
                    &item.text,
                    range.clone(),
                    item.rich_text.as_ref(),
                    &mut selection,
                );
            }
            let attributed = selection.rich.is_some();
            if let Some(rich) = &mut selection.rich {
                rich.resolve_clipboard_styles(&selection.styles, &self.clipboard_styles);
            }
            let rich = item.rich_text.get_or_insert_with(Default::default);
            script.replace_at(&item.text, range.clone(), &selection.text, destination_kind);
            rich.replace_from_clipboard(
                &mut item.text,
                range.clone(),
                &selection.text,
                selection.rich,
                destination,
                match_style,
            );
            let mut at = range.start + selection.text.len();
            if !transcript && attributed {
                let mut at = first;
                for (row, line) in item.text[first..].split('\n').enumerate() {
                    if at > range.start + selection.text.len() {
                        break;
                    }
                    if !line.is_empty()
                        && let Some(style) = rich.paragraph_style_at(at)
                    {
                        script.set_kind(first_row + row, format.match_paragraph(style), &item.text);
                    }
                    at += line.len() + 1;
                }
            }
            if !attributed {
                let change = revision.map_or(color_settings.removal(None), |level| {
                    FormatChange::Foreground(Some(color_settings.color(level)))
                });
                rich.apply(&item.text, range.start..at, change);
            }
            if let Some(preserve) = preserve_typing {
                rich.set_preserved_typing(&item.text, range.start..at, preserve);
            }
            plain_caret = None;
            if ordinary_selection
                && !selection.text.contains('\n')
                && selection.text.encode_utf16().take(2).count() == 2
                && let Some(custom) = custom
            {
                (at, plain_caret) = edit_script_prefix(
                    rich,
                    &mut item.text,
                    start,
                    at,
                    &custom.details.style_delimiter,
                    format.all_caps(kind),
                );
            }
            let cursor = egui::text::CCursorRange::one(egui::text::CCursor::new(
                item.text[..at].chars().count(),
            ));
            undoer.add_undo(&(cursor, item.text.clone()));
            state.set_undoer(undoer);
            state.cursor.set_char_range(Some(cursor));
            state.store(ui.ctx(), id);
            let mut result =
                ScriptEditState::capture(&item.text, item.rich_text.as_ref(), script, plain_caret);
            result.cursor = Some(cursor);
            self.remember_text_edit(id, previous, result);
            text_edited = true;
            changed = true;
        }
        let replacement = (focused && ordinary_selection && !text_edited && !timestamp_edit)
            .then(|| custom.and_then(|_| take_plain_replacement(ui)))
            .flatten();
        if let Some((custom, replacement)) = custom.zip(replacement) {
            let previous =
                ScriptEditState::capture(&item.text, item.rich_text.as_ref(), script, plain_caret);
            // Keep the replacement and capitalization in one text undo step.
            let mut state = state.clone();
            let mut undoer = state.undoer();
            undoer.add_undo(&(caret, item.text.clone()));
            let rich = item.rich_text.get_or_insert_with(Default::default);
            item.text.replace_range(range.clone(), &replacement);
            let mut at = range.start + replacement.len();
            rich.reconcile_typing(
                &previous.text,
                &item.text,
                revision,
                color_settings,
                Some(range.clone()),
            );
            if let Some(preserve) = preserve_typing {
                rich.set_preserved_typing(&item.text, range.start..at, preserve);
            }
            (at, plain_caret) = edit_script_prefix(
                rich,
                &mut item.text,
                start,
                at,
                &custom.details.style_delimiter,
                format.all_caps(kind),
            );
            let cursor = egui::text::CCursorRange::one(egui::text::CCursor::new(
                item.text[..at].chars().count(),
            ));
            undoer.add_undo(&(cursor, item.text.clone()));
            state.set_undoer(undoer);
            state.cursor.set_char_range(Some(cursor));
            state.store(ui.ctx(), id);
            self.remember_text_edit(
                id,
                previous,
                ScriptEditState::capture(&item.text, item.rich_text.as_ref(), script, plain_caret),
            );
            text_edited = true;
            changed = true;
        }
        let typed = focused && ui.input(|input| input.events.iter().any(is_typed_text));
        if typed && format.all_caps(kind) {
            let delimiter = format
                .custom_element(kind)
                .map_or("", |custom| custom.details.style_delimiter.as_str());
            let mut prefix = (!delimiter.is_empty()).then(|| {
                item.text
                    .get(start..range.start)
                    .unwrap_or_default()
                    .to_owned()
            });
            ui.input_mut(|input| {
                for event in &mut input.events {
                    if let egui::Event::Text(text)
                    | egui::Event::Ime(egui::ImeEvent::Commit(text)) = event
                    {
                        if let Some(prefix) = &mut prefix {
                            let offset = prefix.len();
                            prefix.push_str(text);
                            let search_from = if start == 0
                                && offset >= delimiter.len()
                                && prefix.starts_with(delimiter)
                            {
                                delimiter.len()
                            } else {
                                0
                            };
                            let cap_end = prefix[search_from..]
                                .find(delimiter)
                                .map_or(text.len(), |at| (search_from + at).saturating_sub(offset));
                            if cap_end != 0 {
                                text.replace_range(..cap_end, &text[..cap_end].to_uppercase());
                            }
                        } else {
                            *text = text.to_uppercase();
                        }
                    }
                }
            });
        }
        let candidates = script.character_completions(&item.text, paragraph);
        let mut completion = None;
        if !candidates.is_empty() {
            toolbar.show(ui, |ui| ui.horizontal_wrapped(|ui| {
                for candidate in candidates {
                    if ui.button(candidate).clicked() {
                        completion = Some(candidate.to_owned());
                    }
                }
            }));
        }
        if let Some(completion) = completion {
            refocus = true;
            let start = item
                .text
                .split_inclusive('\n')
                .take(paragraph)
                .map(str::len)
                .sum::<usize>();
            let end = start
                + item.text[start..]
                    .split('\n')
                    .next()
                    .unwrap_or_default()
                    .len();
            if item.text[start..end] != completion {
                if let Some(rich) = &mut item.rich_text {
                    rich.reconcile_edit(&item.text, start..end, &completion);
                }
                item.text.replace_range(start..end, &completion);
                text_edited = true;
                changed = true;
            }
            store_caret(
                ui,
                id,
                state.clone(),
                item.text[..start + completion.len()].chars().count(),
            );
        }
        let before = item.text.clone();
        let edit_selection = super::rich_view::cursor_bytes(ui.ctx(), id, &item.text);
        let empty_line_role = edit_selection
            .as_ref()
            .filter(|selection| selection.is_empty())
            .and_then(|selection| {
                let at = selection.start;
                let previous = at == 0 || before.as_bytes()[at - 1] == b'\n';
                let next = before.as_bytes().get(at).is_none_or(|byte| *byte == b'\n');
                let row = before[..at].bytes().filter(|byte| *byte == b'\n').count();
                (previous && next && !script.transcript()).then(|| script.kind(row))
            })
            .filter(|kind| format.custom_element(*kind).is_some());
        let typing_style = empty_line_role
            .or_else(|| {
                (typed
                    && !script.transcript()
                    && edit_selection
                        .as_ref()
                        .is_some_and(|range| range.is_empty()))
                .then_some(kind)
                .filter(|kind| {
                    format
                        .custom_element(*kind)
                        .is_some_and(|custom| !custom.details.style_delimiter.is_empty())
                })
            })
            .and_then(|kind| format.custom_element(kind));
        let typing_foreground =
            (typed && revision.is_none() && !script.transcript() && format.has_custom_foreground())
                .then(|| {
                    let (row, role) = ui
                        .ctx()
                        .data_mut(|data| data.get_temp::<(usize, Element)>(typing_role_id))?;
                    let caret = edit_selection.as_ref()?.start;
                    let start = before[..caret].rfind('\n').map_or(0, |at| at + 1);
                    let actual_row = before[..start]
                        .bytes()
                        .filter(|byte| *byte == b'\n')
                        .count();
                    (row == actual_row
                        && role
                            == script.formatted_kind(row, start, item.rich_text.as_ref(), format))
                    .then(|| {
                        FormatChange::Foreground(
                            format
                                .custom_element(role)
                                .and_then(|custom| custom.details.foreground),
                        )
                    })
                })
                .flatten();
        let history_action = focused.then(|| text_edit_history_action(ui)).flatten();
        let delimiter_backspace = custom.and_then(|custom| {
            let marker = &custom.details.style_delimiter;
            (focused
                && ui.is_enabled()
                && !text_edited
                && range.is_empty()
                && primary > start
                && ui.input(|input| input.key_pressed(Key::Backspace)))
            .then(|| {
                let removed = item.text[..primary].char_indices().next_back()?.0..primary;
                before[start..]
                    .split('\n')
                    .next()
                    .unwrap_or_default()
                    .match_indices(marker)
                    .any(|(offset, _)| {
                        start + offset < removed.end
                            && removed.start < start + offset + marker.len()
                    })
                    .then_some(removed)
            })
            .flatten()
        });
        let previous = (delimiter_backspace.is_some() || cut.is_some()).then(|| {
            let mut previous =
                ScriptEditState::capture(&before, item.rich_text.as_ref(), script, plain_caret);
            previous.cursor = Some(caret);
            previous
        });
        if previous.is_some() {
            let mut state = state.clone();
            let mut undoer = state.undoer();
            undoer.add_undo(&(caret, before.clone()));
            state.set_undoer(undoer);
            state.store(ui.ctx(), id);
        }
        let insertion_style =
            |rich: &mut RichText, text: &str, inserted: Range<usize>, script: &ScriptDocument| {
                if inserted.is_empty() {
                    return;
                }
                if !script.transcript() {
                    let mut start = text[..inserted.start].rfind('\n').map_or(0, |at| at + 1);
                    let row = text[..start].bytes().filter(|byte| *byte == b'\n').count();
                    for (offset, line) in text[start..inserted.end].split('\n').enumerate() {
                        if !line.is_empty() && rich.paragraph_style_at(start).is_none() {
                            let style = format.paragraph_format(script.kind(row + offset));
                            if !style.keep_with_next.is_off() {
                                rich.apply_paragraph_style(start, style);
                            }
                        }
                        start += line.len() + 1;
                    }
                }
                if let Some(custom) = typing_style {
                    apply_typing_style(rich, text, inserted.clone(), custom, typed);
                }
                if typed && plain_caret == Some(inserted.start) {
                    clear_emphasis(rich, text, inserted.clone());
                }
                if let Some(change) = typing_foreground {
                    rich.apply(text, inserted.clone(), change);
                }
                if let Some(preserve) = preserve_typing {
                    rich.set_preserved_typing(text, inserted, preserve);
                }
            };
        let enter = ui.memory(|memory| memory.has_focus(id))
            && ui.input(|input| input.key_pressed(Key::Enter));
        let mut content = |ui: &mut Ui, canvas: Option<&Canvas<'_>>, viewport| {
            let page_state = canvas.map(|canvas| {
                let background = ui.painter().add(egui::Shape::Noop);
                (background, canvas.prepare(ui, id, &item.text))
            });
            let mut inline_tables = super::rich_view::inline_tables::InlineTables::default();
            let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, wrap| {
                let text = buffer.as_str();
                let mut corrected;
                let script = if text == before {
                    &*script
                } else {
                    corrected = script.clone();
                    corrected.reconcile(&before, text, enter, format);
                    &corrected
                };
                let width =
                    canvas.map_or(wrap / scale, |canvas| canvas.text_width() / canvas.scale());
                let adjusted;
                let rich = if text == before {
                    item.rich_text.as_ref()
                } else {
                    let mut rich = item.rich_text.clone().unwrap_or_default();
                    let inserted = rich.reconcile_typing(
                        &before,
                        text,
                        revision,
                        color_settings,
                        edit_selection.clone(),
                    );
                    if let Some(inserted) = inserted {
                        insertion_style(&mut rich, text, inserted, script);
                    }
                    adjusted = Some(rich);
                    adjusted.as_ref()
                };
                let mut job = script_layout(ui, text, script, format, rich, width);
                crate::search_highlights::paint(ui, id, &mut job);
                let galley = if let Some(canvas) = canvas {
                    canvas.layout_job(ui, job)
                } else {
                    crate::editor_zoom::scale_job(&mut job, scale);
                    job.wrap.max_width = wrap;
                    ui.fonts_mut(|fonts| fonts.layout_job(job))
                };
                inline_tables.layout(ui, galley, text, rich, canvas, false)
            };
            let input = scroll.before(ui, id);
            let mut output = crate::smart_typography::edit(
                ui,
                id,
                &mut item.text,
                self.substitutions,
                timestamp_edit,
                |ui, text| {
                    let mut editor = TextEdit::multiline(text)
                        .id(id)
                        .clipboard_cut(cut.as_ref().map(|(range, copied)| {
                            crate::smart_clipboard::cut_range(&before, range.clone(), *copied)
                        }))
                        .clipboard_undo(true)
                        .lock_focus(true)
                        .desired_rows(if continuous { 1 } else { 16 })
                        .desired_width(f32::INFINITY)
                        .layouter(&mut layouter);
                    if canvas.is_some() {
                        editor = editor.frame(egui::Frame::NONE).margin(egui::Margin::ZERO);
                    }
                    super::rich_view::with_revision_caret(
                        ui,
                        revision.map(|level| color_settings.color(level)),
                        |ui| editor.show(ui),
                    )
                },
            );
            if text_edited {
                output.response.mark_changed();
            }
            if let (Some(canvas), Some((background, selection))) = (canvas, page_state) {
                canvas.finish(ui, id, &mut output, background, selection);
            }
            super::rich_view::paint_preserved_formatting(
                ui,
                &item.text,
                item.rich_text.as_ref().filter(|_| before == item.text),
                &output,
                self.hide_markup,
            );
            if matches!(view, BodyView::Continuous(..)) {
                crate::scrivenings::remember_body_layout(ui, id, &output);
            }
            scroll.after(ui, viewport, input, &output);
            crate::find_view::scroll_to_match(ui, &output);
            if let Some(rich) = item.rich_text.as_ref() {
                inline_tables.show_read_only(ui, rich, &item.text, id, output.galley_pos);
                super::rich_view::read_only_tables_with_filter(ui, rich, &item.text, id, |table| {
                    !inline_tables.contains(table)
                });
            }
        };
        match view {
            BodyView::Pages(pages) => {
                crate::page_view::draw(ui, id, pages, |ui, canvas| content(ui, Some(canvas), None));
            }
            BodyView::Continuous(_, tracking) => {
                content(ui, None, tracking.map(|(_, viewport)| viewport));
            }
            BodyView::Pane { .. } => {
                crate::typewriter::show(ui, ("script editor", id), |ui, viewport| {
                    content(ui, None, Some(viewport));
                });
            }
        }
        if refocus {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        let restored_cursor =
            TextEdit::load_state(ui.ctx(), id).and_then(|state| state.cursor.char_range());
        let restored = history_action.and_then(|redo| {
            self.text_edit_history
                .get(&id)?
                .iter()
                .rev()
                .find_map(|(old, new)| {
                    let (from, to) = if redo { (old, new) } else { (new, old) };
                    (from.text == before
                        && to.text == item.text
                        && if from.screenplay_cursor.is_some() {
                            restored_cursor == to.screenplay_cursor
                                && from.rich == item.rich_text
                                && from.script == *script
                        } else {
                            before != item.text
                                || (from.rich == item.rich_text
                                    && from.cursor == Some(caret)
                                    && to.cursor == restored_cursor
                                    && to.cursor != from.cursor)
                        })
                    .then_some(to)
                })
        });
        if let Some(restored) = restored {
            changed = true;
            item.rich_text = restored.rich.clone();
            *script = restored.script.clone();
            plain_caret = restored.plain_caret;
            ui.ctx()
                .data_mut(|data| data.remove::<(usize, Element)>(typing_role_id));
        } else if before != item.text {
            changed = true;
            script.reconcile(&before, &item.text, enter, format);
            if revision.is_some()
                || item.rich_text.is_some()
                || preserve_typing == Some(true)
                || typing_style.is_some()
                || typing_foreground.is_some()
                || format
                    .ordered_elements()
                    .iter()
                    .any(|kind| !format.paragraph_format(*kind).keep_with_next.is_off())
            {
                let rich = item.rich_text.get_or_insert_with(Default::default);
                let inserted = rich.reconcile_typing(
                    &before,
                    &item.text,
                    revision,
                    color_settings,
                    cut.as_ref()
                        .map(|(range, _)| range.clone())
                        .or(delimiter_backspace.clone())
                        .filter(|removed| {
                            before.len() - removed.len() == item.text.len()
                                && item.text.get(..removed.start) == Some(&before[..removed.start])
                                && item.text.get(removed.start..) == Some(&before[removed.end..])
                        })
                        .or(edit_selection),
                );
                if let Some(inserted) = inserted {
                    insertion_style(rich, &item.text, inserted.clone(), script);
                    plain_caret =
                        (typed && plain_caret == Some(inserted.start) && !inserted.is_empty())
                            .then_some(inserted.end);
                }
            }
            if let Some(previous) = previous
                && let Some(mut state) = TextEdit::load_state(ui.ctx(), id)
                && let Some(cursor) = state.cursor.char_range()
            {
                let mut undoer = state.undoer();
                undoer.add_undo(&(cursor, item.text.clone()));
                state.set_undoer(undoer);
                state.store(ui.ctx(), id);
                self.remember_text_edit(
                    id,
                    previous,
                    ScriptEditState::capture(
                        &item.text,
                        item.rich_text.as_ref(),
                        script,
                        plain_caret,
                    ),
                );
            }
        }
        if let Some(at) = plain_caret {
            self.plain_caret.insert(id, at);
        }
        changed
    }

    #[expect(clippy::too_many_arguments)]
    fn copy_selection(
        &self,
        ui: &Ui,
        id: Id,
        text: &str,
        rich: Option<&RichText>,
        script: &ScriptDocument,
        format: &ScriptFormat,
        range: Range<usize>,
    ) -> Option<(Range<usize>, bool)> {
        let selected = text.get(range.clone()).filter(|text| !text.is_empty())?;
        let (index, cut) = crate::smart_clipboard::copy_event(ui)?;
        let mut authored = rich.cloned().unwrap_or_default();
        if !script.transcript() {
            let mut at = paragraph_start(text, range.start);
            let first = text[..at].bytes().filter(|&byte| byte == b'\n').count();
            for (row, line) in text[at..range.end].split('\n').enumerate() {
                if authored.paragraph_style_at(at).is_none() {
                    let role = script.formatted_kind(first + row, at, rich, format);
                    authored.apply_paragraph_style(at, format.paragraph_format(role));
                }
                at += line.len() + 1;
            }
        }
        let selection = ManuscriptSelection {
            word_selection: crate::smart_clipboard::word_selection(ui, id),
            text: selected.to_owned(),
            rich: authored.clipboard_selection(text, range.clone()),
            styles: self.clipboard_styles.clone(),
        };
        let copied = rich_clipboard::copy_manuscript(&selection);
        if cut {
            Some((crate::smart_clipboard::deletion(ui, text, range), copied))
        } else {
            if copied {
                ui.input_mut(|input| {
                    input.events.remove(index);
                });
            }
            None
        }
    }

    fn remember_text_edit(&mut self, id: Id, before: ScriptEditState, after: ScriptEditState) {
        let history = self.text_edit_history.entry(id).or_default();
        if history.len() >= egui::util::undoer::Settings::default().max_undos {
            history.remove(0);
        }
        history.push((before, after));
    }
}

fn paragraph_start(text: &str, at: usize) -> usize {
    text.as_bytes()[..at]
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |at| at + 1)
}

fn available_destination(format: &ScriptFormat, role: Element) -> Element {
    if matches!(role, Element::Custom(_)) && format.custom_element(role).is_none() {
        Element::GeneralText
    } else {
        role
    }
}

fn parenthesis_edges(line: &str, start: usize, enabled: bool) -> Vec<(Range<usize>, &'static str)> {
    let end = start + line.len();
    if line.is_empty() {
        return if enabled {
            vec![(start..start, "()")]
        } else {
            Vec::new()
        };
    }
    let opens = line.starts_with('(');
    let closes = line.ends_with(')');
    let mut edits = Vec::new();
    if enabled {
        if !closes {
            edits.push((end..end, ")"));
        }
        if !opens {
            edits.push((start..start, "("));
        }
    } else {
        if closes && (opens || !line.contains('(')) {
            edits.push((end - 1..end, ""));
        }
        if opens && (closes || !line.contains(')')) {
            edits.push((start..start + 1, ""));
        }
    }
    edits
}

fn replace_script_text(
    body: &mut String,
    rich: &mut Option<RichText>,
    script: &mut ScriptDocument,
    range: Range<usize>,
    replacement: &str,
    next: Element,
) {
    if let Some(rich) = rich {
        rich.reconcile_edit(body, range.clone(), replacement);
    }
    script.replace_at(body, range.clone(), replacement, next);
    body.replace_range(range, replacement);
}

fn take_paste_event(ui: &Ui) -> Option<(bool, String)> {
    ui.input_mut(|input| {
        let index = input
            .events
            .iter()
            .position(|event| matches!(event, egui::Event::Paste(_)))?;
        let egui::Event::Paste(text) = input.events.remove(index) else {
            unreachable!();
        };
        let modifiers = input.modifiers;
        Some((modifiers.mac_cmd && modifiers.alt && modifiers.shift, text))
    })
}

#[cfg(test)]
type ClipboardReader =
    std::sync::Arc<dyn Fn(bool, &str) -> Option<ManuscriptSelection> + Send + Sync>;

fn read_script_clipboard(
    _ui: &Ui,
    match_style: bool,
    fallback: &str,
) -> Option<(ManuscriptSelection, bool)> {
    #[cfg(test)]
    if let Some(read) = _ui.data_mut(|data| {
        let id = Id::new("script clipboard test");
        let read = data.get_temp::<ClipboardReader>(id);
        data.remove::<ClipboardReader>(id);
        read
    }) {
        return read(match_style, fallback).map(|selection| (selection, match_style));
    }
    rich_clipboard::read_manuscript(match_style, fallback).map(|selection| (selection, match_style))
}

fn take_plain_replacement(ui: &mut Ui) -> Option<String> {
    ui.input_mut(|input| {
        let index = input.events.iter().position(|event| {
            let egui::Event::Text(text) = event else {
                return false;
            };
            !text.contains(['\n', '\r']) && text.encode_utf16().take(2).count() == 2
        })?;
        match input.events.remove(index) {
            egui::Event::Text(text) => Some(text),
            _ => unreachable!(),
        }
    })
}

fn text_edit_history_action(ui: &Ui) -> Option<bool> {
    ui.input(|input| {
        input.events.iter().find_map(|event| {
            let egui::Event::Key {
                key,
                modifiers,
                pressed: true,
                ..
            } = event
            else {
                return None;
            };
            match key {
                Key::Y if modifiers.matches_logically(Modifiers::COMMAND) => Some(true),
                Key::Z if modifiers.matches_logically(Modifiers::COMMAND | Modifiers::SHIFT) => {
                    Some(true)
                }
                Key::Z if modifiers.matches_logically(Modifiers::COMMAND) => Some(false),
                _ => None,
            }
        })
    })
}

fn clear_emphasis(rich: &mut RichText, text: &str, range: Range<usize>) {
    for change in [
        FormatChange::Bold(false),
        FormatChange::Italic(false),
        FormatChange::Underline(false),
    ] {
        rich.apply(text, range.clone(), change);
    }
}

fn edit_script_prefix(
    rich: &mut RichText,
    text: &mut String,
    start: usize,
    mut at: usize,
    delimiter: &str,
    all_caps: bool,
) -> (usize, Option<usize>) {
    let plain = text[start..at].ends_with(delimiter);
    if plain {
        clear_emphasis(rich, text, at - delimiter.len()..at);
    }
    if all_caps {
        at = capitalize_prefix(rich, text, start, at, delimiter);
    }
    (at, plain.then_some(at))
}

fn capitalize_prefix(
    rich: &mut RichText,
    text: &mut String,
    start: usize,
    mut caret: usize,
    delimiter: &str,
) -> usize {
    let line = text[start..].split('\n').next().unwrap_or_default();
    let end = start + line.find(delimiter).unwrap_or(line.len());
    let changes: Vec<_> = text[start..end]
        .char_indices()
        .filter_map(|(offset, ch)| {
            let upper = ch.to_uppercase().collect::<String>();
            let at = start + offset;
            let range = at..at + ch.len_utf8();
            (upper != text[range.clone()]).then_some((range, upper))
        })
        .collect();
    for (range, upper) in changes.into_iter().rev() {
        if range.end <= caret {
            caret = caret - range.len() + upper.len();
        }
        rich.reconcile_edit(text, range.clone(), &upper);
        text.replace_range(range, &upper);
    }
    caret
}

fn byte_at(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(byte, _)| byte)
}

fn store_caret(ui: &Ui, id: Id, mut state: egui::text_edit::TextEditState, index: usize) {
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(index),
        )));
    state.store(ui.ctx(), id);
}

fn apply_element_style(
    rich: &mut Option<RichText>,
    text: &str,
    start: usize,
    kind: Element,
    format: &ScriptFormat,
) {
    let rich = rich.get_or_insert_with(RichText::default);
    let end = start + text[start..].split('\n').next().unwrap_or_default().len();
    let mut paragraph = format.paragraph_format(kind);
    if let Some(authored) = rich.paragraph_style_at(start) {
        if start < end && authored.writing_direction != WritingDirection::Natural {
            paragraph.writing_direction = authored.writing_direction;
        }
        let retains_indents = rich.preserved_ranges().iter().any(|range| {
            range.start <= end && start < range.end
        });
        let has_list = rich.list_prefixes().iter().any(|prefix| prefix.range.start == start);
        let has_table = rich.tables().iter().any(|table| table.anchor() == Some(start));
        if retains_indents || has_list || has_table {
            paragraph.left_inset_twips = authored.left_inset_twips;
            paragraph.first_line_offset_twips = authored.first_line_offset_twips;
            paragraph.tail_indent_twips = authored.tail_indent_twips;
            paragraph.left_tab_stop_twips = authored.left_tab_stop_twips;
            paragraph.repeated_tab_stop_twips = authored.repeated_tab_stop_twips;
            paragraph.tab_stops = authored.tab_stops;
        }
    }
    rich.apply_paragraph_style(start, paragraph);
    if let Some(custom) = format.custom_element(kind) {
        let delimiter = &custom.details.style_delimiter;
        if !delimiter.is_empty()
            && let Some(offset) = text[start..end].find(delimiter)
        {
            let boundary = start + offset;
            let suffix = boundary + delimiter.len();
            apply_custom_characters(rich, text, start..boundary, custom, DelimiterRun::Prefix);
            apply_custom_characters(rich, text, boundary..suffix, custom, DelimiterRun::Marker);
            apply_custom_characters(rich, text, suffix..end, custom, DelimiterRun::Suffix);
        } else {
            apply_custom_characters(rich, text, start..end, custom, DelimiterRun::Prefix);
        }
    } else {
        rich.apply(
            text,
            start..end,
            FormatChange::Italic(format.element(kind).italic),
        );
    }
}

fn is_typed_text(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Text(_) | egui::Event::Ime(egui::ImeEvent::Commit(_))
    )
}

#[derive(Clone, Copy)]
enum DelimiterRun {
    Prefix,
    Marker,
    Suffix,
}

fn apply_typing_style(
    rich: &mut RichText,
    text: &str,
    range: std::ops::Range<usize>,
    custom: &CustomElement,
    typed: bool,
) {
    let delimiter = &custom.details.style_delimiter;
    if !typed || delimiter.is_empty() || text[range.clone()].contains('\n') {
        apply_custom_characters(rich, text, range, custom, DelimiterRun::Prefix);
        return;
    }
    let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let end = range.end
        + text[range.end..]
            .find('\n')
            .unwrap_or(text.len() - range.end);
    let mut cursor = start;
    let mut run = DelimiterRun::Prefix;
    for (offset, _) in text[start..end].match_indices(delimiter) {
        let marker = start + offset;
        let next = marker + delimiter.len();
        apply_custom_characters(
            rich,
            text,
            cursor.max(range.start)..marker.min(range.end),
            custom,
            run,
        );
        if range.start < next && marker < range.end {
            apply_custom_characters(rich, text, marker..next, custom, DelimiterRun::Marker);
        }
        cursor = next;
        run = DelimiterRun::Suffix;
    }
    apply_custom_characters(rich, text, cursor.max(range.start)..range.end, custom, run);
}

fn apply_custom_characters(
    rich: &mut RichText,
    text: &str,
    range: std::ops::Range<usize>,
    custom: &CustomElement,
    run: DelimiterRun,
) {
    if range.is_empty() {
        return;
    }
    let details = &custom.details;
    let prefix = matches!(run, DelimiterRun::Prefix);
    let italic = match run {
        DelimiterRun::Prefix => custom.rules.italic,
        DelimiterRun::Marker => false,
        DelimiterRun::Suffix => details.italics_after_delimiter,
    };
    for change in [
        FormatChange::Bold(prefix && details.bold),
        FormatChange::Italic(italic),
        FormatChange::Underline(prefix && details.underline),
        FormatChange::Strikethrough(prefix && details.strike),
    ] {
        rich.apply(text, range.clone(), change);
    }
    if details.font_family.is_some() || details.font_size_half_points.is_some() {
        let authored = rich
            .fonts()
            .iter()
            .find(|span| span.range.contains(&range.start))
            .map(|span| &span.format);
        rich.apply_font(
            text,
            range,
            FontFormat {
                family: details
                    .font_family
                    .clone()
                    .or_else(|| authored.map(|font| font.family.clone()))
                    .unwrap_or_else(|| "Helvetica".into()),
                half_points: details
                    .font_size_half_points
                    .or_else(|| authored.map(|font| font.half_points))
                    .unwrap_or(24),
            },
        );
    }
}

pub(super) fn consume_exact(ui: &Ui, modifiers: Modifiers, key: Key) -> bool {
    ui.input_mut(|input| {
        let events = input.events.len();
        input.events.retain(|event| {
            !matches!(event, egui::Event::Key { key: pressed, pressed: true, modifiers: actual, .. }
                if *pressed == key && actual.matches_exact(modifiers))
        });
        input.events.len() != events
    })
}

fn picker_elements(format: &ScriptFormat, transcript: bool) -> Vec<Element> {
    if transcript {
        Element::TRANSCRIPT.to_vec()
    } else {
        format
            .ordered_elements()
            .iter()
            .copied()
            .chain(Element::GENERAL)
            .collect()
    }
}

fn numbered_element(ui: &Ui, elements: &[Element]) -> Option<Element> {
    let keys = [
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
        Key::Num9,
    ];
    keys.into_iter().zip(elements).find_map(|(key, element)| {
        consume_exact(ui, Modifiers::COMMAND | Modifiers::ALT, key).then_some(*element)
    })
}

fn draw_picker(
    ui: &mut Ui,
    id: Id,
    kind: Element,
    elements: &[Element],
    open_picker: bool,
    format: &ScriptFormat,
) -> Option<Element> {
    let button = ui.button(format!("{} ▾", format.label(kind)));
    let popup_id = id.with("script element popup");
    let open = if open_picker {
        Some(egui::SetOpenCommand::Bool(true))
    } else {
        button.clicked().then_some(egui::SetOpenCommand::Toggle)
    };
    let popup = egui::Popup::menu(&button).id(popup_id).open_memory(open);
    let mut selected = None;
    popup.show(|ui| {
        selected = element_choices(ui, kind, elements, format);
        if selected.is_some() {
            ui.close();
        }
    });
    if selected.is_some() {
        egui::Popup::close_id(ui.ctx(), popup_id);
    }
    ui.menu_button("Change Element To", |ui| {
        if let Some(element) = element_choices(ui, kind, elements, format) {
            selected = Some(element);
            ui.close();
        }
    });
    ui.label("⇧⌘Y Picker · ⌥⌘1–9 Elements");
    selected
}

fn element_choices(
    ui: &mut Ui,
    kind: Element,
    elements: &[Element],
    format: &ScriptFormat,
) -> Option<Element> {
    elements.iter().enumerate().find_map(|(index, &element)| {
        let letter = format.shortcut(element).map(|letter| letter.to_string());
        let shortcut = letter.as_ref().is_some_and(|letter| {
            let Some(key) = Key::from_name(letter) else {
                return false;
            };
            if !consume_exact(ui, Modifiers::NONE, key) {
                return false;
            }
            ui.input_mut(|input| {
                input.events.retain(|event| {
                !matches!(event, egui::Event::Text(text) if text.eq_ignore_ascii_case(letter))
            })
            });
            true
        });
        let mut label = format.label(element).to_owned();
        if let Some(letter) = letter {
            label.push_str(&format!("    {letter}"));
        }
        if index < 9 {
            label.push_str(&format!("    ⌥⌘{}", index + 1));
        }
        let clicked = ui.selectable_label(element == kind, label).clicked();
        (clicked || shortcut).then_some(element)
    })
}

fn script_layout(
    ui: &Ui,
    body: &str,
    script: &ScriptDocument,
    format: &ScriptFormat,
    rich: Option<&RichText>,
    wrap: f32,
) -> egui::text::LayoutJob {
    let mut layout = super::rich_view::document_layout(ui, body, rich, wrap);
    let font = if !script.transcript() && format.ordered_elements().contains(&Element::Shot) {
        let screenplay = egui::FontFamily::Name(super::rich_view::SCREENPLAY_FAMILY.into());
        if ui.fonts(|fonts| fonts.families().contains(&screenplay)) {
            FontId::new(16.0, screenplay)
        } else {
            FontId::monospace(16.0)
        }
    } else {
        FontId::monospace(15.0)
    };
    if !format.is_custom() {
        for section in &mut layout.sections {
            section.format.font_id = font.clone();
        }
    }
    if let Some(rich) = rich {
        super::rich_view::layout_authored_fonts(ui, &mut layout, rich);
    }
    let styles = body
        .split_inclusive('\n')
        .enumerate()
        .scan(0, |start, (row, line)| {
            let at = *start;
            *start += line.len();
            let kind = script.formatted_kind(row, at, rich, format);
            let paragraphs = rich.and_then(|rich| rich.paragraph_style_at(at));
            Some((
                at,
                paragraphs.unwrap_or_else(|| format.paragraph_format(kind)),
                format.custom_element(kind).is_none() && format.element(kind).italic,
            ))
        });
    super::rich_view::layout_bidi(ui, &mut layout, rich);
    super::rich_view::layout_paragraphs(ui, &mut layout, styles);
    layout
}

fn kind_picker_from(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    selection: &mut Element,
    elements: &[(Element, String)],
) {
    let label = elements
        .iter()
        .find(|(kind, _)| kind == selection)
        .map_or_else(|| selection.label(), |(_, label)| label);
    egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (kind, label) in elements {
                ui.selectable_value(selection, *kind, label);
            }
        });
}

pub(super) fn draw_format(ui: &mut Ui, script_format: &mut ScriptFormat) -> bool {
    let mut changed = false;
    let builtin = ScriptFormat::fallback_screenplay().clone();
    if ui
        .add_enabled(
            *script_format != builtin,
            egui::Button::new("Use Built-in Screenplay"),
        )
        .clicked()
    {
        *script_format = builtin;
        changed = true;
    }
    ui.heading(script_format.name());
    let elements: Vec<_> = script_format
        .ordered_elements()
        .iter()
        .map(|&element| (element, script_format.label(element).to_owned()))
        .collect();
    for (index, (element, label)) in elements.iter().enumerate() {
        let element = *element;
        let mut keep = script_format
            .custom_element(element)
            .map(|role| role.details.keep_with_next);
        let custom_geometry = script_format
            .custom_element(element)
            .map(|element| element.paragraph.clone());
        ui.horizontal(|ui| {
            ui.label(label);
            if ToolbarIcon::MoveUp.action(ui, "Move element up", index > 0)
                .clicked()
            {
                changed |= script_format.move_element(index, index - 1);
            }
            if ToolbarIcon::MoveDown.action(ui, "Move element down", index + 1 < elements.len())
                .clicked()
            {
                changed |= script_format.move_element(index, index + 1);
            }
        });
        use scribbler::scriptwriting::MarginNumbering;
        let mut numbering = script_format.margin_numbering(element);
        let original_numbering = numbering;
        let mut caps = script_format.all_caps(element);
        let mut parentheses = script_format.automatic_parentheses(element);
        let original_parentheses = parentheses;
        let format = script_format.element_mut(element);
        let original = format.clone();
        egui::CollapsingHeader::new(label)
            .id_salt(element)
            .show(ui, |ui| {
                egui::ComboBox::from_id_salt(("margin numbering", element))
                    .selected_text(match numbering {
                        MarginNumbering::Historical(_) => "Historical setting",
                        _ => numbering.label(),
                    })
                    .show_ui(ui, |ui| {
                        for choice in MarginNumbering::CHOICES {
                            ui.selectable_value(&mut numbering, choice, choice.label());
                        }
                    });
                ui.horizontal(|ui| {
                    if let Some(geometry) = custom_geometry.as_ref() {
                        ui.label(format!("Left indent · {} twips", geometry.left_inset_twips));
                    } else {
                        ui.label("Indent");
                        ui.add(egui::DragValue::new(&mut format.indent).range(0..=36));
                    }
                    ui.checkbox(&mut format.italic, "Italic");
                    if ui.checkbox(&mut caps, "All Caps").changed() {
                        format.all_caps = Some(caps);
                    }
                });
                if custom_geometry.is_none() {
                    ui.horizontal(|ui| {
                        ui.label("Spacing before and after (twips)");
                        ui.add(
                            egui::DragValue::new(&mut format.space_before_twips).range(0..=2880),
                        );
                        ui.add(egui::DragValue::new(&mut format.space_after_twips).range(0..=2880));
                    });
                }
                ui.horizontal(|ui| {
                    ui.label("Return");
                    kind_picker_from(ui, ("return", element), &mut format.enter, &elements);
                    ui.checkbox(&mut format.append_colon, "Append Colon");
                });
                ui.checkbox(&mut format.allow_tabs, "Allow Tabs");
                ui.checkbox(&mut parentheses, "Automatic Parentheses");
                ui.checkbox(
                    keep.as_mut().unwrap_or(&mut format.keep_with_next),
                    "Keep with Next Paragraph",
                );
                ui.collapsing("Completions", |ui| {
                    let completions = &mut format.completions;
                    ui.checkbox(
                        &mut completions.include_project,
                        "Include Project Completions",
                    );
                    ui.label("Local completions (one per line)");
                    let mut terms = completions.terms.join("\n");
                    if ui.text_edit_multiline(&mut terms).changed() {
                        completions.terms = terms.split('\n').map(str::to_owned).collect();
                    }
                    ui.horizontal(|ui| {
                        ui.label("Phrase delimiters");
                        ui.text_edit_singleline(&mut completions.delimiters);
                    });
                    ui.horizontal(|ui| {
                        ui.label("After accepting");
                        egui::ComboBox::from_id_salt(("completion action", element))
                            .selected_text(match completions.action {
                                CompletionAction::None => "None",
                                CompletionAction::Return => "Return",
                                CompletionAction::Tab => "Tab",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut completions.action,
                                    CompletionAction::None,
                                    "None",
                                );
                                ui.selectable_value(
                                    &mut completions.action,
                                    CompletionAction::Return,
                                    "Return",
                                );
                                ui.selectable_value(
                                    &mut completions.action,
                                    CompletionAction::Tab,
                                    "Tab",
                                );
                            });
                    });
                });

                ui.horizontal(|ui| {
                    ui.label("Tab on Empty Line");
                    let mut action = format.empty_tab_action();
                    let insert = ui.radio_value(&mut action, EmptyTabAction::Insert, "Insert");
                    let go_to = ui.radio_value(&mut action, EmptyTabAction::GoTo, "Go To");
                    if insert.clicked() || go_to.clicked() {
                        format.empty_tab_action = Some(action);
                    }
                    match action {
                        EmptyTabAction::Insert => {
                            if ui
                                .text_edit_singleline(&mut format.empty_tab_insert)
                                .changed()
                            {
                                format.empty_tab_action = Some(action);
                            }
                        }
                        EmptyTabAction::GoTo => {
                            kind_picker_from(ui, ("tab", element), &mut format.tab, &elements);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Tab After Text · Go To");
                    let mut target = format.tab_after_text.unwrap_or(format.tab);
                    let previous = target;
                    kind_picker_from(ui, ("populated tab", element), &mut target, &elements);
                    if target != previous {
                        format.tab_after_text = Some(target);
                    }
                    ui.label("Insert");
                    ui.text_edit_singleline(&mut format.populated_tab_insert);
                });
            });
        changed |= original != *format;
        if numbering != original_numbering {
            script_format.set_margin_numbering(element, numbering);
            changed = true;
        }
        if original_parentheses != parentheses {
            if let Some(role) = script_format.custom_element_mut(element) {
                role.details.parentheses = parentheses;
            } else {
                script_format.element_mut(element).parentheses = Some(parentheses);
            }
            changed = true;
        }
        if let Some(keep) = keep
            && let Some(role) = script_format.custom_element_mut(element)
        {
            changed |= role.details.keep_with_next != keep;
            role.details.keep_with_next = keep;
        }
    }
    ui.collapsing("Transcript Tab actions", |ui| {
        ui.label(
            "Use <$mediaPlaybackTime> for playback time or <$mediaPlaybackTime:HH:mm:ss> for a specific format.",
        );
        ui.label("{time} and {time:HH:mm:ss} also work.");
        ui.label("Empty Time & Text line");
        changed |= ui
            .text_edit_singleline(&mut script_format.transcript_tabs.empty_time_line)
            .changed();
        ui.label("After a speaker name");
        changed |= ui
            .text_edit_singleline(&mut script_format.transcript_tabs.after_speaker)
            .changed();
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain_pane() -> BodyView<'static> {
        BodyView::Pane {
            secondary: false,
            scroll: Default::default(),
            line_numbers: Default::default(),
        }
    }

    struct Editor {
        ctx: egui::Context,
        item: Item,
        view: ScriptView,
        format: ScriptFormat,
    }

    impl Editor {
        fn new(body: &str, kind: Element) -> Self {
            let mut item = Item::new("Script", scribbler::project::Kind::Text);
            item.text = body.into();
            let mut document = ScriptDocument::from_body(body);
            document.set_kind(0, kind, body);
            item.script = Some(document);
            let mut editor = Self {
                ctx: egui::Context::default(),
                item,
                view: ScriptView::default(),
                format: ScriptFormat::default(),
            };
            let _ = editor.run(Vec::new());
            editor.move_caret(body.chars().count());
            editor
        }

        fn run(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            self.ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    self.view.draw(
                        ui,
                        &mut self.item,
                        &self.format,
                        false,
                        plain_pane(),
                        |_, _| {},
                    );
                },
            )
        }

        fn id(&self) -> Id {
            Id::new(("body", self.item.id, false))
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) -> egui::FullOutput {
            self.run(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }])
        }

        fn move_caret(&self, index: usize) {
            let mut state = TextEdit::load_state(&self.ctx, self.id()).unwrap();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(index),
                )));
            state.store(&self.ctx, self.id());
            self.ctx
                .memory_mut(|memory| memory.request_focus(self.id()));
        }

        fn caret(&self) -> usize {
            TextEdit::load_state(&self.ctx, self.id())
                .unwrap()
                .cursor
                .char_range()
                .unwrap()
                .primary
                .index
        }

        fn kind(&self, row: usize) -> Element {
            self.item.script.as_ref().unwrap().kind(row)
        }

        fn click(&mut self, label: &str) {
            let pos = self
                .run(Vec::new())
                .shapes
                .into_iter()
                .find_map(|shape| match shape.shape {
                    egui::Shape::Text(text) if text.galley.text().trim() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label}"));
            self.run(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.run(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
        }
    }

    const SAP_CUE: Element = Element::Custom(1);
    const SAP_ASIDE: Element = Element::Custom(2);
    const SAP_BODY: Element = Element::Custom(3);

    fn parentheses_editor(text: &str, role: Element) -> Editor {
        use scribbler::{rich_text::ParagraphFormat, scriptwriting::ElementFormat};

        let mut editor = Editor::new(text, role);
        editor.format = ScriptFormat::custom(
            "Test script".into(),
            [
                (1, "Cue", SAP_ASIDE, SAP_CUE, SAP_ASIDE),
                (2, "Aside", SAP_BODY, SAP_BODY, SAP_BODY),
                (3, "Body", SAP_BODY, SAP_ASIDE, SAP_BODY),
            ]
            .into_iter()
            .map(|(id, label, enter, tab, populated)| {
                let mut rules = ElementFormat::new(0, false, enter, tab);
                rules.tab_after_text = Some(populated);
                CustomElement {
                    id,
                    label: label.into(),
                    shortcut: None,
                    rules,
                    paragraph: ParagraphFormat {
                        left_inset_twips: i32::try_from(id).unwrap() * 240,
                        ..Default::default()
                    },
                    details: scribbler::scriptwriting::CustomElementDetails {
                        parentheses: id == 2,
                        ..Default::default()
                    },
                }
            })
            .collect(),
        )
        .unwrap();
        editor
    }

    fn apply_sap_role(editor: &mut Editor, key: Key) {
        editor.key(key, Modifiers::ALT | Modifiers::COMMAND);
    }

    fn assert_script_line(editor: &Editor, text: &str, caret: usize, row: usize, role: Element) {
        assert_eq!(
            (editor.item.text.as_str(), editor.caret(), editor.kind(row)),
            (text, caret, role)
        );
    }

    #[test]
    fn sap_t01_empty_destinations_and_whitespace() {
        for (text, role, key, expected) in [
            ("", SAP_BODY, Key::Num2, "()"),
            ("cue\n", SAP_BODY, Key::Num2, "cue\n()"),
            ("cue", SAP_CUE, Key::Enter, "cue\n()"),
            ("cue", SAP_CUE, Key::Tab, "cue\n()"),
            ("", SAP_BODY, Key::Tab, "()"),
        ] {
            let mut editor = parentheses_editor(text, role);
            if key == Key::Num2 {
                apply_sap_role(&mut editor, key);
            } else {
                editor.key(key, Modifiers::NONE);
            }
            let row = expected.bytes().filter(|&c| c == b'\n').count();
            assert_script_line(&editor, expected, expected.len() - 1, row, SAP_ASIDE);
            editor.run(vec![egui::Event::Text("quiet".into())]);
            assert_script_line(
                &editor,
                &expected.replace("()", "(quiet)"),
                expected.len() + 4,
                row,
                SAP_ASIDE,
            );
        }
        let mut editor = parentheses_editor("  ", SAP_BODY);
        apply_sap_role(&mut editor, Key::Num2);
        assert_script_line(&editor, "(  )", 3, 0, SAP_ASIDE);

        let mut builtin = Editor::new("", Element::Dialogue);
        builtin.key(Key::Tab, Modifiers::NONE);
        assert_script_line(&builtin, "()", 1, 0, Element::Parenthetical);
        builtin.run(vec![egui::Event::Text("quiet".into())]);
        assert_script_line(&builtin, "(quiet)", 6, 0, Element::Parenthetical);
    }

    #[test]
    fn sap_t02_literal_edges_multi_paragraph_selection_and_history() {
        for input in ["quiet", "(quiet", "quiet)", "(quiet)"] {
            let mut editor = parentheses_editor(input, SAP_BODY);
            apply_sap_role(&mut editor, Key::Num2);
            assert_eq!(editor.item.text, "(quiet)");
            apply_sap_role(&mut editor, Key::Num2);
            assert_eq!(editor.item.text, "(quiet)");
        }
        for (input, output) in [
            ("((quiet))", "(quiet)"),
            ("(quiet) later", "(quiet) later"),
            ("earlier (quiet)", "earlier (quiet)"),
            ("(quiet", "quiet"),
            ("quiet)", "quiet"),
            ("(quiet) ", "(quiet) "),
            ("(", ""),
            (")", ""),
        ] {
            let mut editor = parentheses_editor(input, SAP_ASIDE);
            apply_sap_role(&mut editor, Key::Num3);
            assert_eq!(editor.item.text, output);
            assert_eq!(editor.kind(0), SAP_BODY);
        }

        let mut editor = parentheses_editor("quiet\ncafé", SAP_CUE);
        let mut state = TextEdit::load_state(&editor.ctx, editor.id()).unwrap();
        let selection = egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(10),
        );
        state.cursor.set_char_range(Some(selection));
        state.store(&editor.ctx, editor.id());
        apply_sap_role(&mut editor, Key::Num2);
        assert_eq!(editor.item.text, "(quiet)\n(café)");
        assert_eq!((editor.kind(0), editor.kind(1)), (SAP_ASIDE, SAP_ASIDE));
        editor.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(editor.item.text, "quiet\ncafé");
        assert_eq!(editor.kind(0), SAP_CUE);
        let restored = TextEdit::load_state(&editor.ctx, editor.id())
            .unwrap()
            .cursor
            .char_range()
            .unwrap();
        assert_eq!(
            restored.as_sorted_char_range(),
            selection.as_sorted_char_range()
        );
        editor.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(editor.item.text, "(quiet)\n(café)");
        assert_eq!((editor.kind(0), editor.kind(1)), (SAP_ASIDE, SAP_ASIDE));
    }

    #[test]
    fn sap_t03_return_boundaries_and_colon_precedence() {
        for (input, caret, output, next_caret) in [
            ("(quiet)", 6, "(quiet)\n", 8),
            ("(quiet)", 7, "(quiet)\n", 8),
            ("(quiet", 6, "(quiet)\n", 8),
            ("quiet)", 5, "(quiet)\n", 8),
            ("(quiet)", 3, "(qu)\niet)", 5),
        ] {
            let mut editor = parentheses_editor(input, SAP_ASIDE);
            editor.move_caret(caret);
            editor.key(Key::Enter, Modifiers::NONE);
            assert_script_line(&editor, output, next_caret, 1, SAP_BODY);
            editor.key(Key::Z, Modifiers::COMMAND);
            assert_script_line(&editor, input, caret, 0, SAP_ASIDE);
            editor.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
            assert_script_line(&editor, output, next_caret, 1, SAP_BODY);
        }
        let mut body = parentheses_editor("quiet", SAP_BODY);
        body.move_caret(2);
        body.key(Key::Enter, Modifiers::NONE);
        assert_script_line(&body, "qu\niet", 3, 1, SAP_BODY);

        let mut colon = parentheses_editor("(quiet", SAP_ASIDE);
        colon.format.element_mut(SAP_ASIDE).append_colon = true;
        colon.key(Key::Enter, Modifiers::NONE);
        assert_script_line(&colon, "(quiet:\n", 8, 1, SAP_BODY);
    }

    #[test]
    fn sap_t04_tab_skeleton_destinations_and_marker_precedence() {
        for (input, caret) in [("()", 1), ("(", 1), (")", 0)] {
            for use_marker in [false, true] {
                let mut editor = parentheses_editor(input, SAP_ASIDE);
                editor.move_caret(caret);
                if use_marker {
                    editor.format.element_mut(SAP_ASIDE).empty_tab_insert = "[empty]".into();
                }
                editor.key(Key::Tab, Modifiers::NONE);
                assert_script_line(&editor, "", 0, 0, SAP_BODY);
            }
        }
        for input in ["( )", "(quiet)"] {
            let mut editor = parentheses_editor(input, SAP_ASIDE);
            editor.key(Key::Tab, Modifiers::NONE);
            assert_script_line(&editor, &format!("{input}\n"), input.len() + 1, 1, SAP_BODY);
        }
        for (target, caret, marker, expected, next_caret, row) in [
            (SAP_ASIDE, 2, "", "qu\n()\niet", 4, 1),
            (SAP_ASIDE, 5, "", "quiet\n()", 7, 1),
            (SAP_BODY, 2, "", "qu\niet", 3, 1),
            (SAP_BODY, 5, "", "quiet\n", 6, 1),
            (SAP_ASIDE, 2, "[tab]", "qu[tab]iet", 7, 0),
        ] {
            let mut editor = parentheses_editor("quiet", SAP_CUE);
            editor.move_caret(caret);
            let rules = editor.format.element_mut(SAP_CUE);
            rules.tab_after_text = Some(target);
            rules.populated_tab_insert = marker.into();
            editor.key(Key::Tab, Modifiers::NONE);
            assert_script_line(
                &editor,
                expected,
                next_caret,
                row,
                if row == 0 { SAP_CUE } else { target },
            );
        }
    }

    #[test]
    fn sap_t05_literal_typing_and_deletion_history() {
        for prefix in ["", "pre\n"] {
            let original = format!("{prefix}()");
            for (key, offset, first, later) in [
                (Key::Backspace, 1, ")", ")"),
                (Key::Backspace, 2, "(", "("),
                (Key::Delete, 1, "()", ""),
            ] {
                let role = if prefix.is_empty() {
                    SAP_ASIDE
                } else {
                    SAP_BODY
                };
                let mut editor = parentheses_editor(&original, role);
                let row = usize::from(!prefix.is_empty());
                editor
                    .item
                    .script
                    .as_mut()
                    .unwrap()
                    .set_kind(row, SAP_ASIDE, &original);
                editor.move_caret(prefix.len() + offset);
                editor.key(key, Modifiers::NONE);
                let expected = if prefix.is_empty() {
                    first.to_owned()
                } else if key == Key::Delete {
                    "pre".into()
                } else {
                    format!("{prefix}{later}")
                };
                assert_eq!(editor.item.text, expected);
                if expected != original {
                    let to = editor.caret();
                    editor.key(Key::Z, Modifiers::COMMAND);
                    assert_script_line(&editor, &original, prefix.len() + offset, row, SAP_ASIDE);
                    editor.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
                    assert_eq!(
                        (editor.item.text.as_str(), editor.caret()),
                        (expected.as_str(), to)
                    );
                }
            }
            let mut editor = parentheses_editor(&original, SAP_ASIDE);
            editor.move_caret(prefix.len() + 1);
            editor.run(vec![egui::Event::Text(")".into())]);
            assert_eq!(editor.item.text, format!("{prefix}())"));
        }
    }

    #[test]
    fn sap_t06_import_native_reopen_and_literal_paste() {
        use scribbler::interchange::import_script_format_template;

        let dir =
            std::env::temp_dir().join(format!("scribbler-parentheses-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        for enabled in [true, false] {
            let current = format!(
                "<ScrivenerScriptFormat Version=\"1.0\"><Name>Script</Name><Units>Points</Units><ScriptElements><Element><Title>Aside</Title><ParagraphFormat><Indent>18</Indent><Parenthetical>{}</Parenthetical></ParagraphFormat></Element></ScriptElements></ScrivenerScriptFormat>",
                if enabled { "Yes" } else { "No" }
            );
            let legacy = format!(
                "<plist version=\"1.0\"><dict><key>SCRScriptSettingsElementsKey</key><array><dict><key>KBScriptElementTitleKey</key><string>Aside</string><key>KBScriptElementHeadIndentInInchesKey</key><real>0.25</real><key>KBScriptElementParenthesisKey</key><{enabled}/></dict></array></dict></plist>"
            );
            for (name, data) in [("current.xml", current), ("legacy.plist", legacy)] {
                let path = dir.join(name);
                std::fs::write(&path, &data).unwrap();
                let format = import_script_format_template(&path).unwrap();
                let role = format.ordered_elements()[0];
                assert_eq!(format.automatic_parentheses(role), enabled, "{name}");
                let mut editor = Editor::new("authored\n()", role);
                editor.format = format;
                for start in [0, 9] {
                    apply_element_style(
                        &mut editor.item.rich_text,
                        &editor.item.text,
                        start,
                        role,
                        &editor.format,
                    );
                }
                editor.item.script = Some(ScriptDocument::match_existing(
                    &editor.item.text,
                    editor.item.rich_text.as_ref(),
                    &editor.format,
                ));
                editor.run(Vec::new());
                assert_eq!(editor.item.text, "authored\n()");
                let (item, format) =
                    reopen_screenplay_item(&editor.item, Some(editor.format.clone()));
                editor.item = item;
                editor.format = format.unwrap();
                assert_eq!(editor.item.text, "authored\n()");
                assert_eq!(editor.format.automatic_parentheses(role), enabled);
                assert_eq!(std::fs::read_to_string(&path).unwrap(), data);

                let original = editor.item.clone();
                for (index, prefix, suffix) in [(4, "auth", "ored\n()"), (10, "authored\n(", ")")] {
                    for paste in ["quiet", "(quiet)", "one\ntwo"] {
                        editor.item = original.clone();
                        editor.move_caret(index);
                        editor.run(vec![egui::Event::Paste(paste.into())]);
                        assert_eq!(editor.item.text, format!("{prefix}{paste}{suffix}"));
                        assert_eq!(editor.kind(0), role);
                    }
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn skn_t01_and_t06_role_application_typing_and_replacement() {
        use scribbler::rich_text::ParagraphKeep::{Atomic, Off};

        let mut editor = Editor::new("", Element::Character);
        let role = editor.format.element_mut(Element::Character);
        role.keep_with_next = true;
        role.all_caps = Some(false);
        editor.run(vec![egui::Event::Text("Cue".into())]);
        let mode = |editor: &Editor| {
            editor
                .item
                .rich_text
                .as_ref()
                .unwrap()
                .paragraph_style_at(0)
                .unwrap()
                .keep_with_next
        };
        assert_eq!(mode(&editor), Atomic);

        editor.move_caret(1);
        apply_element_style(
            &mut editor.item.rich_text,
            &editor.item.text,
            0,
            Element::Dialogue,
            &editor.format,
        );
        assert_eq!(mode(&editor), Off);
        apply_element_style(
            &mut editor.item.rich_text,
            &editor.item.text,
            0,
            Element::Character,
            &editor.format,
        );
        assert_eq!(mode(&editor), Atomic);
        editor.run(vec![egui::Event::Text("x".into())]);
        assert_eq!(mode(&editor), Atomic);
        assert_eq!(editor.item.text, "Cxue");
    }

    #[test]
    fn script_element_transitions_a01_picker_shortcuts_order_and_caps() {
        let mut editor = Editor::new("", Element::Scene);
        editor.click("Scene Heading ▾");
        editor.click("Action    A    ⌥⌘2");
        assert_eq!(editor.kind(0), Element::Action);
        editor.key(Key::Y, Modifiers::SHIFT | Modifiers::COMMAND);
        assert!(egui::Popup::is_id_open(
            &editor.ctx,
            editor.id().with("script element popup")
        ));
        editor.run(vec![
            egui::Event::Key {
                key: Key::C,
                physical_key: Some(Key::C),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            egui::Event::Text("c".into()),
        ]);
        assert_eq!(editor.kind(0), Element::Character);
        assert!(editor.item.text.is_empty());
        editor.run(vec![egui::Event::Text("éva straße".into())]);
        assert_eq!(editor.item.text, "ÉVA STRASSE");

        let numbered = Modifiers::ALT | Modifiers::COMMAND;
        editor.key(Key::Num1, numbered);
        assert_eq!(editor.kind(0), Element::Scene);
        assert!(editor.format.move_element(4, 0));
        editor.key(Key::Num1, numbered);
        assert_eq!(editor.kind(0), Element::Dialogue);
        assert_eq!(editor.item.text, "ÉVA STRASSE");
        assert_eq!(
            editor
                .item
                .rich_text
                .as_ref()
                .unwrap()
                .paragraph_style_at(0),
            Some(editor.format.paragraph_format(Element::Dialogue))
        );
    }

    #[test]
    fn script_element_transitions_a02_return_empty_and_populated_tab() {
        let mut editor = Editor::new("Éva", Element::Character);
        let character = editor.format.element_mut(Element::Character);
        character.enter = Element::Dialogue;
        character.append_colon = true;
        editor.format.element_mut(Element::Dialogue).tab = Element::Parenthetical;
        let parenthetical = editor.format.element_mut(Element::Parenthetical);
        parenthetical.tab = Element::Transition;
        parenthetical.tab_after_text = Some(Element::Action);

        editor.key(Key::Enter, Modifiers::NONE);
        assert_eq!(
            (editor.item.text.as_str(), editor.kind(1), editor.caret()),
            ("Éva:\n", Element::Dialogue, 5)
        );
        editor.key(Key::Tab, Modifiers::NONE);
        assert_eq!(
            (editor.item.text.as_str(), editor.kind(1), editor.caret()),
            ("Éva:\n()", Element::Parenthetical, 6)
        );
        editor.run(vec![egui::Event::Text("aside".into())]);
        editor.move_caret(editor.item.text.chars().count());
        editor.key(Key::Tab, Modifiers::NONE);
        assert_eq!(
            (editor.item.text.as_str(), editor.kind(2), editor.caret()),
            ("Éva:\n(aside)\n", Element::Action, 13)
        );

        let action = editor.format.element_mut(Element::Action);
        action.allow_tabs = true;
        action.empty_tab_insert = "Ignored".into();
        action.populated_tab_insert = "Ignored again".into();
        editor.key(Key::Tab, Modifiers::NONE);
        editor.run(vec![egui::Event::Text("note".into())]);
        editor.key(Key::Tab, Modifiers::NONE);
        assert_eq!(
            (editor.item.text.as_str(), editor.kind(2), editor.caret()),
            ("Éva:\n(aside)\n\tnote\t", Element::Action, 19)
        );

        editor.key(Key::Enter, Modifiers::NONE);
        editor.view.picker_on_empty_return = true;
        let blank = editor.item.text.clone();
        editor.key(Key::Enter, Modifiers::NONE);
        assert_eq!(editor.item.text, blank);
        assert!(egui::Popup::is_id_open(
            &editor.ctx,
            editor.id().with("script element popup")
        ));
        editor.key(Key::Escape, Modifiers::NONE);
        editor.view.picker_on_empty_return = false;
        editor.key(Key::Enter, Modifiers::NONE);
        assert_eq!(editor.item.text, format!("{blank}\n"));
        assert_eq!(editor.caret(), blank.chars().count() + 1);
    }

    #[test]
    fn script_element_transitions_a02_empty_and_lone_tab_return() {
        let mut editor = Editor::new("", Element::Action);
        editor.view.picker_on_empty_return = true;
        editor.format.element_mut(Element::Action).allow_tabs = true;
        editor.key(Key::Enter, Modifiers::NONE);
        assert_eq!(editor.item.text, "");
        assert!(egui::Popup::is_id_open(
            &editor.ctx,
            editor.id().with("script element popup")
        ));

        let mut editor = Editor::new("", Element::Action);
        editor.view.picker_on_empty_return = true;
        editor.format.element_mut(Element::Action).allow_tabs = true;
        editor.key(Key::Tab, Modifiers::NONE);
        assert_eq!(editor.item.text, "\t");
        editor.key(Key::Enter, Modifiers::NONE);
        assert_eq!(editor.item.text, "\t\n");
        assert!(!egui::Popup::is_id_open(
            &editor.ctx,
            editor.id().with("script element popup")
        ));
    }

    #[test]
    fn script_element_transitions_a02_return_appends_to_existing_colon() {
        let mut editor = Editor::new("SPEAKER:", Element::Character);
        let character = editor.format.element_mut(Element::Character);
        character.enter = Element::Dialogue;
        character.append_colon = true;
        editor.key(Key::Enter, Modifiers::NONE);
        assert_eq!(editor.item.text, "SPEAKER::\n");
    }

    #[test]
    fn script_element_transitions_a02_midline_character_return_splits() {
        let mut editor = Editor::new("SPEAKER", Element::Character);
        let character = editor.format.element_mut(Element::Character);
        character.enter = Element::Dialogue;
        character.append_colon = true;
        let character_style = editor.format.paragraph_format(Element::Character);
        editor
            .item
            .rich_text
            .get_or_insert_with(RichText::default)
            .apply_paragraph_style(0, character_style.clone());

        editor.move_caret(3);
        editor.key(Key::Enter, Modifiers::NONE);

        assert_eq!(editor.item.text, "SPE\nAKER");
        assert_eq!(editor.kind(0), Element::Character);
        assert_eq!(editor.kind(1), Element::Character);
        let rich = editor.item.rich_text.as_ref().unwrap();
        assert_eq!(rich.paragraph_style_at(0), Some(character_style.clone()));
        assert_eq!(rich.paragraph_style_at(4), Some(character_style));
    }

    #[test]
    fn script_element_transitions_a02_midline_action_return_splits() {
        let mut editor = Editor::new("LeftRight", Element::Action);
        let action = editor.format.element_mut(Element::Action);
        action.enter = Element::Character;
        action.append_colon = false;
        let action_style = editor.format.paragraph_format(Element::Action);
        editor
            .item
            .rich_text
            .get_or_insert_with(RichText::default)
            .apply_paragraph_style(0, action_style.clone());

        editor.move_caret(4);
        editor.key(Key::Enter, Modifiers::NONE);

        assert_eq!(editor.item.text, "Left\nRight");
        assert_eq!(editor.kind(0), Element::Action);
        assert_eq!(editor.kind(1), Element::Action);
        let rich = editor.item.rich_text.as_ref().unwrap();
        assert_eq!(rich.paragraph_style_at(0), Some(action_style.clone()));
        assert_eq!(rich.paragraph_style_at(5), Some(action_style));
    }

    #[test]
    fn script_element_transitions_a03_tab_insert_and_go_to_fallback() {
        let configure = |editor: &mut Editor| {
            let rules = editor.format.element_mut(Element::Action);
            rules.empty_tab_insert = "[cue]".into();
            rules.populated_tab_insert = "[beat]".into();
            rules.tab = Element::Character;
            rules.tab_after_text = Some(Element::Dialogue);
        };

        let mut editor = Editor::new("  ", Element::Action);
        configure(&mut editor);
        editor.key(Key::Tab, Modifiers::NONE);
        assert_eq!(
            (editor.item.text.as_str(), editor.kind(0), editor.caret()),
            ("  [beat]", Element::Action, 8)
        );

        let mut editor = Editor::new("é[BEAT]x", Element::Action);
        configure(&mut editor);
        editor.move_caret(1);
        editor.key(Key::Tab, Modifiers::NONE);
        assert_eq!(
            (editor.item.text.as_str(), editor.kind(0), editor.caret()),
            ("é[beat][BEAT]x", Element::Action, 7)
        );
        editor.key(Key::Tab, Modifiers::NONE);
        assert_eq!(
            (editor.item.text.as_str(), editor.kind(1), editor.caret()),
            ("é[beat]\n[BEAT]x", Element::Dialogue, 8)
        );

        let mut editor = Editor::new("", Element::Action);
        configure(&mut editor);
        editor
            .format
            .element_mut(Element::Action)
            .empty_tab_insert
            .clear();
        editor.key(Key::Tab, Modifiers::NONE);
        assert_eq!(
            (editor.item.text.as_str(), editor.kind(0), editor.caret()),
            ("", Element::Character, 0)
        );
        let mut editor = Editor::new("one", Element::Action);
        configure(&mut editor);
        editor
            .format
            .element_mut(Element::Action)
            .populated_tab_insert
            .clear();
        editor.key(Key::Tab, Modifiers::NONE);
        assert_eq!(
            (editor.item.text.as_str(), editor.kind(1), editor.caret()),
            ("one\n", Element::Dialogue, 4)
        );
    }

    #[test]
    fn script_element_transitions_a03_tab_action_depends_on_caret() {
        for (before, caret, expected, settled_caret) in [
            ("   ", 3, "   [typed]", 10),
            ("\t", 1, "\t[typed]", 8),
            ("  Alpha", 2, "  [typed]Alpha", 9),
            ("  Alpha", 0, "[empty]  Alpha", 7),
            ("Before\n  Alpha", 7, "Before\n[empty]  Alpha", 14),
        ] {
            let mut editor = Editor::new(before, Element::Action);
            let rules = editor.format.element_mut(Element::Action);
            rules.empty_tab_action = Some(EmptyTabAction::Insert);
            rules.empty_tab_insert = "[empty]".into();
            rules.populated_tab_insert = "[typed]".into();
            rules.tab = Element::Character;
            rules.tab_after_text = Some(Element::Dialogue);

            editor.move_caret(caret);
            editor.key(Key::Tab, Modifiers::NONE);

            let row = usize::from(before.contains('\n'));
            assert_eq!(
                (editor.item.text.as_str(), editor.caret(), editor.kind(row)),
                (expected, settled_caret, Element::Action),
                "Tab at {caret} in {before:?}",
            );
        }
    }

    #[test]
    fn script_element_transitions_a03_empty_tab_action_survives_reopen() {
        fn reopen(format: ScriptFormat) -> ScriptFormat {
            let mut project = scribbler::project::Project::new("Script format");
            project.script_format = Some(format);
            serde_json::from_slice::<scribbler::project::Project>(
                &serde_json::to_vec(&project).unwrap(),
            )
            .unwrap()
            .script_format
            .unwrap()
        }

        let mut format = ScriptFormat::default();
        format.element_mut(Element::Action).tab = Element::Character;
        for (choice, marker, allow_tabs, expected, kind) in [
            (
                Some(EmptyTabAction::Insert),
                "[cue]",
                false,
                "[cue]",
                Element::Action,
            ),
            (
                Some(EmptyTabAction::Insert),
                "",
                false,
                "\t",
                Element::Action,
            ),
            (
                Some(EmptyTabAction::GoTo),
                "[cue]",
                false,
                "",
                Element::Character,
            ),
            (
                Some(EmptyTabAction::Insert),
                "",
                false,
                "\t",
                Element::Action,
            ),
            (
                Some(EmptyTabAction::Insert),
                "[cue]",
                true,
                "\t",
                Element::Action,
            ),
            (
                Some(EmptyTabAction::GoTo),
                "[cue]",
                true,
                "\t",
                Element::Action,
            ),
            (None, "", false, "", Element::Character),
            (None, "[cue]", false, "[cue]", Element::Action),
        ] {
            let action = format.element_mut(Element::Action);
            action.empty_tab_action = choice;
            action.empty_tab_insert = marker.into();
            action.allow_tabs = allow_tabs;
            format = reopen(format);
            assert_eq!(format.element(Element::Action).empty_tab_action, choice);
            assert_eq!(format.element(Element::Action).empty_tab_insert, marker);
            assert_eq!(format.element(Element::Action).tab, Element::Character);

            let mut editor = Editor::new("", Element::Action);
            editor.format = format.clone();
            editor.key(Key::Tab, Modifiers::NONE);
            assert_eq!(
                (editor.item.text.as_str(), editor.kind(0), editor.caret()),
                (expected, kind, expected.chars().count()),
            );

            if choice.is_none() {
                for (insert, allow, expected) in [
                    ("", false, "[cue]\n"),
                    ("[cue]", false, "[cue]\n"),
                    ("[cue]", true, "[cue]\t"),
                ] {
                    let mut legacy = format.clone();
                    let rules = legacy.element_mut(Element::Action);
                    rules.populated_tab_insert = insert.into();
                    rules.allow_tabs = allow;
                    let reopened = reopen(legacy);
                    let mut populated = Editor::new("[cue]", Element::Action);
                    populated.format = reopened.clone();
                    populated.key(Key::Tab, Modifiers::NONE);
                    assert_eq!(populated.item.text, expected);
                    if allow {
                        let mut empty = Editor::new("", Element::Action);
                        empty.format = reopened;
                        empty.key(Key::Tab, Modifiers::NONE);
                        assert_eq!(empty.item.text, "\t");
                    }
                }
            }
        }
    }

    #[test]
    fn script_element_transitions_a03_populated_tab_matches_case_across_line() {
        for (before, marker, allow_tabs, expected, caret, kind) in [
            (
                "Left right",
                "[beat]",
                false,
                "Left [beat]right",
                11,
                Element::Action,
            ),
            (
                "Left [beat] right",
                "[beat]",
                false,
                "Left \n[beat] right",
                6,
                Element::Dialogue,
            ),
            (
                "Left [BEAT] right",
                "[beat]",
                false,
                "Left [beat][BEAT] right",
                11,
                Element::Action,
            ),
            (
                "Left right",
                "",
                false,
                "Left \nright",
                6,
                Element::Dialogue,
            ),
            (
                "Left [beat] right",
                "[beat]",
                true,
                "Left \t[beat] right",
                6,
                Element::Action,
            ),
        ] {
            let mut editor = Editor::new(before, Element::Action);
            let action = editor.format.element_mut(Element::Action);
            action.tab_after_text = Some(Element::Dialogue);
            action.populated_tab_insert = marker.into();
            action.allow_tabs = allow_tabs;
            editor.move_caret(5);
            editor.key(Key::Tab, Modifiers::NONE);
            let row = usize::from(expected.contains('\n'));
            assert_eq!(
                (editor.item.text.as_str(), editor.caret(), editor.kind(row)),
                (expected, caret, kind),
            );
        }
    }

    #[test]
    fn script_element_transitions_a04_footer_matches_paragraph_formatting() {
        use scribbler::rich_text::{ParagraphAlignment, ParagraphFormat};

        let mut editor = Editor::new("Match\nMatch\nMatch\nDifferent text", Element::Action);
        let scene = editor.format.element_mut(Element::Scene);
        scene.indent = 4;
        scene.space_before_twips = 0;
        scene.space_after_twips = 120;
        editor.format.element_mut(Element::Dialogue).indent = 4;
        editor
            .format
            .element_mut(Element::Dialogue)
            .space_after_twips = 120;
        editor.format.element_mut(Element::Dialogue).italic = true;
        editor.format.element_mut(Element::Action).indent = 3;

        let style = editor.format.paragraph_format(Element::Scene);
        let mut rich = RichText::default();
        for start in [0, 6, 12, 18] {
            rich.apply_paragraph_style(start, style.clone());
        }
        assert!(rich.apply(&editor.item.text, 6..11, FormatChange::Italic(true)));
        let mut formatted = serde_json::to_value(rich).unwrap();
        formatted["fonts"] = serde_json::json!([{
            "range": {"start": 12, "end": 17},
            "format": {"family": "Helvetica", "half_points": 24}
        }]);
        editor.item.rich_text = Some(serde_json::from_value(formatted).unwrap());
        let script = editor.item.script.as_mut().unwrap();
        for row in 0..4 {
            script.set_kind(row, Element::Scene, &editor.item.text);
        }

        let assert_footer = |editor: &mut Editor, offset: usize, label: &str| {
            editor.move_caret(offset);
            assert!(editor.run(Vec::new()).shapes.into_iter().any(|shape| {
                matches!(shape.shape, egui::Shape::Text(text) if text.galley.text().trim() == label)
            }), "Missing {label} at offset {offset}");
        };
        for offset in [1, 7, 13, 19] {
            assert_footer(&mut editor, offset, "Scene Heading ▾");
        }

        assert!(editor.format.move_element(4, 0));
        for offset in [1, 7, 13, 19] {
            assert_footer(&mut editor, offset, "Dialogue ▾");
        }
        for row in 0..4 {
            assert_eq!(editor.kind(row), Element::Scene);
        }

        let centered = editor.format.paragraph_format(Element::GeneralTextCentered);
        for (paragraph, label) in [
            (ParagraphFormat::default(), "General Text ▾"),
            (centered.clone(), "General Text (Centered) ▾"),
            (
                ParagraphFormat {
                    first_line_offset_twips: 20,
                    ..centered
                },
                "General Text ▾",
            ),
            (
                ParagraphFormat {
                    alignment: ParagraphAlignment::Right,
                    ..style.clone()
                },
                "General Text ▾",
            ),
            (
                ParagraphFormat {
                    left_inset_twips: style.left_inset_twips + 20,
                    ..style.clone()
                },
                "General Text ▾",
            ),
            (
                ParagraphFormat {
                    first_line_offset_twips: 20,
                    ..style.clone()
                },
                "General Text ▾",
            ),
            (
                ParagraphFormat {
                    space_before_twips: 20,
                    ..style.clone()
                },
                "General Text ▾",
            ),
            (
                ParagraphFormat {
                    space_after_twips: style.space_after_twips + 20,
                    ..style.clone()
                },
                "General Text ▾",
            ),
        ] {
            editor
                .item
                .rich_text
                .as_mut()
                .unwrap()
                .apply_paragraph_style(0, paragraph);
            assert_footer(&mut editor, 7, "Dialogue ▾");
            assert_footer(&mut editor, 1, label);
        }
    }

    #[cfg(target_os = "macos")]
    mod rich_paste {
        use super::*;
        use scribbler::organization::ReferenceTarget;
        use scribbler::rich_text::{CharacterFormat, FormattingLibrary, ParagraphFormat, StyleKind};
        use scribbler::scriptwriting::{CustomElementDetails, ElementFormat};

        const RTF: &[u8] = br#"{\rtf1\ansi\deff0{\fonttbl{\f0 Helvetica;}{\f1 Courier;}}\pard\li400\tx720\f0\fs24 {\b Alpha} {\field{\*\fldinst HYPERLINK "https://example.org"}{\fldrslt link}}\par
\pard\li800\tx1440\f1\fs30 Beta}"#;

        fn geometry(indent: i32) -> ParagraphFormat {
            ParagraphFormat {
                left_inset_twips: indent,
                ..Default::default()
            }
        }

        fn selection(text: &str, rich: RichText) -> ManuscriptSelection {
            ManuscriptSelection {
                word_selection: false,
                text: text.into(),
                rich: Some(rich),
                styles: Vec::new(),
            }
        }

        fn select(editor: &Editor, left: usize, right: usize) -> egui::text::CCursorRange {
            let mut state = TextEdit::load_state(&editor.ctx, editor.id()).unwrap();
            let cursor = egui::text::CCursorRange::two(
                egui::text::CCursor::new(left),
                egui::text::CCursor::new(right),
            );
            state.cursor.set_char_range(Some(cursor));
            state.store(&editor.ctx, editor.id());
            editor
                .ctx
                .memory_mut(|memory| memory.request_focus(editor.id()));
            cursor
        }

        fn current_selection(editor: &Editor) -> egui::text::CCursorRange {
            TextEdit::load_state(&editor.ctx, editor.id())
                .unwrap()
                .cursor
                .char_range()
                .unwrap()
        }

        fn paste(
            editor: &mut Editor,
            manuscript: Option<ManuscriptSelection>,
            plain: Option<&'static str>,
            rtf: Option<&'static [u8]>,
            match_style: bool,
        ) {
            let read: ClipboardReader = std::sync::Arc::new(move |mode, fallback| {
                assert_eq!(mode, match_style);
                rich_clipboard::read_isolated(plain, rtf, manuscript.as_ref(), mode, fallback)
            });
            editor
                .ctx
                .data_mut(|data| data.insert_temp(Id::new("script clipboard test"), read));
            let _ = editor.ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Paste(plain.unwrap_or_default().into())],
                    modifiers: if match_style {
                        Modifiers {
                            mac_cmd: true,
                            command: true,
                            alt: true,
                            shift: true,
                            ..Modifiers::NONE
                        }
                    } else {
                        Modifiers::COMMAND
                    },
                    ..Default::default()
                },
                |ui| {
                    self::ScriptView::draw(
                        &mut editor.view,
                        ui,
                        &mut editor.item,
                        &editor.format,
                        false,
                        plain_pane(),
                        |_, _| {},
                    );
                },
            );
        }

        #[test]
        fn srp_t01_normal_rich_paste_role_routes_and_reopen() {
            let external = rich_clipboard::read_isolated(None, Some(RTF), None, false, "").unwrap();
            let expected = external.rich.as_ref().unwrap();
            let second = external.text.find('\n').unwrap() + 1;
            assert_eq!(external.text, "Alpha link\nBeta");
            assert!(expected.format_at(0).bold);
            assert_eq!(expected.links().len(), 1);
            let first_style = expected.paragraph_style_at(0).unwrap();
            let second_style = expected.paragraph_style_at(second).unwrap();
            assert_ne!(first_style.tab_stops, second_style.tab_stops);
            let first = Element::Custom(11);
            let last = Element::Custom(22);
            for source in [None, Some(external.clone()), {
                let mut complete = external.clone();
                complete.text.push('\n');
                Some(complete)
            }] {
                let mut editor = Editor::new("", Element::GeneralText);
                editor.format = ScriptFormat::custom(
                    "Destination".into(),
                    [
                        CustomElement {
                            id: 11,
                            label: "First destination role".into(),
                            shortcut: None,
                            rules: ElementFormat::new(0, false, last, last),
                            paragraph: first_style.clone(),
                            details: CustomElementDetails::default(),
                        },
                        CustomElement {
                            id: 22,
                            label: "Second destination role".into(),
                            shortcut: None,
                            rules: ElementFormat::new(0, false, last, last),
                            paragraph: second_style.clone(),
                            details: CustomElementDetails::default(),
                        },
                    ]
                    .to_vec(),
                )
                .unwrap();
                let rtf = source.is_none().then_some(RTF);
                paste(&mut editor, source, None, rtf, false);
                let rich = editor.item.rich_text.as_ref().unwrap();
                assert_eq!(rich.paragraph_style_at(0), Some(first_style.clone()));
                assert_eq!(rich.paragraph_style_at(second), Some(second_style.clone()));
                assert_eq!(rich.links(), expected.links());
                assert_eq!(editor.kind(0), first);
                assert_eq!(editor.kind(1), last);
                editor.move_caret(second - 1);
                editor.key(Key::Enter, Modifiers::NONE);
                assert_eq!(editor.kind(1), last);
                let (opened, format) =
                    reopen_screenplay_item(&editor.item, Some(editor.format.clone()));
                assert_eq!(opened.text, editor.item.text);
                assert_eq!(opened.rich_text, editor.item.rich_text);
                assert_eq!(opened.script, editor.item.script);
                assert_eq!(format, Some(editor.format));
            }
        }

        #[test]
        fn srp_t02_boundaries_focus_multibyte_and_history() {
            let fragment = "x\nÉ\ny";
            let mut source = RichText::default();
            source.apply(fragment, 2..4, FormatChange::Italic(true));
            for at in [0, 2, 5] {
                source.apply_paragraph_style(at, geometry(940));
            }
            for (end, suffix) in [(2, "er\nsecond"), (8, "second")] {
                let mut editor = Editor::new("pré er\nsecond", Element::Action);
                let mut destination = RichText::default();
                destination.apply(&editor.item.text, 0..2, FormatChange::Bold(true));
                destination.apply_paragraph_style(0, geometry(200));
                destination.apply_paragraph_style(8, geometry(300));
                editor.item.rich_text = Some(destination);
                let before = editor.item.clone();
                let cursor = select(&editor, 2, end);
                let expected = if end == 2 {
                    "prx\nÉ\nyé er\nsecond".to_owned()
                } else {
                    format!("pr{fragment}{}", &suffix[1..])
                };
                paste(
                    &mut editor,
                    Some(selection(fragment, source.clone())),
                    None,
                    None,
                    false,
                );
                assert_eq!(editor.item.text, expected);
                let after = editor.item.clone();
                let after_caret = current_selection(&editor);
                let rich = after.rich_text.as_ref().unwrap();
                assert_eq!(rich.paragraph_style_at(0), Some(geometry(200)));
                assert_eq!(rich.paragraph_style_at(4), Some(geometry(940)));
                assert!(rich.format_at(4).italic);
                assert!(rich.format_at(0).bold);
                assert_eq!(editor.kind(1), Element::GeneralText);
                editor.key(Key::Z, Modifiers::COMMAND);
                assert_eq!(editor.item.text, before.text);
                assert_eq!(editor.item.rich_text, before.rich_text);
                assert_eq!(current_selection(&editor), cursor);
                editor.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
                assert_eq!(editor.item.text, after.text);
                assert_eq!(editor.item.rich_text, after.rich_text);
                assert_eq!(current_selection(&editor), after_caret);
            }

            let mut editor = Editor::new("other pane", Element::Action);
            editor
                .ctx
                .memory_mut(|memory| memory.surrender_focus(editor.id()));
            paste(
                &mut editor,
                Some(selection(fragment, source.clone())),
                None,
                None,
                false,
            );
            assert_eq!(editor.item.text, "other pane");

            let mut editor = Editor::new("", Element::Action);
            source.mark_soft_break(fragment, 1);
            paste(
                &mut editor,
                Some(selection(fragment, source)),
                None,
                None,
                false,
            );
            let rich = editor.item.rich_text.as_ref().unwrap();
            assert_eq!(rich.soft_breaks(), &[1]);
            assert_eq!(rich.paragraph_style_at(2), None);
            assert_eq!(rich.paragraph_style_at(5), Some(geometry(940)));
            assert!(rich.format_at(2).italic);
        }

        #[test]
        fn srp_t03_match_style_named_styles_and_same_text_history() {
            let text = "Replace";
            let mut library = FormattingLibrary::default();
            let source_id = library.save_style(
                "Emphasis",
                StyleKind::Character,
                CharacterFormat {
                    bold: true,
                    ..Default::default()
                },
            );
            let mut rich = RichText::default();
            library.apply_style(source_id, &mut rich, text, 0..text.len());
            rich.apply_font(
                text,
                0..text.len(),
                FontFormat {
                    family: "Courier".into(),
                    half_points: 30,
                },
            );
            rich.set_link(
                text,
                0..text.len(),
                ReferenceTarget::External("https://example.org/source".into()),
            );
            rich.insert_table_at(text, 0, 2, 2).unwrap();
            let manuscript = ManuscriptSelection {
                styles: library.styles,
                ..selection(text, rich)
            };
            for match_style in [false, true] {
                for same_project in [false, true] {
                    let mut editor = Editor::new(text, Element::Action);
                    let mut library = FormattingLibrary::default();
                    let target = if same_project {
                        library.styles.clone_from(&manuscript.styles);
                        source_id
                    } else {
                        library.save_style(
                            "Emphasis",
                            StyleKind::Character,
                            CharacterFormat::default(),
                        )
                    };
                    editor.view.clipboard_styles = library.styles;
                    let mut destination = RichText::default();
                    destination.apply(text, 0..text.len(), FormatChange::Italic(true));
                    destination.apply_font(
                        text,
                        0..text.len(),
                        FontFormat {
                            family: "Helvetica".into(),
                            half_points: 24,
                        },
                    );
                    destination.apply_paragraph_style(0, geometry(200));
                    destination.set_link(
                        text,
                        0..text.len(),
                        ReferenceTarget::External("https://example.org/dest".into()),
                    );
                    editor.item.rich_text = Some(destination.clone());
                    let previous_selection = select(&editor, 0, text.len());
                    paste(
                        &mut editor,
                        Some(manuscript.clone()),
                        None,
                        None,
                        match_style,
                    );
                    assert_eq!(editor.item.text, text);
                    let result = editor.item.rich_text.clone().unwrap();
                    if match_style {
                        assert_eq!(result, destination);
                    } else {
                        assert_eq!(result.format_at(0).named_style, Some(target));
                        assert_eq!(result.fonts()[0].format.family, "Courier");
                        assert_eq!(result.links(), manuscript.rich.as_ref().unwrap().links());
                        assert_eq!(result.tables().len(), 1);
                        editor.key(Key::Z, Modifiers::COMMAND);
                        assert_eq!(editor.item.rich_text.as_ref(), Some(&destination));
                        assert_eq!(current_selection(&editor), previous_selection);
                        editor.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
                        assert_eq!(editor.item.rich_text.as_ref(), Some(&result));
                    }
                }
            }
        }

        #[test]
        fn srp_t04_parentheses_delimiter_capitalization_and_typing() {
            let role = Element::Custom(1);
            for caps in [false, true] {
                for (original, at, input, expected) in [
                    ("(note)", 1, "two", "(twonote)"),
                    ("(note)", 0, "two", "two(note)"),
                    ("(note)", 6, "two", "(note)two"),
                    ("(note)", 5, ")", "(note))"),
                    ("loose", 5, " again", "loose again"),
                    ("loose", 0, "line\nnew", "line\nnewloose"),
                    ("", 0, "cue::", if caps { "CUE::" } else { "cue::" }),
                ] {
                    let mut editor = Editor::new(original, role);
                    editor.format = ScriptFormat::custom(
                        "Clipboard roles".into(),
                        vec![CustomElement {
                            id: 1,
                            label: "Aside".into(),
                            shortcut: None,
                            rules: {
                                let mut rules = ElementFormat::new(0, false, role, role);
                                rules.all_caps = Some(caps);
                                rules
                            },
                            paragraph: ParagraphFormat::default(),
                            details: CustomElementDetails {
                                parentheses: true,
                                style_delimiter: "::".into(),
                                ..Default::default()
                            },
                        }],
                    )
                    .unwrap();
                    editor.move_caret(at);
                    let source = (!input.contains('\n') && input != ")").then(|| {
                        let mut rich = RichText::default();
                        rich.apply(input, 0..input.len(), FormatChange::Bold(true));
                        selection(input, rich)
                    });
                    paste(&mut editor, source, Some(input), None, false);
                    let expected = if caps && !input.contains('\n') && input != ")" {
                        expected.to_uppercase()
                    } else {
                        expected.to_owned()
                    };
                    assert_eq!(editor.item.text, expected);
                    let pasted = editor.item.clone();
                    editor.key(Key::Z, Modifiers::COMMAND);
                    assert_eq!(editor.item.text, original);
                    editor.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
                    assert_eq!(editor.item.text, pasted.text);
                    assert_eq!(editor.item.rich_text, pasted.rich_text);
                    if original.is_empty() {
                        editor.run(vec![egui::Event::Text("x".into())]);
                        assert!(editor.item.text.ends_with("::x"));
                    }
                }
            }
        }

        #[test]
        fn srp_t05_plain_empty_and_invalid_fallback() {
            for match_style in [false, true] {
                for (plain, rtf, expected) in [
                    (Some("plain"), None, "[plain]"),
                    (None, None, "[replace]"),
                    (Some("fallback"), Some(b"bad RTF".as_slice()), "[fallback]"),
                    (None, Some(b"bad RTF".as_slice()), "[replace]"),
                ] {
                    let mut editor = Editor::new("[replace]", Element::Action);
                    let cursor = select(&editor, 1, 8);
                    paste(&mut editor, None, plain, rtf, match_style);
                    assert_eq!(editor.item.text, expected);
                    if plain.is_none() {
                        assert_eq!(current_selection(&editor), cursor);
                        assert!(editor.item.rich_text.is_none());
                    } else {
                        assert_eq!(editor.caret(), expected.len() - 1);
                    }
                }
            }
        }
    }

    fn reopen_screenplay_item(
        item: &Item,
        format: Option<ScriptFormat>,
    ) -> (Item, Option<ScriptFormat>) {
        let mut project = scribbler::project::Project::new("Screenplay fixture");
        project.items[0].children.push(item.clone());
        project.script_format = format;
        let path = std::env::temp_dir().join(format!(
            "scribbler-screenplay-{}.project",
            uuid::Uuid::new_v4()
        ));
        project.write_new(&path).unwrap();
        let project = scribbler::project::Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        (project.get(item.id).unwrap().clone(), project.script_format)
    }

    #[test]
    fn ssfi_t02_custom_format_geometry_rules_and_native_reopen() {
        use scribbler::scriptwriting::{
            CustomElement, CustomElementDetails, ElementFormat, ScriptTabStop,
        };

        let [cue, speech, beat] = [
            Element::Custom(11),
            Element::Custom(34),
            Element::Custom(91),
        ];
        let mut format = ScriptFormat::custom(
            "Studio Draft".into(),
            [
                (cue, "Cue", 'Q'),
                (speech, "Speech", 'S'),
                (beat, "Beat", 'B'),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (kind, label, shortcut))| {
                let Element::Custom(id) = kind else {
                    unreachable!()
                };
                let inset = (index as i32 + 1) * 240;
                CustomElement {
                    id,
                    label: label.into(),
                    shortcut: Some(shortcut),
                    rules: ElementFormat::new(0, false, speech, beat),
                    paragraph: scribbler::rich_text::ParagraphFormat {
                        left_inset_twips: inset,
                        ..Default::default()
                    },
                    details: CustomElementDetails {
                        tab_stops: vec![ScriptTabStop {
                            position_twips: inset + 240,
                            alignment: Default::default(),
                        }],
                        ..Default::default()
                    },
                }
            })
            .collect(),
        )
        .unwrap();
        format.element_mut(cue).tab_after_text = Some(cue);
        let body = "Actor\nA line\nA pause\nUntyped";
        let mut editor = Editor::new(body, cue);
        editor.format = format.clone();
        for (start, kind) in [(0, cue), (6, speech), (13, beat)] {
            apply_element_style(&mut editor.item.rich_text, body, start, kind, &format);
        }
        let untyped = scribbler::rich_text::ParagraphFormat {
            left_inset_twips: 1234,
            ..Default::default()
        };
        editor
            .item
            .rich_text
            .as_mut()
            .unwrap()
            .apply_paragraph_style(21, untyped.clone());
        editor.item.script = Some(ScriptDocument::match_existing(
            body,
            editor.item.rich_text.as_ref(),
            &format,
        ));
        for _ in 0..2 {
            assert_eq!(editor.format.name(), "Studio Draft");
            assert_eq!(editor.format.ordered_elements(), &[cue, speech, beat]);
            for (start, label) in [
                (0, "Cue"),
                (6, "Speech"),
                (13, "Beat"),
                (21, "General Text"),
            ] {
                editor.move_caret(start + 1);
                let expected = format!("{label} ▾");
                assert!(editor.run(Vec::new()).shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().trim() == expected)
                }));
            }
            assert_eq!(
                editor
                    .item
                    .rich_text
                    .as_ref()
                    .unwrap()
                    .paragraph_style_at(21),
                Some(untyped.clone())
            );
            assert_eq!(editor.format.shortcut(cue), Some('Q'));
            assert_eq!(editor.format.shortcut(speech), Some('S'));
            assert_eq!(editor.format.shortcut(beat), Some('B'));
            editor.item.rich_text.as_mut().unwrap().apply(
                &editor.item.text,
                0..1,
                FormatChange::Bold(true),
            );
            let (item, loaded) = reopen_screenplay_item(&editor.item, Some(editor.format.clone()));
            let loaded = loaded.unwrap();
            assert_eq!(loaded, format);
            editor.item = item;
            editor.format = loaded;
        }

        for (body, key, expected, row, kind) in [
            ("Actor", Key::Enter, "Actor\n", 1, speech),
            ("", Key::Tab, "", 0, beat),
            ("Actor", Key::Tab, "Actor\n", 1, cue),
        ] {
            let mut trial = Editor::new(body, cue);
            trial.format = format.clone();
            trial.key(key, Modifiers::NONE);
            assert_eq!(
                (trial.item.text.as_str(), trial.kind(row)),
                (expected, kind)
            );
        }
        for (action, insert, expected, kind) in [
            (EmptyTabAction::Insert, ":\t", ":\t", cue),
            (EmptyTabAction::Insert, " ", " ", cue),
            (EmptyTabAction::Insert, "", "\t", cue),
            (EmptyTabAction::GoTo, "skip", "", beat),
        ] {
            let mut trial = Editor::new("", cue);
            trial.format = format.clone();
            let rules = trial.format.element_mut(cue);
            rules.empty_tab_action = Some(action);
            rules.empty_tab_insert = insert.to_owned();
            let (item, loaded) = reopen_screenplay_item(&trial.item, Some(trial.format.clone()));
            assert_eq!(loaded.as_ref(), Some(&trial.format));
            let loaded = loaded.unwrap();
            let rules = loaded.element(cue);
            assert_eq!(rules.empty_tab_action(), action);
            assert_eq!(rules.empty_tab_insert, insert);
            for (item, format) in [(trial.item.clone(), trial.format.clone()), (item, loaded)] {
                trial.item = item;
                trial.format = format;
                trial.move_caret(0);
                trial.key(Key::Tab, Modifiers::NONE);
                assert_eq!((trial.item.text.as_str(), trial.kind(0)), (expected, kind));
                assert_eq!(trial.caret(), expected.chars().count());
            }
        }
    }

    #[test]
    fn ssfi_t04_custom_role_fonts_typing_undo_and_reopen() {
        use scribbler::scriptwriting::{CustomElement, CustomElementDetails, ElementFormat};
        let cue = Element::Custom(1);
        let speech = Element::Custom(2);
        let format = ScriptFormat::custom(
            "Studio Draft".into(),
            [
                (1, "Cue", "Times New Roman", 35, true, 200),
                (2, "Speech", "Helvetica", 42, false, 450),
            ]
            .into_iter()
            .map(
                |(id, label, family, half_points, emphasis, inset)| CustomElement {
                    id,
                    label: label.into(),
                    shortcut: None,
                    rules: ElementFormat::new(0, emphasis, speech, cue),
                    paragraph: scribbler::rich_text::ParagraphFormat {
                        left_inset_twips: inset,
                        ..Default::default()
                    },
                    details: CustomElementDetails {
                        font_family: Some(family.into()),
                        font_size_half_points: Some(half_points),
                        bold: emphasis,
                        underline: emphasis,
                        ..Default::default()
                    },
                },
            )
            .collect(),
        )
        .unwrap();
        let body = "Mixed text\nMixed text";
        let mut editor = Editor::new(body, cue);
        editor.format = format.clone();
        let mut authored = RichText::default();
        for start in [0, 11] {
            authored.apply_paragraph_style(start, format.paragraph_format(cue));
            for (local, family, half_points) in [(0..5, "Courier", 24), (5..10, "Helvetica", 30)] {
                authored.apply_font(
                    body,
                    start + local.start..start + local.end,
                    FontFormat {
                        family: family.into(),
                        half_points,
                    },
                );
            }
            authored.apply(body, start..start + 5, FormatChange::Underline(true));
        }
        editor.item.script = Some(ScriptDocument::match_existing(
            body,
            Some(&authored),
            &format,
        ));
        editor.item.rich_text = Some(authored.clone());
        editor.move_caret(10);
        editor.run(Vec::new());
        assert_eq!(editor.kind(0), cue);
        assert_eq!(editor.kind(1), cue);
        assert_eq!(editor.item.rich_text.as_ref(), Some(&authored));
        let assert_character = |item: &Item, at, family: &str, half_points, emphasis| {
            let rich = item.rich_text.as_ref().unwrap();
            let font = rich
                .fonts()
                .iter()
                .find(|span| span.range.contains(&at))
                .unwrap();
            assert_eq!(
                (font.format.family.as_str(), font.format.half_points),
                (family, half_points)
            );
            let character = rich.format_at(at);
            assert_eq!(
                (character.bold, character.italic, character.underline),
                (emphasis, emphasis, emphasis)
            );
        };
        let choose_cue = |editor: &mut Editor| {
            editor.key(Key::Num1, Modifiers::COMMAND | Modifiers::ALT);
        };
        choose_cue(&mut editor);
        assert_character(&editor.item, 0, "Times New Roman", 35, true);
        assert_character(&editor.item, 9, "Times New Roman", 35, true);
        editor.run(vec![egui::Event::Text("!".into())]);
        assert_eq!(editor.item.text, "Mixed text!\nMixed text");
        assert_character(&editor.item, 10, "Times New Roman", 35, true);
        editor.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(editor.item.text, body);
        assert_character(&editor.item, 9, "Times New Roman", 35, true);
        editor.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(editor.item.rich_text.as_ref(), Some(&authored));

        editor.move_caret(10);
        choose_cue(&mut editor);
        editor.key(Key::Enter, Modifiers::NONE);
        assert_eq!(editor.kind(1), speech);
        editor.run(vec![egui::Event::Text("Witness".into())]);
        assert_character(&editor.item, 11, "Helvetica", 42, false);
        let control = editor.item.rich_text.as_ref().unwrap();
        assert_eq!(control.format_at(19), authored.format_at(11));
        assert_eq!(
            control
                .fonts()
                .iter()
                .find(|span| span.range.contains(&19))
                .unwrap()
                .format
                .family,
            "Courier"
        );
        assert_character(&editor.item, 28, "Helvetica", 30, false);
        let (saved, reopened) = reopen_screenplay_item(&editor.item, Some(format.clone()));
        assert_eq!(saved.rich_text, editor.item.rich_text);
        assert_eq!(saved.script, editor.item.script);
        assert_eq!(reopened.as_ref(), Some(&format));

        let mut blank = Editor::new("", cue);
        blank.format = reopened.unwrap();
        choose_cue(&mut blank);
        blank.run(vec![egui::Event::Text("First".into())]);
        assert_character(&blank.item, 0, "Times New Roman", 35, true);
        #[cfg(target_os = "macos")]
        {
            let output = blank.run(Vec::new());
            let selected = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "First" => {
                        Some(&text.galley.job.sections[0].format)
                    }
                    _ => None,
                })
                .expect("typed script text");
            assert_eq!(
                selected.font_id.family,
                egui::FontFamily::Name("authored-font:Times New Roman:true:true".into())
            );
            assert!((selected.font_id.size - 35.0 * 2.0 / 3.0).abs() < 0.001);
            assert_ne!(selected.underline, egui::Stroke::NONE);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ssfi_t05_imported_delimiter_explicit_and_typed_runs() {
        use scribbler::{interchange::import_scrivener_with_warnings, project::Project};
        use sha2::{Digest, Sha256};
        use std::{fs, path::PathBuf};
        use uuid::Uuid;

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let emphasis = |rich: &RichText, at| {
            let format = rich.format_at(at);
            (format.bold, format.italic, format.underline)
        };

        for (marker, rtf_marker) in [("::", "::"), ("§»", r"\u167?\u187?")] {
            for italics_after in [false, true] {
                let temp = Fixture(
                    std::env::temp_dir().join(format!("scribbler-ssfi-t05-{}", Uuid::new_v4())),
                );
                let package = temp.0.join("Delimiter.scriv");
                let manifest = package.join("Delimiter.scrivx");
                let sidecar = package.join("Settings/scriptformat.xml");
                let [draft, manuscript, blank, research, trash] =
                    std::array::from_fn(|_| Uuid::new_v4());
                let content = package.join(format!("Files/Data/{manuscript}/content.rtf"));
                fs::create_dir_all(content.parent().unwrap()).unwrap();
                fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
                fs::write(&manifest, format!(
                    r#"<ScrivenerProject Version="2.0"><Binder><BinderItem UUID="{draft}" Type="DraftFolder"><Children>
                    <BinderItem UUID="{manuscript}" Type="Text"><Title>Manuscript</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
                    <BinderItem UUID="{blank}" Type="Text"><Title>Blank</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
                    </Children></BinderItem><BinderItem UUID="{research}" Type="ResearchFolder"/>
                    <BinderItem UUID="{trash}" Type="TrashFolder"/></Binder></ScrivenerProject>"#
                )).unwrap();
                let after = if italics_after { "Yes" } else { "No" };
                fs::write(&sidecar, format!(
                    r#"<ScrivenerScriptFormat Version="1.0"><Name>Studio Draft</Name><Units>Points</Units><ScriptElements>
                    <Element><Title>Cue</Title><ParagraphFormat><Indent>18</Indent></ParagraphFormat>
                    <CharacterFormat><Font Size="15">Times New Roman</Font><Bold>Yes</Bold><Italic>Yes</Italic><UnderlineStyle>Single</UnderlineStyle>
                    <AllCaps>Yes</AllCaps><StyleDelimiter>({marker})</StyleDelimiter><ItalicsAfter>{after}</ItalicsAfter></CharacterFormat>
                    </Element></ScriptElements></ScrivenerScriptFormat>"#
                )).unwrap();
                let rtf_line = format!(
                    r"\pard\li360 {{\f0\fs24 HEAD{rtf_marker}}}{{\f1\fs30\b Mixed{rtf_marker}lower}}"
                );
                fs::write(&content, format!(r"{{\rtf1\ansi\deff0{{\fonttbl{{\f0 Courier;}}{{\f1 Helvetica;}}}}{rtf_line}\par {rtf_line}}}")).unwrap();
                let source_hashes = || {
                    [&manifest, &sidecar, &content]
                        .map(|path| Sha256::digest(fs::read(path).unwrap()))
                };
                let hashes = source_hashes();
                let body = format!("HEAD{marker}Mixed{marker}lower");
                let role = Element::Custom(0);
                let checks = |rich: &RichText, typed: bool| {
                    let first = 4;
                    let suffix = first + marker.len();
                    let second = suffix + "Mixed".len();
                    for (at, _) in body.char_indices() {
                        let expected = if at < first {
                            (true, true, true)
                        } else if at < suffix
                            || (typed && (second..second + marker.len()).contains(&at))
                        {
                            (false, false, false)
                        } else {
                            (false, italics_after, false)
                        };
                        assert_eq!(emphasis(rich, at), expected, "byte {at}, typed {typed}");
                        let font = rich
                            .fonts()
                            .iter()
                            .find(|span| span.range.contains(&at))
                            .unwrap();
                        assert_eq!(
                            (font.format.family.as_str(), font.format.half_points),
                            ("Times New Roman", 30)
                        );
                    }
                };

                for (trial, path) in [&package, &manifest].into_iter().enumerate() {
                    let mut result = import_scrivener_with_warnings(path).unwrap();
                    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
                    let format = result.project.script_format.clone().unwrap();
                    let custom = format.custom_element(role).unwrap();
                    assert_eq!(custom.details.style_delimiter, marker);
                    assert_eq!(custom.details.italics_after_delimiter, italics_after);
                    assert!(format.all_caps(role));
                    let mut editor = Editor::new("", role);
                    editor.item = result.project.get(manuscript).unwrap().clone();
                    editor.format = format.clone();
                    let authored = editor.item.rich_text.clone().unwrap();
                    assert_eq!(editor.item.text, format!("{body}\n{body}"));
                    editor.run(Vec::new());
                    editor.move_caret(1);
                    editor.run(Vec::new());
                    assert_eq!(editor.kind(0), role);
                    assert_eq!(editor.kind(1), role);
                    assert_eq!(editor.item.rich_text.as_ref(), Some(&authored));
                    editor.key(Key::Num1, Modifiers::COMMAND | Modifiers::ALT);
                    let applied = editor.item.rich_text.as_ref().unwrap();
                    checks(applied, false);
                    let control = body.len() + 1;
                    assert_eq!(
                        applied.paragraph_style_at(control),
                        authored.paragraph_style_at(control)
                    );
                    assert_eq!(
                        applied
                            .fonts()
                            .iter()
                            .filter(|span| span.range.start >= control)
                            .collect::<Vec<_>>(),
                        authored
                            .fonts()
                            .iter()
                            .filter(|span| span.range.start >= control)
                            .collect::<Vec<_>>()
                    );
                    for (at, _) in body.char_indices() {
                        assert_eq!(
                            emphasis(applied, control + at),
                            emphasis(&authored, control + at)
                        );
                    }
                    *result.project.get_mut(manuscript).unwrap() = editor.item;

                    editor.item = result.project.get(blank).unwrap().clone();
                    editor.run(Vec::new());
                    editor.move_caret(0);
                    editor.key(Key::Num1, Modifiers::COMMAND | Modifiers::ALT);
                    for character in format!("head{marker}Mixed{marker}lower").chars() {
                        editor.run(vec![egui::Event::Text(character.to_string())]);
                        if editor.item.text.ends_with(marker) {
                            let rich = editor.item.rich_text.as_ref().unwrap();
                            assert_eq!(
                                emphasis(rich, editor.item.text.len() - marker.len()),
                                (false, false, false)
                            );
                        }
                    }
                    assert_eq!(editor.item.text, body);
                    assert_eq!(editor.caret(), body.chars().count());
                    checks(editor.item.rich_text.as_ref().unwrap(), true);
                    *result.project.get_mut(blank).unwrap() = editor.item;

                    let native = temp.0.join(format!("Trial-{trial}.project"));
                    result.project.write_new(&native).unwrap();
                    let reopened = Project::read(native).unwrap();
                    assert_eq!(reopened.script_format, Some(format.clone()));
                    assert_eq!(reopened.items, result.project.items);
                    checks(
                        reopened
                            .get(manuscript)
                            .unwrap()
                            .rich_text
                            .as_ref()
                            .unwrap(),
                        false,
                    );
                    checks(
                        reopened.get(blank).unwrap().rich_text.as_ref().unwrap(),
                        true,
                    );
                    assert_eq!(source_hashes(), hashes);
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ssfi_t11_imported_delimiter_editing_boundaries() {
        use scribbler::{interchange::import_scrivener_with_warnings, project::Project};
        use sha2::{Digest, Sha256};
        use std::{fs, path::PathBuf};
        use uuid::Uuid;

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let emphasis = |editor: &Editor, at| {
            let attr = editor.item.rich_text.as_ref().unwrap().format_at(at);
            (attr.bold, attr.italic, attr.underline)
        };
        let choose_cue = |editor: &mut Editor| {
            editor.key(Key::Num1, Modifiers::COMMAND | Modifiers::ALT);
        };
        let focus = |editor: &mut Editor, at| {
            editor.run(Vec::new());
            editor.move_caret(at);
        };
        let type_text = |editor: &mut Editor, text: &str| {
            for ch in text.chars() {
                editor.run(vec![egui::Event::Text(ch.to_string())]);
            }
        };
        let plain = (false, false, false);
        let italic = (false, true, false);
        let bold_italic_underline = (true, true, true);

        for marker in ["::", "🟠"] {
            let temp =
                Fixture(std::env::temp_dir().join(format!("scribbler-ssfi-t11-{}", Uuid::new_v4())));
            let package = temp.0.join("Boundary.scriv");
            let manifest = package.join("Boundary.scrivx");
            let sidecar = package.join("Settings/scriptformat.xml");
            let [draft, manuscript, research, trash] = std::array::from_fn(|_| Uuid::new_v4());
            let content = package.join(format!("Files/Data/{manuscript}/content.rtf"));
            fs::create_dir_all(content.parent().unwrap()).unwrap();
            fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
            fs::write(&manifest, format!(
                r#"<ScrivenerProject Version="2.0"><Binder><BinderItem UUID="{draft}" Type="DraftFolder"><Children>
                <BinderItem UUID="{manuscript}" Type="Text"><Title>Manuscript</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
                </Children></BinderItem><BinderItem UUID="{research}" Type="ResearchFolder"/>
                <BinderItem UUID="{trash}" Type="TrashFolder"/></Binder></ScrivenerProject>"#
            )).unwrap();
            fs::write(&sidecar, format!(
                r#"<ScrivenerScriptFormat Version="1.0"><Name>Studio Draft</Name><Units>Points</Units><ScriptElements>
                <Element><Title>Cue</Title><ParagraphFormat><Indent>18</Indent></ParagraphFormat>
                <CharacterFormat><Font Size="12">Courier</Font><Bold>Yes</Bold><Italic>Yes</Italic><UnderlineStyle>Single</UnderlineStyle>
                <AllCaps>Yes</AllCaps><StyleDelimiter>({marker})</StyleDelimiter><ItalicsAfter>Yes</ItalicsAfter></CharacterFormat>
                </Element></ScriptElements></ScrivenerScriptFormat>"#
            )).unwrap();
            fs::write(
                &content,
                r"{\rtf1\ansi\deff0{\fonttbl{\f0 Courier;}}\pard\li360 HEAD::{\b\i\ul Mixed}}",
            )
            .unwrap();
            let source_hashes = || {
                [&manifest, &sidecar, &content].map(|path| Sha256::digest(fs::read(path).unwrap()))
            };
            let hashes = source_hashes();

            for (trial, path) in [&package, &manifest].into_iter().enumerate() {
                let mut imported = import_scrivener_with_warnings(path).unwrap().project;
                let format = imported.script_format.clone().unwrap();
                let role = Element::Custom(0);
                assert_eq!(
                    format.custom_element(role).unwrap().details.style_delimiter,
                    marker
                );
                let make_editor = |body: &str| {
                    let mut editor = Editor::new(body, role);
                    editor.format = format.clone();
                    editor
                };
                if marker == "::" {
                    for (initial, expected) in [("", "::ABC"), ("\n", "\n::abc")] {
                        let mut editor = make_editor(initial);
                        focus(&mut editor, initial.len());
                        choose_cue(&mut editor);
                        type_text(&mut editor, "::abc");
                        assert_eq!(editor.item.text, expected);
                        for at in initial.len()..initial.len() + 2 {
                            assert_eq!(emphasis(&editor, at), plain);
                        }
                        for at in initial.len() + 2..expected.len() {
                            assert_eq!(emphasis(&editor, at), italic);
                        }
                    }
                }

                for suffix in ["Mixed", ""] {
                    let mut whole = make_editor("");
                    focus(&mut whole, 0);
                    choose_cue(&mut whole);
                    whole.run(vec![egui::Event::Paste(format!("head{marker}{suffix}"))]);
                    assert_eq!(whole.item.text, format!("HEAD{marker}{suffix}"));

                    let mut editor = make_editor("head\nControl");
                    focus(&mut editor, 0);
                    choose_cue(&mut editor);
                    let rich = editor.item.rich_text.as_mut().unwrap();
                    rich.apply(&editor.item.text, 5..12, FormatChange::Bold(true));
                    focus(&mut editor, 4);
                    let original = editor.item.clone();
                    editor.run(vec![egui::Event::Paste(format!("{marker}{suffix}"))]);
                    assert_eq!(editor.item.text, format!("HEAD{marker}{suffix}\nControl"));
                    let marker_emphasis = if suffix.is_empty() {
                        plain
                    } else {
                        bold_italic_underline
                    };
                    assert_eq!(emphasis(&editor, 4), marker_emphasis);
                    assert!(emphasis(&editor, editor.item.text.find("Control").unwrap()).0);
                    let pasted = editor.item.clone();
                    editor.key(Key::Z, Modifiers::COMMAND);
                    assert_eq!(editor.item.text, original.text);
                    assert_eq!(editor.item.rich_text, original.rich_text);
                    editor.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
                    assert_eq!(editor.item.text, pasted.text);
                    assert_eq!(editor.item.rich_text, pasted.rich_text);
                    type_text(&mut editor, "x");
                    assert_eq!(editor.item.text, format!("HEAD{marker}{suffix}x\nControl"));
                    let next_emphasis = if suffix.is_empty() { plain } else { italic };
                    assert_eq!(
                        emphasis(&editor, 4 + marker.len() + suffix.len()),
                        next_emphasis
                    );
                }

                if marker == "::" {
                    let mut editor = make_editor("");
                    editor.item = imported.get(manuscript).unwrap().clone();
                    focus(&mut editor, 6);
                    assert_eq!(editor.item.text, "HEAD::Mixed");
                    let original = editor.item.clone();
                    let mixed = emphasis(&editor, 6);
                    editor.key(Key::Backspace, Modifiers::NONE);
                    assert_eq!(editor.item.text, "HEAD:Mixed");
                    assert_eq!(emphasis(&editor, 5), mixed);
                    type_text(&mut editor, "x");
                    assert_eq!(editor.item.text, "HEAD:XMixed");
                    assert_eq!(emphasis(&editor, 6), mixed);
                    editor.key(Key::Z, Modifiers::COMMAND);
                    assert_eq!(editor.item.text, "HEAD:Mixed");
                    editor.key(Key::Z, Modifiers::COMMAND);
                    assert_eq!(editor.item.text, original.text);
                    assert_eq!(editor.item.rich_text, original.rich_text);
                    editor.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
                    assert_eq!(editor.item.text, "HEAD:Mixed");
                    assert_eq!(emphasis(&editor, 5), mixed);

                    type_text(&mut editor, "x");
                    assert_eq!(editor.item.text, "HEAD:XMixed");
                    assert_eq!(emphasis(&editor, 6), mixed);
                    *imported.get_mut(manuscript).unwrap() = editor.item;
                }
                let native = temp.0.join(format!("Trial-{trial}.project"));
                imported.write_new(&native).unwrap();
                let reopened = Project::read(native).unwrap();
                assert_eq!(reopened.script_format, Some(format));
                assert_eq!(reopened.items, imported.items);
                assert_eq!(source_hashes(), hashes);
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ssfi_t06_imported_font_resolution_reaches_the_editor() {
        use scribbler::{interchange::import_scrivener_with_warnings, project::Project};
        use sha2::{Digest, Sha256};
        use std::{fs, path::PathBuf};
        use uuid::Uuid;

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp =
            Fixture(std::env::temp_dir().join(format!("scribbler-ssfi-t06-{}", Uuid::new_v4())));
        let package = temp.0.join("Fonts.scriv");
        let manifest = package.join("Fonts.scrivx");
        let sidecar = package.join("Settings/scriptformat.xml");
        let [draft, manuscript, blank, research, trash] = std::array::from_fn(|_| Uuid::new_v4());
        let content = package.join(format!("Files/Data/{manuscript}/content.rtf"));
        fs::create_dir_all(content.parent().unwrap()).unwrap();
        fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        fs::write(&manifest, format!(
            r#"<ScrivenerProject Version="2.0"><Binder><BinderItem UUID="{draft}" Type="DraftFolder"><Children>
            <BinderItem UUID="{manuscript}" Type="Text"><Title>Manuscript</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
            <BinderItem UUID="{blank}" Type="Text"><Title>Blank</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
            </Children></BinderItem><BinderItem UUID="{research}" Type="ResearchFolder"/>
            <BinderItem UUID="{trash}" Type="TrashFolder"/></Binder></ScrivenerProject>"#
        )).unwrap();
        fs::write(&content, br"{\rtf1\ansi\deff0{\fonttbl{\f0 Helvetica;}}\f0\fs28\pard\li360 Witness\par\pard\li360 Control}").unwrap();
        let source_hashes =
            || [&manifest, &sidecar, &content].map(|p| Sha256::digest(fs::read(p).unwrap()));
        let assert_run = |item: &Item, range: std::ops::Range<usize>, family: &str, size, bold| {
            let rich = item.rich_text.as_ref().unwrap();
            for (at, _) in item.text[range.clone()].char_indices() {
                let at = range.start + at;
                let font = rich
                    .fonts()
                    .iter()
                    .find(|span| span.range.contains(&at))
                    .unwrap();
                assert_eq!(
                    (font.format.family.as_str(), font.format.half_points),
                    (family, size)
                );
                let character = rich.format_at(at);
                assert_eq!(
                    (character.bold, character.italic, character.underline),
                    (bold, bold, bold)
                );
            }
        };
        let cue = Element::Custom(0);
        let speech = Element::Custom(1);
        for (case, font_input) in [
            r#"<Font Size="19">Times New Roman</Font>"#,
            r#"<Font Size="19">Uninstalled Fixture Font B9899F</Font>"#,
            "",
            "<Font>Times New Roman</Font>",
            r#"<Font Name="Times New Roman" Size="19"/>"#,
            r#"<Font Size="0">Times New Roman</Font>"#,
        ]
        .into_iter()
        .enumerate()
        {
            fs::write(&sidecar, format!(
                r#"<ScrivenerScriptFormat Version="1.0"><Units>Points</Units><ScriptElements>
                <Element><Title>Cue</Title><ParagraphFormat><Indent>18</Indent></ParagraphFormat>
                <NextElement>Speech</NextElement><CharacterFormat>{font_input}<Bold>Yes</Bold><Italic>Yes</Italic>
                <UnderlineStyle>Single</UnderlineStyle></CharacterFormat></Element>
                <Element><Title>Speech</Title><ParagraphFormat><Indent>25</Indent></ParagraphFormat>
                <CharacterFormat><Font Size="17">Times New Roman</Font></CharacterFormat></Element>
                </ScriptElements></ScrivenerScriptFormat>"#
            )).unwrap();
            let hashes = source_hashes();
            for (trial, path) in [&package, &manifest].into_iter().enumerate() {
                let mut project = import_scrivener_with_warnings(path).unwrap().project;
                let format = project.script_format.clone().unwrap();
                let cue_style = &format.custom_element(cue).unwrap().details;
                let family = cue_style.font_family.as_deref().unwrap();
                let size = cue_style.font_size_half_points.unwrap();
                let mut editor = Editor::new("", cue);
                editor.item = project.get(manuscript).unwrap().clone();
                editor.format = format.clone();
                editor.run(Vec::new());
                editor.move_caret(4);
                assert_eq!((editor.kind(0), editor.kind(1)), (cue, cue));
                assert_run(&editor.item, 0..7, "Helvetica", 28, false);
                assert_run(&editor.item, 8..15, "Helvetica", 28, false);
                editor.key(Key::Num1, Modifiers::COMMAND | Modifiers::ALT);
                assert_run(&editor.item, 0..7, family, size, true);
                assert_run(&editor.item, 8..15, "Helvetica", 28, false);
                assert_eq!(
                    editor
                        .item
                        .rich_text
                        .as_ref()
                        .unwrap()
                        .paragraph_style_at(0),
                    Some(format.paragraph_format(cue))
                );
                *project.get_mut(manuscript).unwrap() = editor.item;

                editor.item = project.get(blank).unwrap().clone();
                editor.run(Vec::new());
                editor.move_caret(0);
                editor.key(Key::Num1, Modifiers::COMMAND | Modifiers::ALT);
                editor.run(vec![egui::Event::Text("Cue".into())]);
                editor.key(Key::Enter, Modifiers::NONE);
                editor.run(vec![egui::Event::Text("Speech".into())]);
                assert_eq!(editor.item.text, "Cue\nSpeech");
                assert_eq!((editor.kind(0), editor.kind(1)), (cue, speech));
                assert_run(&editor.item, 0..3, family, size, true);
                assert_run(&editor.item, 4..10, "Times New Roman", 34, false);
                *project.get_mut(blank).unwrap() = editor.item;
                let native = temp.0.join(format!("Trial-{case}-{trial}.project"));
                project.write_new(&native).unwrap();
                let reopened = Project::read(native).unwrap();
                assert_eq!(reopened.script_format, project.script_format);
                assert_eq!(reopened.items, project.items);
                assert_eq!(source_hashes(), hashes);
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ssfi_t07_imported_role_foreground_preserves_authored_runs() {
        use scribbler::{
            interchange::import_scrivener_with_warnings, project::Project, rich_text::TextColor,
        };
        use sha2::{Digest, Sha256};
        use std::{fs, path::PathBuf};
        use uuid::Uuid;

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp =
            Fixture(std::env::temp_dir().join(format!("scribbler-ssfi-t07-{}", Uuid::new_v4())));
        let package = temp.0.join("Color.scriv");
        let manifest = package.join("Color.scrivx");
        let sidecar = package.join("Settings/scriptformat.xml");
        let [draft, manuscript, blank, research, trash] = std::array::from_fn(|_| Uuid::new_v4());
        let content = package.join(format!("Files/Data/{manuscript}/content.rtf"));
        fs::create_dir_all(content.parent().unwrap()).unwrap();
        fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        fs::write(&manifest, format!(
            r#"<ScrivenerProject Version="2.0"><Binder><BinderItem UUID="{draft}" Type="DraftFolder"><Children>
            <BinderItem UUID="{manuscript}" Type="Text"><Title>Manuscript</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
            <BinderItem UUID="{blank}" Type="Text"><Title>Blank</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
            </Children></BinderItem><BinderItem UUID="{research}" Type="ResearchFolder"/>
            <BinderItem UUID="{trash}" Type="TrashFolder"/></Binder></ScrivenerProject>"#
        )).unwrap();
        fs::write(&content, br"{\rtf1\ansi{\colortbl;\red0\green0\blue255;\red128\green0\blue128;}\pard\li360 {\cf1 Cue}{\cf2 ::Tail}\par\pard\li360 {\cf1 Cue}{\cf2 ::Tail}}").unwrap();
        let hashes =
            || [&manifest, &sidecar, &content].map(|p| Sha256::digest(fs::read(p).unwrap()));
        let pink = TextColor::rgb(204, 51, 102);
        let manual = Some(TextColor::rgb(0, 128, 128));
        let cue = Element::Custom(0);
        let body = Element::Custom(1);
        let check = |item: &Item, range: std::ops::Range<usize>, expected| {
            let rich = item.rich_text.as_ref().unwrap();
            for at in range {
                assert_eq!(
                    rich.format_at(at).foreground,
                    expected,
                    "byte {at} in {:?}",
                    item.text
                );
            }
        };
        for (case, colored) in [true, false].into_iter().enumerate() {
            let color = if colored {
                "<TextColor>0.8 0.2 0.4</TextColor>"
            } else {
                ""
            };
            fs::write(&sidecar, format!(
                r#"<ScrivenerScriptFormat Version="1.0"><Units>Points</Units><ScriptElements>
                <Element><Title>Cue</Title><ParagraphFormat><Indent>18</Indent></ParagraphFormat><NextElement>Body</NextElement>
                <CharacterFormat>{color}<StyleDelimiter>(::)</StyleDelimiter><ItalicsAfter>Yes</ItalicsAfter></CharacterFormat></Element>
                <Element><Title>Body</Title><ParagraphFormat><Indent>25</Indent></ParagraphFormat></Element>
                </ScriptElements></ScrivenerScriptFormat>"#
            )).unwrap();
            let source = hashes();
            for (trial, path) in [&package, &manifest].into_iter().enumerate() {
                let imported = import_scrivener_with_warnings(path).unwrap();
                assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
                let mut project = imported.project;
                let format = project.script_format.clone().unwrap();
                assert_eq!(
                    format.custom_element(cue).unwrap().details.foreground,
                    colored.then_some(pink)
                );
                assert_eq!(
                    format.custom_element(body).unwrap().details.foreground,
                    None
                );
                let mut editor = Editor::new("", cue);
                editor.item = project.get(manuscript).unwrap().clone();
                editor.format = format;
                editor.run(Vec::new());
                editor.move_caret(1);
                assert_eq!((editor.kind(0), editor.kind(1)), (cue, cue));
                let imported = editor.item.rich_text.as_ref().unwrap();
                let blue = imported.format_at(0).foreground;
                let purple = imported.format_at(3).foreground;
                assert!(
                    blue.is_some_and(|color| color.blue > color.red && color.blue > color.green)
                );
                assert!(
                    purple.is_some_and(|color| color.red > color.green && color.blue > color.green)
                );
                assert_ne!(blue, purple);
                for start in [0, 10] {
                    check(&editor.item, start..start + 3, blue);
                    check(&editor.item, start + 3..start + 9, purple);
                }
                if colored {
                    editor.key(Key::Num1, Modifiers::ALT | Modifiers::COMMAND);
                    check(&editor.item, 0..9, Some(pink));
                    check(&editor.item, 10..13, blue);
                    check(&editor.item, 13..19, purple);
                } else {
                    editor.item.rich_text.as_mut().unwrap().apply(
                        &editor.item.text,
                        13..19,
                        FormatChange::Foreground(manual),
                    );
                }
                editor.move_caret(19);
                editor.key(Key::Num2, Modifiers::ALT | Modifiers::COMMAND);
                assert_eq!(editor.kind(1), body);
                editor.run(vec![egui::Event::Text("!".into())]);
                check(&editor.item, 10..13, blue);
                check(&editor.item, 13..19, if colored { purple } else { manual });
                check(&editor.item, 19..20, if colored { None } else { manual });
                *project.get_mut(manuscript).unwrap() = editor.item;

                if colored {
                    editor.item = project.get(blank).unwrap().clone();
                    editor.run(Vec::new());
                    editor.move_caret(0);
                    editor.key(Key::Num1, Modifiers::ALT | Modifiers::COMMAND);
                    for character in "cue::tail".chars() {
                        editor.run(vec![egui::Event::Text(character.to_string())]);
                    }
                    check(&editor.item, 0..9, Some(pink));
                    let rich = editor.item.rich_text.as_ref().unwrap();
                    assert!(!rich.format_at(3).italic);
                    assert!(rich.format_at(5).italic);
                    editor.key(Key::Enter, Modifiers::NONE);
                    editor.run(vec![egui::Event::Text("Body".into())]);
                    assert_eq!(editor.item.text, "cue::tail\nBody");
                    assert_eq!(editor.kind(1), body);
                    check(&editor.item, 0..9, Some(pink));
                    check(&editor.item, 10..14, None);
                    *project.get_mut(blank).unwrap() = editor.item;
                }

                let native = temp.0.join(format!("Trial-{case}-{trial}.project"));
                project.write_new(&native).unwrap();
                let reopened = Project::read(native).unwrap();
                assert_eq!(reopened.script_format, project.script_format);
                assert_eq!(reopened.items, project.items);
                assert_eq!(hashes(), source);
            }
        }
    }

    #[test]
    fn ssfi_t09_role_application_and_return_preserve_logical_writing_directions() {
        use WritingDirection::{LeftToRight, Natural, RightToLeft};
        use scribbler::rich_text::{CharacterFormat, ParagraphAlignment, ParagraphFormat};
        use scribbler::scriptwriting::{CustomElement, ElementFormat};

        let cue = Element::Custom(0);
        let body = Element::Custom(1);
        let format = ScriptFormat::custom(
            "Bidi".into(),
            [
                (0, "Cue", 360, ParagraphAlignment::Left, RightToLeft),
                (1, "Body", 720, ParagraphAlignment::Right, LeftToRight),
            ]
            .into_iter()
            .map(
                |(id, label, left_inset_twips, alignment, writing_direction)| CustomElement {
                    id,
                    label: label.into(),
                    shortcut: None,
                    rules: ElementFormat::new(0, false, body, body),
                    paragraph: ParagraphFormat {
                        left_inset_twips,
                        alignment,
                        writing_direction,
                        ..Default::default()
                    },
                    details: Default::default(),
                },
            )
            .collect(),
        ).unwrap();

        let witness = "LAT 12 אבג (45) END";
        for authored in [Natural, LeftToRight, RightToLeft] {
            for (role, key, direction) in [
                (cue, Key::Num1, RightToLeft),
                (body, Key::Num2, LeftToRight),
            ] {
                let mut editor = Editor::new(witness, cue);
                editor.format = format.clone();
                let mut rich = RichText::default();
                rich.apply(
                    witness,
                    "LAT 12 ".len().."LAT 12 אבג".len(),
                    FormatChange::Set(CharacterFormat {
                        writing_direction: RightToLeft,
                        ..Default::default()
                    }),
                );
                let mut style = format.paragraph_format(cue);
                style.writing_direction = authored;
                rich.apply_paragraph_style(0, style);
                editor.item.rich_text = Some(rich);
                editor.move_caret(3);
                editor.key(key, Modifiers::ALT | Modifiers::COMMAND);
                let rich = editor.item.rich_text.as_ref().unwrap();
                let applied = rich.paragraph_style_at(0).unwrap();
                assert_eq!(
                    applied.writing_direction,
                    if authored == Natural {
                        direction
                    } else {
                        authored
                    }
                );
                assert_eq!(applied.alignment, format.paragraph_format(role).alignment);
                assert_eq!(
                    rich.format_at("LAT 12 ".len()).writing_direction,
                    RightToLeft
                );
                assert_eq!(editor.item.text, witness);
                assert_eq!(editor.caret(), 3);
                let (item, loaded) = reopen_screenplay_item(&editor.item, Some(format.clone()));
                assert_eq!(item.rich_text, editor.item.rich_text);
                assert_eq!(loaded.as_ref(), Some(&format));
            }
        }
        let mut editor = Editor::new("", cue);
        editor.format = format.clone();
        editor.key(Key::Num1, Modifiers::ALT | Modifiers::COMMAND);
        editor.run(vec![egui::Event::Text(witness.into())]);
        editor.key(Key::Enter, Modifiers::NONE);
        editor.run(vec![egui::Event::Text(witness.into())]);
        assert_eq!(editor.item.text, format!("{witness}\n{witness}"));
        assert_eq!(editor.kind(1), body);
        let rich = editor.item.rich_text.as_ref().unwrap();
        assert_eq!(
            rich.paragraph_style_at(0).unwrap().writing_direction,
            RightToLeft
        );
        assert_eq!(
            rich.paragraph_style_at(witness.len() + 1)
                .unwrap()
                .writing_direction,
            LeftToRight
        );
    }

    #[test]
    fn ssfi_t09_bidi_layout_editing_and_copy_use_logical_indices() {
        use egui::text::{CCursor, CCursorRange};
        use scribbler::rich_text::{CharacterFormat, ParagraphFormat};

        let context = egui::Context::default();
        super::super::rich_view::install_fonts(&context);
        let witness = "LAT 12 אבג (45) END";
        let manuscript = format!("{witness}\n{witness}");
        let mut rich = RichText::default();
        rich.apply_paragraph_style(
            0,
            ParagraphFormat {
                writing_direction: WritingDirection::RightToLeft,
                left_inset_twips: 360,
                ..Default::default()
            },
        );
        rich.apply_paragraph_style(
            witness.len() + 1,
            ParagraphFormat {
                writing_direction: WritingDirection::LeftToRight,
                left_inset_twips: 720,
                ..Default::default()
            },
        );
        rich.apply(
            &manuscript,
            "LAT 12 ".len().."LAT 12 אבג".len(),
            FormatChange::Set(CharacterFormat {
                writing_direction: WritingDirection::RightToLeft,
                ..Default::default()
            }),
        );
        let render = |text: &str, rich: &RichText, width| {
            let mut result = None;
            let _ = context.run_ui(Default::default(), |ui| {
                let document = ScriptDocument::from_body(text);
                let mut job = script_layout(
                    ui,
                    text,
                    &document,
                    &ScriptFormat::default(),
                    Some(rich),
                    width,
                );
                job.wrap.max_width = width;
                assert!(
                    ui.fonts_mut(|fonts| fonts.has_glyphs(&job.sections[0].format.font_id, "אבג"))
                );
                result = Some(ui.fonts_mut(|fonts| fonts.layout_job(job)));
            });
            result.unwrap()
        };
        let visual_text = |row: &egui::epaint::text::Row| -> String {
            row.visual_glyph_indices()
                .map(|index| row.glyphs[index].chr)
                .collect()
        };
        let galley = render(&manuscript, &rich, 720.0);
        assert_eq!(galley.text(), manuscript);
        assert_eq!(galley.rows.len(), 2);
        assert_eq!(visual_text(&galley.rows[0]), "END )45( גבא LAT 12");
        assert_eq!(visual_text(&galley.rows[1]), "LAT 12 )45( גבא END");
        assert_eq!(galley.rows[0].text(), witness);
        assert!(galley.rows[0].glyphs[0].pos.x > galley.rows[0].glyphs[15].pos.x);
        assert_ne!(
            galley.rows[0].rect_without_leading_space().left(),
            galley.rows[1].rect_without_leading_space().left(),
        );

        let caret = CCursor::new(8);
        let rect = galley.pos_from_cursor(caret);
        let left = galley.cursor_left_one_character(&caret);
        let right = galley.cursor_right_one_character(&caret);
        assert_eq!(left.index, 9);
        assert_eq!(right.index, 7);
        assert!(galley.pos_from_cursor(left).min.x < rect.min.x);
        assert!(galley.pos_from_cursor(right).min.x > rect.min.x);
        let a = &galley.rows[0].glyphs[7];
        let x = galley.rows[0].pos.x + a.pos.x;
        let y = galley.rows[0].rect().center().y;
        let hit = galley.cursor_from_pos(egui::vec2(x + a.advance_width * 0.25, y));
        assert_eq!(hit.index, 8);
        assert_eq!(galley.pos_from_cursor(hit).min.x, x);

        let selection = CCursorRange::two(CCursor::new(8), CCursor::new(13));
        let selected_text = selection.slice_str(&manuscript);
        assert_eq!(selected_text, "בג (4");
        let mut selected_galley = galley.clone();
        let mut selection_rectangles = Vec::new();
        egui::text_selection::visuals::paint_text_selection(
            &mut selected_galley,
            &egui::Visuals::default(),
            &selection,
            Some(&mut selection_rectangles),
        );
        assert_eq!(selection_rectangles.len(), 2);
        assert!(selection_rectangles.iter().all(|rect| rect.row == 0));
        let wrapped = render(&manuscript, &rich, 130.0);
        assert!(wrapped.rows.len() > 2);
        assert_eq!(wrapped.text(), manuscript);
        assert_eq!(
            wrapped
                .rows
                .iter()
                .flat_map(|row| {
                    row.glyphs
                        .iter()
                        .map(|glyph| glyph.chr)
                        .chain(row.ends_with_newline.then_some('\n'))
                })
                .collect::<String>(),
            manuscript,
        );
        assert!(
            wrapped
                .rows
                .iter()
                .any(|row| row.is_bidirectional() && !row.ends_with_newline)
        );

        // A directional embedding can reverse the placement of two individually LTR runs.
        let inline = "AB 12 CD EF";
        let mut inline_rich = RichText::default();
        inline_rich.apply(
            inline,
            3..8,
            FormatChange::Set(CharacterFormat {
                writing_direction: WritingDirection::RightToLeft,
                ..Default::default()
            }),
        );
        assert_eq!(
            visual_text(&render(inline, &inline_rich, 720.0).rows[0]),
            "AB CD 12 EF"
        );

        let mut editor = Editor::new(&manuscript, Element::Action);
        super::super::rich_view::install_fonts(&editor.ctx);
        editor.item.rich_text = Some(rich);
        editor.move_caret(8);
        let _ = editor.key(Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(editor.caret(), 9);
        let mut state = TextEdit::load_state(&editor.ctx, editor.id()).unwrap();
        state.cursor.set_char_range(Some(selection));
        state.store(&editor.ctx, editor.id());
        let output = editor.run(vec![egui::Event::Copy]);
        assert!(output.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::CopyText(text) if text == selected_text)
        }));
        assert_eq!(editor.item.text, manuscript);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ssfi_t13_joined_script_layout_and_logical_ranges() {
        use egui::text::{CCursor, CCursorRange};
        use scribbler::rich_text::{ParagraphFormat, TextColor};

        let context = egui::Context::default();
        super::super::rich_view::install_fonts(&context);
        let mut fonts = egui::FontDefinitions::default();
        let arial = egui::FontFamily::Name("t13-arial".into());
        fonts.font_data.insert(
            "t13-arial".into(),
            std::sync::Arc::new(egui::FontData::from_owned(
                std::fs::read("/System/Library/Fonts/Supplemental/Arial.ttf").unwrap(),
            )),
        );
        fonts
            .families
            .insert(arial.clone(), vec!["t13-arial".into()]);
        let fallback = egui::FontFamily::Name("t13-fallback".into());
        fonts.families.insert(
            fallback.clone(),
            vec!["Ubuntu-Light".into(), "t13-arial".into()],
        );
        let bold = egui::FontFamily::Name("t13-arial-bold".into());
        fonts.font_data.insert(
            "t13-arial-bold".into(),
            std::sync::Arc::new(egui::FontData::from_owned(
                std::fs::read("/System/Library/Fonts/Supplemental/Arial Bold.ttf").unwrap(),
            )),
        );
        fonts
            .families
            .insert(bold.clone(), vec!["t13-arial-bold".into()]);
        context.set_fonts(fonts);
        let render = |text: &str,
                      rich: &RichText,
                      width,
                      script,
                      another_font: Option<&egui::FontFamily>| {
            let mut result = None;
            let _ = context.run_ui(Default::default(), |ui| {
                let mut job = if script {
                    script_layout(
                        ui,
                        text,
                        &ScriptDocument::from_body(text),
                        &ScriptFormat::default(),
                        Some(rich),
                        width,
                    )
                } else {
                    let mut job =
                        super::super::rich_view::document_layout(ui, text, Some(rich), width);
                    super::super::rich_view::layout_paragraphs(
                        ui,
                        &mut job,
                        rich.paragraph_styles()
                            .iter()
                            .map(|style| (style.start, style.format.clone(), false)),
                    );
                    job
                };
                job.wrap.max_width = width;
                for section in &mut job.sections {
                    let family = another_font
                        .filter(|_| section.byte_range.start > 0)
                        .unwrap_or(&arial);
                    section.format.font_id = FontId::new(24.0, family.clone());
                }
                result = Some(ui.fonts_mut(|fonts| fonts.layout_job(job)));
            });
            result.unwrap()
        };
        let plain = RichText::default();
        let width = 800.0;
        let render_plain = |text| render(text, &plain, width, false, None);
        let quad_count = |row: &egui::epaint::text::Row| row.visuals.glyph_vertex_range.len() / 4;

        let ligature = render_plain("لا");
        assert_eq!(ligature.text(), "لا");
        assert_eq!(ligature.rows[0].text(), "لا");
        assert_eq!(quad_count(&ligature.rows[0]), 1);
        assert_eq!(quad_count(&render_plain("ل ا").rows[0]), 2);
        let x = |index| ligature.pos_from_cursor(CCursor::new(index)).min.x;
        assert!(x(0) > x(1) && x(1) > x(2));
        assert_eq!(
            ligature.cursor_left_one_character(&CCursor::new(0)).index,
            1
        );
        assert_eq!(
            ligature.cursor_left_one_character(&CCursor::new(1)).index,
            2
        );
        let hit = ligature.cursor_from_pos(egui::vec2(x(1), ligature.rows[0].rect().center().y));
        assert_eq!(hit.index, 1);
        let selection = CCursorRange::two(CCursor::new(1), CCursor::new(2));
        assert_eq!(selection.slice_str(ligature.text()), "ا");
        let bounds = ligature.rows[0].bidi_selection_spans(1..2);
        assert_eq!(bounds, vec![x(2)..x(1)]);

        let marked = render_plain("بَ");
        let mark_x = |index| marked.pos_from_cursor(CCursor::new(index)).min.x;
        assert_eq!(quad_count(&marked.rows[0]), 2);
        assert_eq!(mark_x(1), mark_x(2));
        let unmarked_advance = render_plain("ب").rows[0].glyphs[0].advance_width;
        assert_eq!(marked.rows[0].glyphs[0].advance_width, unmarked_advance);
        assert_eq!(marked.rows[0].glyphs[1].advance_width, 0.0);
        let row = &marked.rows[0];
        let mark_left = row.visuals.mesh.vertices[row.glyphs[1].first_vertex as usize]
            .pos
            .x;
        assert!(mark_left > row.glyphs[0].pos.x && mark_left < row.glyphs[0].max_x());

        let isolated = render_plain("ب ب ب");
        let joined = render_plain("ببب");
        let advance =
            |galley: &egui::Galley, index: usize| galley.rows[0].glyphs[index].advance_width;
        assert_ne!(advance(&joined, 1), advance(&isolated, 2));
        let pair = render_plain("بب");
        let non_joiner = render_plain("ب\u{200c}ب");
        let joiner = render_plain("ب\u{200d}ب");
        assert_ne!(advance(&pair, 0), advance(&non_joiner, 0));
        assert_eq!(advance(&pair, 0), advance(&joiner, 0));
        assert_eq!(advance(&pair, 1), advance(&joiner, 2));
        assert_eq!(advance(&joiner, 1), 0.0);
        assert_eq!(advance(&non_joiner, 1), 0.0);

        let mut color = RichText::default();
        color.apply(
            "ببب",
            "ب".len().."بب".len(),
            FormatChange::Foreground(Some(TextColor::rgb(221, 70, 80))),
        );
        let colored = render("ببب", &color, width, false, None);
        assert_eq!(advance(&colored, 1), advance(&joined, 1));
        assert!(
            colored.rows[0]
                .visuals
                .mesh
                .vertices
                .iter()
                .any(|vertex| { vertex.color == egui::Color32::from_rgb(221, 70, 80) })
        );
        let foreground = TextColor::rgb(221, 70, 80);
        let display_color = egui::Color32::from_rgb(221, 70, 80);
        let mut mark_color = RichText::default();
        mark_color.apply(
            "بَ",
            "ب".len().."بَ".len(),
            FormatChange::Foreground(Some(foreground)),
        );
        let colored_mark = render("بَ", &mark_color, width, false, None);
        let row = &colored_mark.rows[0];
        assert_ne!(
            row.visuals.mesh.vertices[row.glyphs[0].first_vertex as usize].color,
            display_color
        );
        assert_eq!(
            row.visuals.mesh.vertices[row.glyphs[1].first_vertex as usize].color,
            display_color
        );
        let mut ligature_color = RichText::default();
        ligature_color.apply(
            "لا",
            0.."ل".len(),
            FormatChange::Foreground(Some(foreground)),
        );
        let colored_ligature = render("لا", &ligature_color, width, false, None);
        let row = &colored_ligature.rows[0];
        assert_eq!(quad_count(row), 1);
        assert_eq!(
            row.visuals.mesh.vertices[row.glyphs[0].first_vertex as usize].color,
            display_color
        );
        let split_ligature = render("لا", &ligature_color, width, false, Some(&bold));
        assert_eq!(
            quad_count(&split_ligature.rows[0]), 2,
            "sections={:?}, slots={:?}",
            split_ligature.job.sections,
            split_ligature.rows[0].glyphs,
        );
        let changed_face = render("ببب", &color, width, false, Some(&bold));
        assert_eq!(changed_face.rows[0].text(), "ببب");
        assert_eq!(advance(&changed_face, 0), advance(&joined, 0));
        assert_eq!(quad_count(&changed_face.rows[0]), 3);
        let used_fallback = render("ببب", &color, width, false, Some(&fallback));
        assert_eq!(used_fallback.rows[0].text(), "ببب");
        for index in 0..3 {
            assert_eq!(advance(&used_fallback, index), advance(&joined, index));
        }

        let text = "LAT 12 (ببب لا بَ), END";
        for direction in [WritingDirection::LeftToRight, WritingDirection::RightToLeft] {
            let mut rich = RichText::default();
            rich.apply_paragraph_style(
                0,
                ParagraphFormat {
                    writing_direction: direction,
                    ..Default::default()
                },
            );
            for script in [false, true] {
                let wide = render(text, &rich, width, script, None);
                let narrow = render(text, &rich, 22.0, script, None);
                assert_eq!(wide.rows.len(), 1);
                assert_eq!(
                    wide.rows[0].paragraph_is_rtl(),
                    direction == WritingDirection::RightToLeft,
                );
                assert!(narrow.rows.len() > 1);
                assert_eq!(
                    narrow.rows.iter().map(|row| row.text()).collect::<String>(),
                    text
                );
                assert!(narrow.rows.iter().any(|row| row.text().contains("لا")));
                assert!(narrow.rows.iter().any(|row| row.text().contains("بَ")));
                assert_eq!(wide.text(), narrow.text());
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ssfi_t13_joined_script_editor_copy_delete_undo_and_reopen() {
        use egui::text::{CCursor, CCursorRange};
        use scribbler::{project::Project, rich_text::TextColor};

        let text = "لا بَ ببب LAT 12.";
        let mut editor = Editor::new(text, Element::Action);
        super::super::rich_view::install_fonts(&editor.ctx);
        let mut rich = RichText::default();
        rich.apply(
            text,
            0.."لا بَ".len(),
            FormatChange::Foreground(Some(TextColor::rgb(160, 32, 48))),
        );
        editor.item.rich_text = Some(rich.clone());
        editor.run(Vec::new());
        editor.move_caret(0);
        editor.key(Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(editor.caret(), 1);
        let mut state = TextEdit::load_state(&editor.ctx, editor.id()).unwrap();
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(1))));
        state.store(&editor.ctx, editor.id());
        let copied = editor.run(vec![egui::Event::Copy]);
        assert!(copied.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::CopyText(text) if text == "ل")
        }));
        editor.key(Key::Backspace, Modifiers::NONE);
        assert_eq!(editor.item.text, "ا بَ ببب LAT 12.");
        editor.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(editor.item.text, text);
        assert_eq!(
            editor.item.rich_text.as_ref().unwrap().spans(),
            rich.spans()
        );

        let path =
            std::env::temp_dir().join(format!("scribbler-t13-{}.scribbler", uuid::Uuid::new_v4()));
        let mut project = Project::new("Joined text");
        project.items[0].children[0] = editor.item.clone();
        project.write(&path).unwrap();
        let loaded = Project::read(&path);
        std::fs::remove_file(path).unwrap();
        let reopened = loaded.unwrap().items[0].children.remove(0);
        assert_eq!(reopened.text, text);
        assert_eq!(reopened.rich_text.as_ref().unwrap().spans(), rich.spans());
        editor.item = reopened;
        let rendered = editor.run(Vec::new());
        assert!(rendered.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text_shape) if text_shape.galley.text() == text)
        }));
    }

    #[test]
    fn script_element_transitions_a04_duplicate_style_commands_follow_picker() {
        for (first, authored, tab_target, return_target) in [
            (
                Element::Action,
                Element::Dialogue,
                Element::Character,
                Element::Scene,
            ),
            (
                Element::Dialogue,
                Element::Action,
                Element::Scene,
                Element::Character,
            ),
        ] {
            for (key, target) in [(Key::Tab, tab_target), (Key::Enter, return_target)] {
                for (before, after) in [
                    ("Before\nWitness line", "Before\nWitness line\n"),
                    (
                        "Before\nWitness line\nAfter",
                        "Before\nWitness line\n\nAfter",
                    ),
                ] {
                    let mut editor = Editor::new(before, Element::GeneralText);
                    let action = editor.format.element_mut(Element::Action);
                    action.indent = 4;
                    action.space_before_twips = 0;
                    action.tab_after_text = Some(Element::Character);
                    action.enter = Element::Scene;
                    let dialogue = editor.format.element_mut(Element::Dialogue);
                    dialogue.indent = 4;
                    dialogue.tab_after_text = Some(Element::Scene);
                    dialogue.enter = Element::Character;
                    if first == Element::Dialogue {
                        assert!(editor.format.move_element(4, 1));
                    }
                    let witness_start = "Before\n".len();
                    let witness_end = "Before\nWitness line".len();
                    editor
                        .item
                        .script
                        .as_mut()
                        .unwrap()
                        .set_kind(1, authored, before);
                    apply_element_style(
                        &mut editor.item.rich_text,
                        before,
                        witness_start,
                        authored,
                        &editor.format,
                    );

                    editor.move_caret(1);
                    editor.run(Vec::new());
                    editor.move_caret(witness_end);
                    let label = format!("{} ▾", first.label());
                    assert!(editor.run(Vec::new()).shapes.into_iter().any(|shape| {
                        matches!(shape.shape, egui::Shape::Text(text) if text.galley.text().trim() == label)
                    }), "Missing {label} before {key:?}");
                    assert_eq!(
                        editor.kind(1),
                        authored,
                        "Idle classification must preserve the role"
                    );

                    editor.key(key, Modifiers::NONE);
                    assert_eq!(editor.caret(), witness_end + 1);
                    let (saved, _) =
                        reopen_screenplay_item(&editor.item, Some(editor.format.clone()));
                    assert_eq!(saved.text, after);
                    let script = saved.script.as_ref().unwrap();
                    assert_eq!(script.kind(1), authored);
                    assert_eq!(script.kind(2), target, "{first:?} must drive {key:?}");
                    assert_eq!(
                        saved
                            .rich_text
                            .as_ref()
                            .unwrap()
                            .paragraph_style_at(witness_end + 1),
                        Some(editor.format.paragraph_format(target))
                    );
                }
            }
        }
    }

    #[test]
    fn script_element_transitions_a04_duplicate_style_tab_uses_caret_relative_rule() {
        for (position, expected, settled) in [
            (0, "[empty action]Witness line", 14),
            (7, "Witness[typed action] line", 21),
        ] {
            let text = "Witness line";
            let mut editor = Editor::new(text, Element::Dialogue);
            for (element, empty, typed) in [
                (Element::Action, "[empty action]", "[typed action]"),
                (Element::Dialogue, "[empty dialogue]", "[typed dialogue]"),
            ] {
                let rules = editor.format.element_mut(element);
                rules.indent = 4;
                rules.space_before_twips = 0;
                rules.empty_tab_action = Some(EmptyTabAction::Insert);
                rules.empty_tab_insert = empty.into();
                rules.populated_tab_insert = typed.into();
            }
            apply_element_style(
                &mut editor.item.rich_text,
                text,
                0,
                Element::Dialogue,
                &editor.format,
            );

            editor.move_caret(position);
            editor.key(Key::Tab, Modifiers::NONE);
            assert_eq!(editor.item.text, expected);
            assert_eq!(editor.caret(), settled);
            assert_eq!(editor.kind(0), Element::Dialogue);
        }
    }

    #[test]
    fn script_element_transitions_a04_builtin_screenplay_spacing_and_legacy_roles() {
        let before = "Before\nWitness line";
        let start = "Before\n".len();
        let assert_footer = |editor: &mut Editor, kind: Element| {
            editor.move_caret(1);
            editor.run(Vec::new());
            editor.move_caret(before.len());
            let label = format!("{} ▾", kind.label());
            assert!(editor.run(Vec::new()).shapes.into_iter().any(|shape| {
                matches!(shape.shape, egui::Shape::Text(text) if text.galley.text().trim() == label)
            }), "Missing {label}");
        };
        for (kind, spacing, tab_target) in [
            (Element::Scene, 480, Element::Action),
            (Element::Action, 240, Element::Character),
        ] {
            let mut fresh = Editor::new(before, Element::GeneralText);
            fresh
                .item
                .script
                .as_mut()
                .unwrap()
                .set_kind(1, kind, before);
            apply_element_style(
                &mut fresh.item.rich_text,
                before,
                start,
                kind,
                &fresh.format,
            );
            assert_eq!(
                fresh
                    .item
                    .rich_text
                    .as_ref()
                    .unwrap()
                    .paragraph_style_at(start)
                    .unwrap()
                    .space_before_twips,
                spacing
            );
            assert_footer(&mut fresh, kind);

            let mut legacy = serde_json::to_value(&fresh.format).unwrap();
            legacy.as_object_mut().unwrap().remove("shot");
            legacy["order"] = serde_json::to_value(Element::ALL).unwrap();
            for rules in legacy["elements"].as_array_mut().unwrap() {
                rules["tab_after_text"] = serde_json::Value::Null;
            }
            for index in [0, 1] {
                let rules = &mut legacy["elements"][index];
                rules["space_before_twips"] = 0.into();
                rules["populated_tab_insert"] = "".into();
            }
            legacy["elements"][2]["tab"] = "dialogue".into();
            let old: ScriptFormat = serde_json::from_value(legacy).unwrap();
            for format in [None, Some(old.clone())] {
                for (key, target) in [(Key::Tab, tab_target), (Key::Enter, Element::Action)] {
                    let mut editor = Editor::new(before, Element::GeneralText);
                    editor
                        .item
                        .script
                        .as_mut()
                        .unwrap()
                        .set_kind(1, kind, before);
                    apply_element_style(&mut editor.item.rich_text, before, start, kind, &old);
                    let (reopened, loaded_format) =
                        reopen_screenplay_item(&editor.item, format.clone());
                    editor.item = reopened;
                    editor.format = loaded_format.unwrap_or_default();
                    assert_footer(&mut editor, kind);
                    editor.key(key, Modifiers::NONE);

                    let (saved, _) = reopen_screenplay_item(&editor.item, format.clone());
                    assert_eq!(saved.text, format!("{before}\n"));
                    let script = saved.script.as_ref().unwrap();
                    assert_eq!(script.kind(1), kind);
                    assert_eq!(script.kind(2), target);
                    assert_eq!(
                        saved.rich_text.as_ref().unwrap().paragraph_style_at(start),
                        Some(scribbler::rich_text::ParagraphFormat::default()),
                    );
                }
            }
        }
    }

    #[test]
    fn script_element_transitions_a05_builtin_screenplay_order_and_routes() {
        use Element::*;
        let rules = [
            (Scene, Action, Action, Action, " - "),
            (Action, Action, Character, Action, ""),
            (Character, Dialogue, Transition, Parenthetical, ""),
            (Parenthetical, Dialogue, Dialogue, Dialogue, ""),
            (Dialogue, Action, Parenthetical, Parenthetical, ""),
            (Transition, Scene, Scene, Scene, ""),
            (Shot, Action, Shot, Shot, ""),
        ];
        let format = ScriptFormat::default();
        assert_eq!(format.ordered_elements(), &rules.map(|rule| rule.0));
        assert_eq!(format.paragraph_format(Shot).left_tab_stop_twips, Some(720));
        assert_eq!(format.paragraph_format(Scene).left_tab_stop_twips, None);
        assert!(format.all_caps(Shot));
        assert_eq!(Shot.shortcut(), 'H');
        for (element, on_return, empty_tab, populated_tab, insert) in rules {
            let settings = format.element(element);
            assert_eq!(
                (
                    settings.enter,
                    settings.tab,
                    settings.tab_after_text,
                    settings.populated_tab_insert.as_str()
                ),
                (on_return, empty_tab, Some(populated_tab), insert)
            );
            assert!(!settings.append_colon && !settings.allow_tabs);

            for (key, text, result, role, row) in [
                (Key::Enter, "Witness", "Witness\n", on_return, 1),
                (Key::Tab, "", "", empty_tab, 0),
                (
                    Key::Tab,
                    "INT. ROOM - DAY",
                    "INT. ROOM - DAY\n",
                    populated_tab,
                    1,
                ),
            ] {
                let mut editor = Editor::new(text, element);
                apply_element_style(&mut editor.item.rich_text, text, 0, element, &editor.format);
                editor.key(key, Modifiers::NONE);
                let expected = match (element, key, role) {
                    (Parenthetical, Key::Enter, _) => "(Witness)\n".to_owned(),
                    (_, _, Parenthetical) => format!("{result}()"),
                    _ => result.to_owned(),
                };
                let caret = expected.len() - usize::from(role == Parenthetical);
                assert_eq!(
                    (editor.item.text.as_str(), editor.caret(), editor.kind(row)),
                    (expected.as_str(), caret, role),
                    "{element:?} with {key:?} in {text:?}"
                );
            }
        }

        let mut separator = Editor::new("INT. ROOM", Scene);
        separator.key(Key::Tab, Modifiers::NONE);
        assert_eq!(separator.item.text, "INT. ROOM - ");
        assert_eq!(separator.caret(), separator.item.text.len());
        assert_eq!(separator.kind(0), Scene);

        let mut picker = Editor::new("Close on a door", Action);
        picker.click("Action ▾");
        picker.click("Shot    H    ⌥⌘7");
        let mut numbered = Editor::new("Close on a door", Action);
        numbered.key(Key::Num7, Modifiers::ALT | Modifiers::COMMAND);
        let mut letter = Editor::new("", Action);
        letter.key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT);
        letter.run(vec![
            egui::Event::Key {
                key: Key::H,
                physical_key: Some(Key::H),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            egui::Event::Text("h".into()),
        ]);
        assert_eq!(letter.kind(0), Shot);
        letter.key(Key::Tab, Modifiers::NONE);
        assert_eq!((letter.item.text.as_str(), letter.kind(0)), ("", Shot));
        letter.run(vec![egui::Event::Text("close on".into())]);
        assert_eq!(letter.item.text, "CLOSE ON");

        for mut editor in [picker, numbered] {
            assert_eq!(editor.kind(0), Shot);
            editor.move_caret(1);
            editor.run(Vec::new());
            editor.move_caret(editor.item.text.len());
            assert!(editor.run(Vec::new()).shapes.into_iter().any(|shape| {
                matches!(shape.shape, egui::Shape::Text(text) if text.galley.text().trim() == "Shot ▾")
            }));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn script_element_transitions_a05_screenplay_uses_twelve_point_courier_family() {
        let mut editor = Editor::new("INT. ROOM", Element::Scene);
        super::super::rich_view::install_fonts(&editor.ctx);
        let body_font = editor
            .run(Vec::new())
            .shapes
            .into_iter()
            .find_map(|shape| match shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "INT. ROOM" => {
                    Some(text.galley.job.sections[0].format.font_id.clone())
                }
                _ => None,
            })
            .expect("script body font");
        assert_eq!(body_font.size, 16.0);
        assert_eq!(
            body_font.family,
            egui::FontFamily::Name(super::super::rich_view::SCREENPLAY_FAMILY.into())
        );
    }

    #[test]
    fn script_element_transitions_a05_preserves_six_element_custom_project() {
        use Element::*;
        let mut saved = serde_json::to_value(ScriptFormat::default()).unwrap();
        saved.as_object_mut().unwrap().remove("shot");
        saved["order"] = serde_json::json!([
            "dialogue",
            "scene",
            "action",
            "character",
            "parenthetical",
            "transition"
        ]);
        saved["elements"][1]["enter"] = "transition".into();
        saved["elements"][1]["tab"] = "dialogue".into();
        saved["elements"][1]["tab_after_text"] = "scene".into();
        let custom: ScriptFormat = serde_json::from_value(saved).unwrap();

        let body = "I enter.\nI speak.";
        let mut editor = Editor::new(body, Action);
        editor
            .item
            .script
            .as_mut()
            .unwrap()
            .set_kind(1, Dialogue, body);
        apply_element_style(&mut editor.item.rich_text, body, 0, Action, &custom);
        apply_element_style(
            &mut editor.item.rich_text,
            body,
            "I enter.\n".len(),
            Dialogue,
            &custom,
        );
        let (saved, loaded) = reopen_screenplay_item(&editor.item, Some(custom.clone()));
        assert_eq!(saved.text, body);
        assert_eq!(saved.script.as_ref().unwrap().kind(0), Action);
        assert_eq!(saved.script.as_ref().unwrap().kind(1), Dialogue);
        assert_eq!(loaded, Some(custom.clone()));
        assert_eq!(
            custom.ordered_elements(),
            &[
                Dialogue,
                Scene,
                Action,
                Character,
                Parenthetical,
                Transition
            ]
        );
        let rules = custom.element(Action);
        assert_eq!(
            (rules.enter, rules.tab, rules.tab_after_text),
            (Transition, Dialogue, Some(Scene))
        );
        let (copy, loaded) = reopen_screenplay_item(&saved, Some(ScriptFormat::default()));
        assert_eq!(copy.text, body);
        assert_eq!(loaded.unwrap().ordered_elements(), &Element::SCREENPLAY);
    }

    #[test]
    fn ssfi_t12_editor_tab_fields_and_carets_survive_native_reopen() {
        use egui::text::CCursor;
        use scribbler::rich_text::{
            ParagraphAlignment, ParagraphFormat, ParagraphTabStop, TabAlignment,
        };

        let context = egui::Context::default();
        let format = ScriptFormat::default();
        let render = |item: &Item, width, scale| {
            let script = ScriptDocument::from_body(&item.text);
            let mut galley = None;
            let _ = context.run_ui(Default::default(), |ui| {
                let mut job = script_layout(
                    ui,
                    &item.text,
                    &script,
                    &format,
                    item.rich_text.as_ref(),
                    width / scale,
                );
                for section in &mut job.sections {
                    section.format.font_id = FontId::monospace(16.0);
                }
                crate::editor_zoom::scale_job(&mut job, scale);
                job.wrap.max_width = width;
                galley = Some(ui.fonts_mut(|fonts| fonts.layout_job(job)));
            });
            galley.unwrap()
        };
        let stops = [
            (36, TabAlignment::Left),
            (72, TabAlignment::Right),
            (108, TabAlignment::Center),
            (144, TabAlignment::Decimal),
        ]
        .map(|(points, alignment)| ParagraphTabStop {
            position_twips: points * 20,
            alignment,
            column_terminators: String::new(),
        });
        let style = ParagraphFormat {
            left_inset_twips: 18 * 20,
            repeated_tab_stop_twips: Some(18 * 20),
            tab_stops: stops.to_vec(),
            ..Default::default()
        };
        let set_style = |item: &mut Item, style: ParagraphFormat| {
            item.rich_text
                .get_or_insert_with(Default::default)
                .apply_paragraph_style(0, style);
        };
        let body = "A\tB\tCC\tDDD\t12.34\tZ\tQ";
        let mut editor = Editor::new(body, Element::Action);
        let same = |actual: f32, expected: f32| {
            assert!((actual - expected).abs() <= 1.0, "{actual} != {expected}");
        };
        for alignment in [
            ParagraphAlignment::Left,
            ParagraphAlignment::Center,
            ParagraphAlignment::Right,
        ] {
            set_style(
                &mut editor.item,
                ParagraphFormat {
                    alignment,
                    ..style.clone()
                },
            );
            let (reopened, _) = reopen_screenplay_item(&editor.item, None);
            for item in [&editor.item, &reopened] {
                for scale in [1.0, 1.5] {
                    let galley = render(item, 400.0 * scale, scale);
                    assert_eq!(galley.rows.len(), 1);
                    assert_eq!(galley.text(), body);
                    let row = &galley.rows[0];
                    let x = |i: usize| row.glyphs[i].pos.x / scale * 0.75;
                    let right = |i: usize| row.glyphs[i].max_x() / scale * 0.75;
                    same(x(0), 18.0);
                    same(x(2), 36.0);
                    same(right(5), 72.0);
                    same((x(7) + right(9)) / 2.0, 108.0);
                    same(x(13), 144.0);
                    same(x(17), 180.0);
                    same(x(19), 198.0);
                    for index in [1, 2, 4, 7, 13, 17, 19] {
                        let pos = galley.pos_from_cursor(CCursor::new(index));
                        same(pos.left(), row.pos.x + row.glyphs[index].pos.x);
                        assert_eq!(galley.cursor_from_pos(pos.center().to_vec2()).index, index);
                    }
                }
            }
        }

        set_style(&mut editor.item, style.clone());
        let narrow = render(&editor.item, 176.0, 1.0);
        assert!(narrow.rows.len() > 1);
        assert_eq!(
            narrow
                .rows
                .iter()
                .flat_map(|row| row.glyphs.iter().map(|glyph| glyph.chr))
                .collect::<String>(),
            body
        );
        assert!(narrow.rows.iter().all(|row| row.size.x <= 177.0));
        same(narrow.rows[0].glyphs[2].pos.x, 48.0);
        let row = &narrow.rows[1];
        let first_digit = row.glyphs.iter().find(|glyph| glyph.chr == '1').unwrap();
        same(first_digit.pos.x, 48.0);
        let caret = narrow.pos_from_cursor(CCursor::new(11));
        same(caret.left(), row.pos.x + first_digit.pos.x);
        assert_eq!(narrow.cursor_from_pos(caret.center().to_vec2()).index, 11);

        set_style(
            &mut editor.item,
            ParagraphFormat {
                repeated_tab_stop_twips: None,
                ..style.clone()
            },
        );
        let omitted = render(&editor.item, 400.0, 1.0);
        same(omitted.rows[0].glyphs[13].pos.x, 192.0);
        let ordinary_tab = context.fonts_mut(|fonts| fonts.glyph_width(&FontId::monospace(16.0), '\t'));
        same(omitted.rows[0].glyphs[16].advance_width, ordinary_tab);
        same(omitted.rows[0].glyphs[18].advance_width, ordinary_tab);
        set_style(
            &mut editor.item,
            ParagraphFormat {
                repeated_tab_stop_twips: Some(0),
                ..style.clone()
            },
        );
        let zero = render(&editor.item, 400.0, 1.0);
        assert_eq!(omitted.rows[0].glyphs, zero.rows[0].glyphs);

        let mut terminators = style;
        terminators.tab_stops[3].column_terminators = ",".into();
        set_style(&mut editor.item, terminators);
        editor.item.text = body.replace('.', ",");
        let decimal_comma = render(&editor.item, 400.0, 1.0);
        same(decimal_comma.rows[0].glyphs[13].pos.x, 192.0);
    }

    #[test]
    fn script_element_transitions_a06_left_tab_alignment_zoom_and_wrap() {
        use egui::text::CCursor;
        let context = egui::Context::default();
        super::super::rich_view::install_fonts(&context);
        let format = ScriptFormat::default();
        let render = |body: &str, style, width, scale| {
            let mut rich = RichText::default();
            rich.apply_paragraph_style(0, style);
            let script = ScriptDocument::from_body(body);
            let mut output = None;
            let _ = context.run_ui(Default::default(), |ui| {
                let mut job = script_layout(ui, body, &script, &format, Some(&rich), width / scale);
                crate::editor_zoom::scale_job(&mut job, scale);
                job.wrap.max_width = width;
                output = Some(ui.fonts_mut(|fonts| fonts.layout_job(job)));
            });
            output.unwrap()
        };
        let tab_stop = scribbler::rich_text::ParagraphFormat {
            left_tab_stop_twips: Some(720),
            ..Default::default()
        };
        for scale in [1.0, 1.5] {
            for indent in [0, 240] {
                let style = scribbler::rich_text::ParagraphFormat {
                    first_line_offset_twips: indent,
                    ..tab_stop.clone()
                };
                for (body, width) in [
                    ("É\tX", 400.0),
                    ("É\tX some longer continuation to wrap", 100.0),
                ] {
                    let galley = render(body, style.clone(), width * scale, scale);
                    let x = |index| galley.pos_from_cursor(CCursor::new(index)).left();
                    assert!((x(0) / scale - indent as f32 / 15.0).abs() <= 1.0);
                    assert!(
                        (x(2) / scale - 48.0).abs() <= 1.0,
                        "stop at {} with indent {indent}",
                        x(2) / scale
                    );
                    assert!(x(1) > x(0) && x(1) < x(2));
                    assert_eq!(galley.rows[0].glyphs[0].chr, 'É');
                    assert_eq!(galley.rows[0].glyphs[1].chr, '\t');
                    assert_eq!(galley.rows[0].glyphs[2].chr, 'X');
                    let row = &galley.rows[0];
                    assert!((x(2) - row.pos.x - row.glyphs[2].pos.x).abs() <= 0.1);
                    assert_eq!(galley.rows.len() > 1, width == 100.0);
                    assert_eq!(galley.text(), body);
                }
            }
        }

        let no_stop = scribbler::rich_text::ParagraphFormat::default();
        let body = "Longer prefix\tX";
        let past = render(body, tab_stop, 400.0, 1.0);
        let ordinary = render(body, no_stop.clone(), 400.0, 1.0);
        assert_eq!(past.rows[0].glyphs, ordinary.rows[0].glyphs);
        let ordinary = render("É\tX", no_stop.clone(), 400.0, 1.0);
        let normal_tab = &ordinary.rows[0].glyphs[1];
        let normal = context
            .fonts_mut(|fonts| fonts.glyph_width(&ordinary.job.sections[0].format.font_id, '\t'));
        assert!((normal_tab.advance_width - normal).abs() <= 1.0);

        let mut existing = Editor::new("É\tX", Element::Shot);
        existing
            .item
            .rich_text
            .get_or_insert_with(Default::default)
            .apply_paragraph_style(0, no_stop);
        let (saved, _) = reopen_screenplay_item(&existing.item, None);
        let reopened = render(
            &saved.text,
            saved
                .rich_text
                .as_ref()
                .unwrap()
                .paragraph_style_at(0)
                .unwrap(),
            400.0,
            1.0,
        );
        assert_eq!(reopened.rows[0].glyphs, ordinary.rows[0].glyphs);
    }

    #[test]
    fn ssfi_t12_role_application_keeps_tabs_with_retained_formatting() {
        use scribbler::rich_text::{ListKind, ListPrefix, ParagraphTabStop, TabAlignment};
        use scribbler::scriptwriting::{CustomElement, CustomElementDetails, ElementFormat};

        let body = "1. A\tB\tC";
        let role = Element::Custom(0);
        let destination = scribbler::rich_text::ParagraphFormat {
            left_inset_twips: 240,
            left_tab_stop_twips: Some(720),
            repeated_tab_stop_twips: Some(360),
            tab_stops: [720, 1080, 1440].map(ParagraphTabStop::left).to_vec(),
            ..Default::default()
        };
        let authored = scribbler::rich_text::ParagraphFormat {
            left_inset_twips: 60,
            first_line_offset_twips: 30,
            repeated_tab_stop_twips: Some(480),
            tab_stops: vec![ParagraphTabStop {
                position_twips: 960,
                alignment: TabAlignment::Decimal,
                column_terminators: ",".into(),
            }],
            ..Default::default()
        };
        let format = ScriptFormat::custom(
            "Tab format".into(),
            vec![CustomElement {
                id: 0,
                label: "Cue".into(),
                shortcut: None,
                rules: ElementFormat::new(0, false, role, role),
                paragraph: destination.clone(),
                details: CustomElementDetails::default(),
            }],
        )
        .unwrap();
        for preserve in ["normal", "indents", "list", "table"] {
            let mut editor = Editor::new(body, Element::GeneralText);
            editor.format = format.clone();
            let rich = editor.item.rich_text.get_or_insert_with(RichText::default);
            rich.apply_paragraph_style(0, authored.clone());
            match preserve {
                "indents" => {
                    rich.set_preserved_formatting(body, 0..body.len(), true);
                }
                "list" => {
                    assert!(rich.set_list_prefix(body, ListPrefix {
                        range: 0..3,
                        depth: 0,
                        kind: ListKind::Numbered(1),
                        list: None,
                    }));
                }
                "table" => {
                    rich.insert_table_at(body, 0, 2, 2).unwrap();
                }
                _ => {}
            }
            editor.move_caret(4);
            editor.key(Key::Num1, Modifiers::ALT | Modifiers::COMMAND);
            assert_eq!(editor.kind(0), role, "{preserve}");
            let expected = if preserve == "normal" { &destination } else { &authored };
            let (saved, reopened) = reopen_screenplay_item(&editor.item, Some(format.clone()));
            assert_eq!(saved.text, body);
            assert_eq!(saved.rich_text.unwrap().paragraph_style_at(0).as_ref(), Some(expected), "{preserve}");
            assert_eq!(reopened, Some(format.clone()));
        }
    }

    #[test]
    fn script_element_transitions_a06_literal_tab_edit_undo_and_reopen() {
        let mut editor = Editor::new("É\tX", Element::Shot);
        apply_element_style(
            &mut editor.item.rich_text,
            &editor.item.text,
            0,
            Element::Shot,
            &editor.format,
        );
        let (saved, format) = reopen_screenplay_item(&editor.item, Some(editor.format.clone()));
        editor.item = saved;
        editor.format = format.unwrap();
        assert_eq!(editor.item.text, "É\tX");
        assert_eq!(
            editor
                .item
                .rich_text
                .as_ref()
                .unwrap()
                .paragraph_style_at(0)
                .unwrap()
                .left_tab_stop_twips,
            Some(720)
        );

        editor.move_caret(0);
        editor.key(Key::ArrowRight, Modifiers::NONE);
        assert_eq!(editor.caret(), 1);
        editor.key(Key::ArrowRight, Modifiers::NONE);
        assert_eq!(editor.caret(), 2);
        editor.key(Key::ArrowLeft, Modifiers::SHIFT);
        let state = TextEdit::load_state(&editor.ctx, editor.id()).unwrap();
        assert_eq!(
            state.cursor.char_range().unwrap().as_sorted_char_range(),
            1..2
        );
        editor.key(Key::Backspace, Modifiers::NONE);
        assert_eq!(editor.item.text, "ÉX");
        editor.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(editor.item.text, "É\tX");

        let output = editor.run(Vec::new());
        let reopened = output
            .shapes
            .into_iter()
            .find_map(|shape| match shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "É\tX" => Some(text.galley),
                _ => None,
            })
            .unwrap();
        assert!((reopened.pos_from_cursor(egui::text::CCursor::new(2)).left() - 48.0).abs() <= 1.0);
    }

    #[test]
    fn script_element_transitions_a06_wrapped_tab_paragraph_remains_editable() {
        let body = "É\tX longer continuation wraps across the editor";
        let mut editor = Editor::new(body, Element::Shot);
        let expected = format!("{body}!");
        let output = editor.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(220.0, 600.0),
                )),
                events: vec![egui::Event::Text("!".into())],
                ..Default::default()
            },
            |ui| {
                editor.view.draw(
                    ui,
                    &mut editor.item,
                    &editor.format,
                    false,
                    plain_pane(),
                    |_, _| {},
                );
            },
        );
        assert_eq!(editor.item.text, expected);
        assert_eq!(editor.caret(), expected.chars().count());
        let galley = output
            .shapes
            .into_iter()
            .find_map(|shape| match shape.shape {
                egui::Shape::Text(text) if text.galley.text() == expected => Some(text.galley),
                _ => None,
            })
            .unwrap();
        assert!(galley.rows.len() > 1);
        assert!((galley.pos_from_cursor(egui::text::CCursor::new(2)).left() - 48.0).abs() <= 1.0);
    }

    #[test]
    fn transcription_tab_uses_whole_seconds_and_falls_back_without_player() {
        let mut format = ScriptFormat::default();
        for (kind, body, seconds, expected) in [
            (Element::TimeText, "", Some(65.4), "[00:01:05]\t"),
            (
                Element::SpeakerTimeText,
                "Éva",
                Some(65.4),
                "Éva:\t[00:01:05] ",
            ),
            (Element::TimeText, "", None, "\t"),
            (Element::SpeakerTimeText, "Éva", None, "Éva\t"),
        ] {
            assert_eq!(transcription_tab(kind, body, seconds, &format).0, expected);
        }
        assert_eq!(
            transcription_tab(Element::SpeakerTimeText, "", Some(65.4), &format),
            (String::new(), Element::TimeText)
        );
        for template in ["Time {time}", "Time <$mediaPlaybackTime>"] {
            format.transcript_tabs.empty_time_line = template.into();
            assert_eq!(
                transcription_tab(Element::TimeText, "", None, &format).0,
                "Time ??"
            );
            assert_eq!(
                transcription_tab(Element::TimeText, "", Some(65.4), &format).0,
                "Time 00:01:05.400"
            );
        }
        format.transcript_tabs.after_speaker = ":\t[<$mediaPlaybackTime:HH:mm:ss>] ".into();
        assert_eq!(
            transcription_tab(Element::SpeakerTimeText, "Éva", Some(65.4), &format).0,
            "Éva:\t[00:01:05] "
        );
        assert_eq!(
            transcription_tab(Element::SpeakerTimeText, "Éva", None, &format).0,
            "Éva\t"
        );
    }

    fn transcription_tab(
        kind: Element,
        body: &str,
        seconds: Option<f64>,
        format: &ScriptFormat,
    ) -> (String, Element) {
        let mut item = Item::new("Transcript", scribbler::project::Kind::Text);
        item.text = body.to_owned();
        let mut document = ScriptDocument::from_body(body);
        document.set_transcript(true);
        document.set_kind(0, kind, body);
        item.script = Some(document);
        let mut view = ScriptView {
            opposing_playback_seconds: seconds,
            timestamp_pattern: "HH:mm:ss.SSS".into(),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let editor = Id::new(("body", item.id, false));
        let _ = ctx.run_ui(Default::default(), |ui| {
            view.draw(ui, &mut item, format, false, plain_pane(), |_, _| {});
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), editor).unwrap();
            let caret = egui::text::CCursor::new(body.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(caret)));
            state.store(ui.ctx(), editor);
            ui.memory_mut(|memory| memory.request_focus(editor));
        });
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            assert!(view.draw(ui, &mut item, format, false, plain_pane(), |_, _| {}));
        });
        (item.text, item.script.as_ref().unwrap().kind(0))
    }

    #[test]
    fn return_in_editor_applies_configured_element_then_tab_uses_its_mapping() {
        let mut item = Item::new("Scene", scribbler::project::Kind::Text);
        item.text = "INT. CAFÉ — DAY".into();
        let mut document = ScriptDocument::from_body(&item.text);
        document.set_kind(0, Element::Scene, &item.text);
        item.script = Some(document);
        let mut format = ScriptFormat::default();
        format.element_mut(Element::Scene).enter = Element::Character;
        format.element_mut(Element::Character).indent = 18;
        format.element_mut(Element::Character).tab = Element::Parenthetical;
        let mut view = ScriptView::default();
        let ctx = egui::Context::default();
        let editor = Id::new(("body", item.id, false));
        let _ = ctx.run_ui(Default::default(), |ui| {
            view.draw(ui, &mut item, &format, false, plain_pane(), |_, _| {});
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), editor).unwrap();
            let caret = egui::text::CCursor::new(item.text.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(caret)));
            state.store(ui.ctx(), editor);
            ui.memory_mut(|memory| memory.request_focus(editor));
        });
        let key = |key| egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(key(Key::Enter), |ui| {
            assert!(view.draw(ui, &mut item, &format, false, plain_pane(), |_, _| {}));
        });
        assert_eq!(item.text, "INT. CAFÉ — DAY\n");
        assert_eq!(item.script.as_ref().unwrap().kind(1), Element::Character);
        let _ = ctx.run_ui(key(Key::Tab), |ui| {
            assert!(view.draw(ui, &mut item, &format, false, plain_pane(), |_, _| {}));
        });
        assert_eq!(item.text, "INT. CAFÉ — DAY\n()");
        assert_eq!(
            item.script.as_ref().unwrap().kind(1),
            Element::Parenthetical
        );
    }
}
