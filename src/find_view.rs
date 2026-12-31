mod focused;

use crate::ui_language::tr;

#[cfg(target_os = "macos")]
pub(crate) use focused::Command;
pub(super) use focused::{ScriveningsCommand, search_field};

use std::{
    collections::VecDeque,
    hash::{DefaultHasher, Hasher},
    ops::Range,
};

use eframe::egui::{
    self, Id, TextEdit,
    text::{CCursor, CCursorRange},
};
use scribbler::{
    project::Item,
    regex_search::{self as regex, Bounds},
    rich_text::{RevisionLevel, RevisionSettings, RichText},
    word_edge_search::{self, Edge, Surface},
    writing::{self, DocumentFindOptions, FindDirection},
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum FindMode {
    #[default]
    Contains,
    WholeWords,
    StartsWith,
    EndsWith,
    Regex,
    Formatting,
}

impl FindMode {
    fn name(self) -> &'static str {
        match self {
            Self::Contains => "Contains",
            Self::WholeWords => "Whole Word",
            Self::StartsWith => "Starts With",
            Self::EndsWith => "Ends With",
            Self::Regex => "Regular Expression",
            Self::Formatting => "Find by Formatting",
        }
    }

    fn edge(self) -> Option<Edge> {
        match self {
            Self::StartsWith => Some(Edge::Start),
            Self::EndsWith => Some(Edge::End),
            _ => None,
        }
    }

    fn uses_pattern(self) -> bool {
        self == Self::Regex || self.edge().is_some()
    }
}

#[derive(Default)]
pub(super) struct FindView {
    pub visible: bool,
    focused: focused::Focus,
    pub(super) formatting: crate::formatting_finder::Finder,
    query: String,
    replacement: String,
    options: DocumentFindOptions,
    last_match: Option<Range<usize>>,
    message: String,
    focus: bool,
    mode: FindMode,
    ignore_diacritics: bool,
    selection_only: bool,
    revision_level: Option<RevisionLevel>,
    pub(super) revision_settings: RevisionSettings,
    pub(super) regex_undo: RegexUndoHistory,
}

impl FindView {
    #[cfg(test)]
    pub(super) fn test_query(&self) -> &str {
        &self.query
    }

    pub(super) fn open(&mut self) {
        self.visible = true;
        self.focus = true;
    }

    pub(super) fn select_project_match(
        &mut self,
        ctx: &egui::Context,
        editor_id: Id,
        text: &str,
        query: &str,
        case_sensitive: bool,
    ) {
        if query == "*" {
            return;
        }
        let Some(found) = regex::Pattern::new(query, case_sensitive).and_then(|pattern| {
            pattern
                .matches(text, 0..text.len(), Bounds::Scoped, "")
                .into_iter()
                .next()
        }) else {
            return;
        };
        self.query = query.to_owned();
        self.focused.publish_query = true;
        self.mode = FindMode::Regex;
        self.options.case_sensitive = case_sensitive;
        self.selection_only = false;
        self.last_match = Some(found.range.clone());
        self.message = tr("Match selected").into();
        select_editor(ctx, editor_id, text, found.range);
    }

    pub(super) fn seed_literal(&mut self, query: &str) {
        self.query = query.to_owned();
        self.focused.publish_query = true;
        self.mode = FindMode::Contains;
        self.options = DocumentFindOptions::default();
        self.ignore_diacritics = false;
        self.selection_only = false;
        self.focus = false;
        self.clear_match();
    }

    pub(super) fn seed_project_literal(&mut self, query: &str, case: bool, whole_word: bool) {
        self.seed_literal(query);
        self.options.case_sensitive = case;
        if whole_word {
            self.mode = FindMode::WholeWords;
            self.options.whole_word = true;
        }
    }

    pub(super) fn select_literal(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        text: &str,
        range: Range<usize>,
        focus: bool,
    ) {
        self.last_match = Some(range.clone());
        self.message = tr("Match selected").into();
        select_and_scroll(ctx, id, text, range, focus);
    }

    #[cfg(test)]
    pub(super) fn find_again(&mut self, ui: &mut egui::Ui, id: Id, item: &Item) {
        if let Some(direction) = focused::direction_shortcut(ui.ctx()) {
            self.navigate(ui.ctx(), id, item, direction, true);
        }
    }

    pub(super) fn clear_match(&mut self) {
        self.last_match = None;
        self.message.clear();
    }

    fn regex_pattern(&self) -> Option<regex::Pattern> {
        if self.mode == FindMode::Regex {
            regex::Pattern::new(&self.query, self.options.case_sensitive)
        } else {
            None
        }
    }

    fn uses_literal_diacritic_matching(&self) -> bool {
        cfg!(target_os = "macos")
            && self.ignore_diacritics
            && matches!(self.mode, FindMode::Contains | FindMode::WholeWords)
    }

    fn search_matches(
        &self,
        pattern: Option<&regex::Pattern>,
        text: &str,
        scope: Range<usize>,
        bounds: Bounds,
        replacement: &str,
    ) -> Vec<regex::Match> {
        if self.mode == FindMode::Regex {
            return pattern.map_or_else(Vec::new, |pattern| {
                pattern.matches(text, scope, bounds, replacement)
            });
        }

        let ranges = if let Some(edge) = self.mode.edge() {
            word_edge_search::ranges(
                text,
                &self.query,
                scope,
                word_edge_search::Options {
                    edge,
                    surface: Surface::Editor,
                    case_sensitive: self.options.case_sensitive,
                    ignore_diacritics: self.ignore_diacritics,
                },
            )
        } else if self.uses_literal_diacritic_matching() {
            word_edge_search::diacritic_insensitive_ranges(
                text,
                &self.query,
                scope,
                self.options.case_sensitive,
                self.options.whole_word,
            )
        } else {
            writing::document_matches(text, &self.query, scope, self.options).unwrap_or_default()
        };
        ranges
            .into_iter()
            .map(|range| regex::Match {
                range,
                replacement: replacement.to_owned(),
            })
            .collect()
    }
}

fn apply_regex_edits(
    ctx: &egui::Context,
    id: Id,
    item: &mut Item,
    matches: &[regex::Match],
    selection: Range<usize>,
    anchor: usize,
    history: &mut RegexUndoHistory,
) -> bool {
    let text = &mut item.text;
    let previous = text.clone();
    let previous_cursor = character_cursor(text, selection);
    let previous_rich = item.rich_text.clone();
    for edit in matches.iter().rev() {
        if let Some(rich) = &mut item.rich_text {
            rich.reconcile_edit(text, edit.range.clone(), &edit.replacement);
        }
        text.replace_range(edit.range.clone(), &edit.replacement);
    }
    let target = text.floor_char_boundary(anchor.min(text.len()));
    let cursor = character_cursor(text, target..target);
    let changed = previous != *text;
    history.record_edit(
        ctx,
        id,
        item,
        (previous_cursor, previous, previous_rich),
        cursor,
    );
    changed
}

/// Companion metadata for the text widget's native undo points. FindView itself
/// resets with the workspace project, so duplicate document IDs in another
/// opened project cannot share snapshots.
#[derive(Default)]
pub(super) struct RegexUndoHistory(VecDeque<RegexUndo>);

pub(super) type RichUndoState = (CCursorRange, String, Option<RichText>);

struct RegexUndo {
    editor: Id,
    document: uuid::Uuid,
    before: String,
    before_cursor: CCursorRange,
    predecessor: Option<u64>,
    before_rich: Option<RichText>,
    after: String,
    after_cursor: CCursorRange,
    after_rich: Option<RichText>,
}

impl RegexUndoHistory {
    pub(super) fn clear_document(&mut self, document: uuid::Uuid) {
        self.0.retain(|entry| entry.document != document);
    }

    pub(super) fn record_edit(
        &mut self,
        ctx: &egui::Context,
        editor: Id,
        item: &Item,
        (before_cursor, before_text, before_rich): RichUndoState,
        after_cursor: CCursorRange,
    ) {
        let mut state = egui::text_edit::TextEditState::load(ctx, editor).unwrap_or_default();
        let mut undoer = state.undoer();
        let before = (before_cursor, before_text);
        undoer.add_undo(&before);
        if before_rich != item.rich_text && (before.1 != item.text || before.0 != after_cursor) {
            let predecessor = undoer.clone().undo(&before).map(undo_fingerprint);
            self.push(RegexUndo {
                editor,
                document: item.id,
                before: before.1,
                before_cursor,
                predecessor,
                before_rich,
                after: item.text.clone(),
                after_cursor,
                after_rich: item.rich_text.clone(),
            });
        }
        undoer.add_undo(&(after_cursor, item.text.clone()));
        state.set_undoer(undoer);
        state.cursor.set_char_range(Some(after_cursor));
        state.store(ctx, editor);
        ctx.memory_mut(|memory| memory.request_focus(editor));
    }

    fn push(&mut self, entry: RegexUndo) {
        // The text editor also retains at most this many native undo points.
        let max_undos = egui::util::undoer::Settings::default().max_undos;
        if self.0.len() >= max_undos {
            self.0.pop_front();
        }
        self.0.push_back(entry);
    }

    pub(super) fn restore<'a>(
        &'a self,
        ui: &egui::Ui,
        editor: Id,
        item: &Item,
    ) -> Option<(&'a str, &'a Option<RichText>)> {
        if self.0.is_empty() || !ui.memory(|memory| memory.has_focus(editor)) {
            return None;
        }
        let redo = ui.input(|input| {
            input.events.iter().find_map(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return None;
                };
                if (*key == egui::Key::Y && modifiers.matches_logically(egui::Modifiers::COMMAND))
                    || (*key == egui::Key::Z
                        && modifiers
                            .matches_logically(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT))
                {
                    Some(true)
                } else if *key == egui::Key::Z
                    && modifiers.matches_logically(egui::Modifiers::COMMAND)
                {
                    Some(false)
                } else {
                    None
                }
            })
        })?;
        let state = egui::text_edit::TextEditState::load(ui.ctx(), editor)?;
        let current = (state.cursor.char_range()?, item.text.clone());
        // Probe a clone. The native TextEdit still handles the input, updates
        // its real undo stack, and restores its own caret and selection.
        let mut undoer = state.undoer();
        let target = if redo {
            undoer.redo(&current)?.clone()
        } else {
            undoer.undo(&current)?.clone()
        };
        // Match the preceding native undo point too. Identical text edits
        // can recur later but should not pick up a previous edit's metadata.
        let before = if redo {
            undoer.undo(&target)?.clone()
        } else {
            target.clone()
        };
        let predecessor = undoer.undo(&before).map(undo_fingerprint);
        self.0.iter().rev().find_map(|entry| {
            if entry.editor != editor
                || entry.document != item.id
                || entry.predecessor != predecessor
                || entry.before_cursor != before.0
                || (entry.before == entry.after
                    && entry.after_cursor != if redo { target.0 } else { current.0 })
            {
                return None;
            }
            if redo {
                (entry.before == item.text
                    && entry.after == target.1
                    && entry.before_rich == item.rich_text)
                    .then_some((entry.after.as_str(), &entry.after_rich))
            } else {
                (entry.after == item.text
                    && entry.before == target.1
                    && entry.after_rich == item.rich_text)
                    .then_some((entry.before.as_str(), &entry.before_rich))
            }
        })
    }
}

fn undo_fingerprint((cursor, text): &(CCursorRange, String)) -> u64 {
    let mut hash = DefaultHasher::new();
    hash.write_usize(cursor.primary.index);
    hash.write_usize(cursor.secondary.index);
    hash.write(text.as_bytes());
    hash.finish()
}

pub(super) fn character_cursor(text: &str, range: Range<usize>) -> CCursorRange {
    CCursorRange::two(
        CCursor::new(text[..range.start].chars().count()),
        CCursor::new(text[..range.end].chars().count()),
    )
}

pub(super) fn select_editor(ctx: &egui::Context, id: Id, text: &str, range: Range<usize>) {
    crate::style_selection::clear_editor(ctx, id);
    let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(character_cursor(text, range)));
    state.store(ctx, id);
    ctx.memory_mut(|memory| memory.request_focus(id));
}

pub(super) fn select_and_scroll(
    ctx: &egui::Context,
    id: Id,
    text: &str,
    range: Range<usize>,
    focus: bool,
) {
    crate::style_selection::clear_editor(ctx, id);
    let cursor = character_cursor(text, range);
    let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(cursor));
    state.store(ctx, id);
    ctx.data_mut(|data| data.insert_temp(id.with("find scroll"), cursor));
    if focus {
        ctx.memory_mut(|memory| memory.request_focus(id));
    }
}

pub(super) fn scroll_to_match(ui: &egui::Ui, output: &egui::text_edit::TextEditOutput) {
    crate::style_selection::paint(ui, output);
    if let Some(rect) = take_match_rect(ui, output) {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
}

pub(super) fn take_match_rect(
    ui: &egui::Ui,
    output: &egui::text_edit::TextEditOutput,
) -> Option<egui::Rect> {
    let id = output.response.id.with("find scroll");
    let cursor = ui
        .ctx()
        .data_mut(|data| data.remove_temp::<CCursorRange>(id))?;
    Some(
        output
            .galley
            .pos_from_cursor(cursor.sorted_cursors()[0])
            .translate(output.galley_pos.to_vec2()),
    )
}

fn editor_selection(ctx: &egui::Context, id: Id, text: &str) -> Range<usize> {
    let Some(range) =
        egui::text_edit::TextEditState::load(ctx, id).and_then(|state| state.cursor.char_range())
    else {
        return 0..0;
    };
    let [start, end] = range.sorted_cursors();
    let offset = |character| {
        text.char_indices()
            .nth(character)
            .map_or(text.len(), |(i, _)| i)
    };
    offset(start.index)..offset(end.index)
}

pub(super) fn find_revision(
    item: &Item,
    color: scribbler::rich_text::TextColor,
    selection: Range<usize>,
    direction: FindDirection,
    wrap: bool,
) -> Option<Range<usize>> {
    let matches = item.rich_text.as_ref()?.foreground_ranges(color);
    find_direction(&item.text, selection, direction, wrap, |scope| {
        matches
            .iter()
            .filter(|range| scope.start <= range.start && range.end <= scope.end)
            .map(|range| regex::Match {
                range: range.clone(),
                replacement: String::new(),
            })
            .collect()
    })
    .map(|(range, _)| range)
}

fn find_direction(
    text: &str,
    selection: Range<usize>,
    direction: FindDirection,
    wrap: bool,
    search: impl Fn(Range<usize>) -> Vec<regex::Match>,
) -> Option<(Range<usize>, bool)> {
    let backward = matches!(direction, FindDirection::Backward);
    let scope = if backward {
        0..selection.start
    } else {
        selection.end..text.len()
    };
    let find = |scope| {
        let mut matches = search(scope).into_iter();
        if backward {
            matches.next_back()
        } else {
            matches.next()
        }
    };
    let found = find(scope).map(|found| (found, false)).or_else(|| {
        wrap.then(|| find(0..text.len()))
            .flatten()
            .map(|found| (found, true))
    });
    found.and_then(|(found, wrapped)| (!found.range.is_empty()).then_some((found.range, wrapped)))
}

#[cfg(all(test, target_os = "macos"))]
fn regex_direction(
    pattern: &regex::Pattern,
    text: &str,
    selection: Range<usize>,
    direction: FindDirection,
    wrap: bool,
) -> Option<(Range<usize>, bool)> {
    find_direction(text, selection, direction, wrap, |scope| {
        pattern.matches(text, scope, Bounds::Context, "")
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn document_regex_navigation_honors_unicode_bounds_wrap_and_zero_width() {
        let text = "éclair-12\nFlan-5";
        let pattern = regex::Pattern::new(r"^(\p{L}+)-(\d+)$", true).unwrap();
        let next = |range| regex_direction(&pattern, text, range, FindDirection::Forward, true);
        let first = next(0..0).unwrap();
        let second = next(first.0.clone()).unwrap();
        assert_eq!(&text[first.0.clone()], "éclair-12");
        assert_eq!(&text[second.0.clone()], "Flan-5");
        assert_eq!(next(second.0.clone()), Some((first.0.clone(), true)));
        assert_eq!(
            regex_direction(&pattern, text, first.0, FindDirection::Backward, true),
            Some((second.0, true))
        );
        assert!(
            regex::Pattern::new("FLAN", true)
                .unwrap()
                .matches(text, 0..text.len(), Bounds::Context, "")
                .is_empty()
        );
        assert_eq!(
            regex::Pattern::new("FLAN", false)
                .unwrap()
                .matches(text, 0..text.len(), Bounds::Context, "")
                .len(),
            1
        );
        assert!(
            regex::Pattern::new("eclair", false)
                .unwrap()
                .matches(text, 0..text.len(), Bounds::Context, "")
                .is_empty()
        );
        assert!(
            regex::Pattern::new(".", true)
                .unwrap()
                .matches("\n", 0..1, Bounds::Scoped, "")
                .is_empty()
        );
        let anchored = regex::Pattern::new("^bc", true).unwrap();
        assert!(regex_direction(&anchored, "abc", 1..1, FindDirection::Forward, true).is_none());
        let matched = anchored.matches("abc", 1..3, Bounds::Scoped, "X");
        assert_eq!(matched[0].range, 1..3);
        assert_eq!(matched[0].replacement, "X");
        let zero_then_positive = regex::Pattern::new("(?=a)|b", true).unwrap();
        assert!(
            regex_direction(
                &zero_then_positive,
                "ab",
                0..0,
                FindDirection::Forward,
                true
            )
            .is_none()
        );
        let insertions = regex::Pattern::new("(?=a)", true).unwrap().matches(
            "abc abc",
            0..7,
            Bounds::Scoped,
            "_",
        );
        assert_eq!(
            insertions
                .iter()
                .map(|item| item.range.clone())
                .collect::<Vec<_>>(),
            [0..0, 4..4]
        );
        assert!(regex::Pattern::new("(", true).is_none());
    }

    #[test]
    fn document_regex_expands_native_capture_templates_and_preserves_whitespace() {
        let pattern = regex::Pattern::new(r"(Flan)-(\d+)(X)?", true).unwrap();
        let result = pattern.matches(
            "Flan-5 Flan-6",
            0..6,
            Bounds::Context,
            r"$2:$1 [$0][$3][$9][\$1][\n\t]",
        );
        assert_eq!(result[0].range, 0..6);
        assert_eq!(result[0].replacement, "5:Flan [Flan-5][][][$1][nt]");
        let whitespace = pattern.matches("Flan-5", 0..6, Bounds::Scoped, "$1\n\t$2");
        assert_eq!(whitespace[0].replacement, "Flan\n\t5");
    }

    #[test]
    fn document_regex_scopes_edits_and_egui_undo_restores_the_bulk_text() {
        let ctx = egui::Context::default();
        let id = Id::new("regex-test-body");
        let mut item = Item::new("Regex test", scribbler::project::Kind::Text);
        let original = "red-1 green-2 blue-3";
        item.text = original.to_owned();
        let pattern = regex::Pattern::new(r"([a-z]+)-(\d+)", true).unwrap();
        let selection = 6..13;
        let mut history = RegexUndoHistory::default();
        let scoped = pattern.matches(original, selection.clone(), Bounds::Scoped, "$2:$1");
        assert_eq!(scoped.len(), 1);
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert!(apply_regex_edits(
                ui.ctx(),
                id,
                &mut item,
                &scoped,
                selection.clone(),
                6,
                &mut history,
            ));
            ui.add(TextEdit::multiline(&mut item.text).id(id));
        });
        assert_eq!(item.text, "red-1 2:green blue-3");
        let undo = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(undo(), |ui| {
            ui.add(TextEdit::multiline(&mut item.text).id(id));
        });
        assert_eq!(item.text, original);
        let matches = pattern.matches(original, 0..original.len(), Bounds::Scoped, "");
        assert_eq!(matches.len(), 3);
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert!(apply_regex_edits(
                ui.ctx(),
                id,
                &mut item,
                &matches,
                0..0,
                0,
                &mut history,
            ));
            ui.add(TextEdit::multiline(&mut item.text).id(id));
        });
        assert_eq!(item.text, "  ");
        let _ = ctx.run_ui(undo(), |ui| {
            ui.add(TextEdit::multiline(&mut item.text).id(id));
        });
        assert_eq!(item.text, original);
    }

    #[test]
    fn document_regex_zero_width_undo_restores_rich_body_and_keeps_older_text_undo() {
        use crate::rich_view::{BodyView, RichEditor};
        use scribbler::{
            organization::ReferenceTarget,
            preferences::TextPalette,
            rich_text::{AnnotationKind, FormatChange, FormattingLibrary},
        };

        let ctx = egui::Context::default();
        let id = Id::new("regex-rich-body");
        let mut item = Item::new("Regex test", scribbler::project::Kind::Text);
        item.text = "alpha beta".into();
        let rich = item.rich_text.get_or_insert_with(Default::default);
        rich.apply(&item.text, 0..5, FormatChange::Bold(true));
        assert!(rich.set_link(&item.text, 6..10, ReferenceTarget::Item(item.id)));
        rich.add_annotation(&item.text, 6..10, AnnotationKind::InlineFootnote, "")
            .unwrap();
        let original_rich = item.rich_text.clone();
        let pattern = regex::Pattern::new(r"(?=alpha|beta)", true).unwrap();
        let matches = pattern.matches(&item.text, 0..item.text.len(), Bounds::Scoped, "_");
        assert_eq!(matches.len(), 2);
        let mut history = RegexUndoHistory::default();
        let mut state = egui::text_edit::TextEditState::default();
        let caret = character_cursor(&item.text, 0..0);
        let mut undoer = state.undoer();
        undoer.add_undo(&(caret, "older text".into()));
        state.set_undoer(undoer);
        state.store(&ctx, id);
        assert!(apply_regex_edits(
            &ctx,
            id,
            &mut item,
            &matches,
            0..0,
            0,
            &mut history
        ));
        assert_eq!(item.text, "_alpha _beta");
        let replaced_rich = item.rich_text.clone();
        assert_ne!(replaced_rich, original_rich);

        let mut editor = RichEditor::default();
        let mut palette = TextPalette::default();
        let mut formatting = FormattingLibrary::default();
        let mut press = |item: &mut Item, redo, restores_metadata| {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Z,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: if redo {
                        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT
                    } else {
                        egui::Modifiers::COMMAND
                    },
                }],
                ..Default::default()
            };
            let mut baseline = item.text.clone();
            let _ = ctx.run_ui(input, |ui| {
                assert_eq!(history.restore(ui, id, item).is_some(), restores_metadata);
                editor.draw(
                    ui,
                    item,
                    id,
                    BodyView::Continuous(Default::default(), None),
                    &mut baseline,
                    (
                        &mut palette,
                        &mut formatting,
                        &history,
                        None,
                        false,
                        None,
                        None,
                    ),
                );
            });
        };
        press(&mut item, false, true);
        assert_eq!(item.text, "alpha beta");
        assert_eq!(item.rich_text, original_rich);
        press(&mut item, true, true);
        assert_eq!(item.text, "_alpha _beta");
        assert_eq!(item.rich_text, replaced_rich);
        press(&mut item, false, true);
        assert_eq!(item.rich_text, original_rich);
        press(&mut item, false, false);
        assert_eq!(item.text, "older text");

        // Repeated text content from a different ordinary edit history
        // must not pick up the prior regex replacement's metadata.
        let mut state = egui::text_edit::TextEditState::default();
        let mut undoer = state.undoer();
        undoer.add_undo(&(caret, "different predecessor".into()));
        undoer.add_undo(&(caret, "alpha beta".into()));
        undoer.add_undo(&(caret, "_alpha _beta".into()));
        state.set_undoer(undoer);
        state.cursor.set_char_range(Some(caret));
        state.store(&ctx, id);
        item.text = "_alpha _beta".into();
        item.rich_text = replaced_rich;
        press(&mut item, false, false);
        assert_eq!(item.text, "alpha beta");
    }
}
