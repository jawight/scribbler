use std::ops::Range;

use scribbler::{progress::Document, regex_search::Match};

use super::*;
use crate::{Workspace, char_byte, find_view, rich_view};

const ACTION: &str = "Replace All";

#[derive(Default)]
struct Aggregate {
    text: String,
    fields: Vec<Field>,
}

struct Field {
    document: Uuid,
    editor: Id,
    title: bool,
    range: Range<usize>,
    edits: Vec<Match>,
}

impl Aggregate {
    fn push(&mut self, document: Uuid, editor: Id, title: bool, text: &str) {
        let start = self.text.len();
        self.text.push_str(text);
        self.fields.push(Field {
            document,
            editor,
            title,
            range: start..self.text.len(),
            edits: Vec::new(),
        });
    }

    fn selection(
        &self,
        ctx: &egui::Context,
        editor: Id,
        spanning: Option<ConversionSelection>,
    ) -> Range<usize> {
        if let Some(selection) = spanning {
            let offset = |(id, index): (Uuid, usize)| {
                let field = self
                    .fields
                    .iter()
                    .find(|field| field.document == id && !field.title)?;
                let text = &self.text[field.range.clone()];
                char_byte(text, index.min(text.chars().count())).map(|at| field.range.start + at)
            };
            return offset(selection.start)
                .zip(offset(selection.end))
                .map_or(0..0, |(start, end)| start..end);
        }
        self.fields
            .iter()
            .find(|field| field.editor == editor)
            .and_then(|field| {
                let text = &self.text[field.range.clone()];
                let range = rich_view::cursor_bytes(ctx, editor, text)?;
                Some(field.range.start + range.start..field.range.start + range.end)
            })
            .unwrap_or_default()
    }

    fn select_match(
        &self,
        ui: &Ui,
        session: &mut Session,
        matched: Range<usize>,
        focus: bool,
    ) -> Option<(Id, &str)> {
        let portions = self.fields.iter().filter_map(|field| {
            let start = matched.start.max(field.range.start);
            let end = matched.end.min(field.range.end);
            if start > end || (start == end && !matched.is_empty()) {
                return None;
            }
            Some((field, start - field.range.start..end - field.range.start))
        });
        let mut portions = portions.peekable();
        let (first, start) = portions.next()?;
        let text = &self.text[first.range.clone()];
        session.clear_spanning_selection();
        if let Some((last, end)) = portions.last()
            && !first.title
            && !last.title
            && first.document != last.document
        {
            let last_text = &self.text[last.range.clone()];
            session.drag_start = Some((first.document, text[..start.start].chars().count()));
            session.span_end = Some((last.document, last_text[..end.end].chars().count()));
            session.spanning = true;
            // Keep the visual selection within a body. The Session retains the
            // rest of the match, including the protected join between bodies.
            session.current = Some(first.document);
        }
        if focus {
            session.current = Some(first.document);
        }
        find_view::select_and_scroll(ui.ctx(), first.editor, text, start, focus);
        Some((first.editor, text))
    }

    fn assign(&mut self, matches: Vec<Match>) -> usize {
        let mut count = 0;
        let mut fields = self.fields.iter_mut().peekable();
        for edit in matches {
            while fields
                .peek()
                .is_some_and(|field| field.range.end < edit.range.start)
            {
                fields.next();
            }
            if let Some(field) = fields.peek_mut()
                && field.range.start <= edit.range.start
                && edit.range.end <= field.range.end
                && self.text[edit.range.clone()] != edit.replacement
            {
                let start = field.range.start;
                field.edits.push(Match {
                    range: edit.range.start - start..edit.range.end - start,
                    replacement: edit.replacement,
                });
                count += 1;
            }
        }
        count
    }
}

impl Workspace {
    pub(crate) fn find_in_scrivenings(
        &mut self,
        ui: &Ui,
        sections: &[Section],
        settings: ScriveningsPreferences,
        secondary: bool,
        paged: bool,
        divider: Divider,
    ) {
        let contains = |editor| {
            sections.iter().any(|section| {
                editor == body_id(section.id, secondary)
                    || (editor == title_id(section.id, secondary)
                        && self
                            .project
                            .get(section.id)
                            .is_some_and(|item| shows_title(item, settings)))
            })
        };
        let Some((editor, command)) = self.find.take_scrivenings_command(ui, contains) else {
            return;
        };
        let mut aggregate = Aggregate::default();
        for section in sections {
            if let Some(item) = self.project.get(section.id) {
                if !aggregate.fields.is_empty() {
                    aggregate
                        .text
                        .push_str(section_break(item, settings, paged, divider).text());
                }
                if shows_title(item, settings) {
                    aggregate.push(item.id, title_id(item.id, secondary), true, &item.title);
                    aggregate.text.push('\n');
                }
                aggregate.push(item.id, body_id(item.id, secondary), false, &item.text);
            }
        }

        let session = &mut self.scrivenings_sessions[usize::from(secondary)];
        let documents: Vec<_> = sections.iter().map(|section| section.id).collect();
        let spanning = session.conversion_selection(ui.ctx(), &documents, secondary);
        let selection = aggregate.selection(ui.ctx(), editor, spanning);
        let selected_only = match command {
            find_view::ScriveningsCommand::Navigate {
                direction,
                enter,
                ordinary,
            } => {
                let matched =
                    self.find
                        .text_navigation_match(&aggregate.text, selection, direction);
                if let Some(range) = &matched {
                    // The egui editor owns its selection even while the Find window
                    // retains native focus. Keep it as the next command's target.
                    let selected =
                        aggregate.select_match(ui, session, range.clone(), ordinary || !enter);
                    if ordinary && let Some((editor, text)) = selected {
                        self.find.retarget_scrivenings_match(ui.ctx(), editor, text);
                    }
                }
                self.find.report_scrivenings_match(ui.ctx(), matched, enter);
                return;
            }
            find_view::ScriveningsCommand::ReplaceAll { selection_only } => selection_only,
        };
        let count = aggregate.assign(
            self.find
                .scrivenings_matches(&aggregate.text, selection.clone()),
        );
        let focused_document = aggregate
            .fields
            .iter()
            .find(|field| field.editor == editor)
            .map(|field| field.document)
            .expect("Find target is an editable Scrivenings field");

        let mut entries = Vec::new();
        let mut targets = self.project.targets.take();
        let mut fields = aggregate.fields.into_iter().peekable();
        while let Some(field) = fields.next() {
            let document = field.document;
            let body = body_id(document, secondary);
            let (title, field) = if field.title {
                (
                    Some(field),
                    fields.next().expect("each title precedes its body"),
                )
            } else {
                (None, field)
            };
            let title_changed = title.as_ref().is_some_and(|title| !title.edits.is_empty());
            let body_changed = !field.edits.is_empty();
            let is_target = document == focused_document;
            let is_selected = |field: &Field| {
                selected_only
                    && !selection.is_empty()
                    && field.range.start <= selection.end
                    && selection.start <= field.range.end
            };
            let in_writing = self.project.binder_parent_is_in_draft(document);
            let item = self
                .project
                .get_mut(document)
                .expect("aggregate document exists");
            let previous_body = body_changed.then(|| item.text.clone());
            let before = (body_changed || title_changed || (count > 0 && is_target)).then(|| {
                let snapshot = rich_view::TextSnapshot::capture(ui.ctx(), body, item);
                if title_changed {
                    snapshot.with_title(item)
                } else {
                    snapshot
                }
            });
            if let Some(title) = title {
                for edit in title.edits.iter().rev() {
                    item.title
                        .replace_range(edit.range.clone(), &edit.replacement);
                }
                if title_changed || (selected_only && title.editor == editor) || is_selected(&title)
                {
                    collapse_selection(ui.ctx(), title.editor, &item.title, title_changed);
                }
            }
            for edit in field.edits.iter().rev() {
                if let Some(rich) = &mut item.rich_text {
                    rich.reconcile_edit(&item.text, edit.range.clone(), &edit.replacement);
                }
                let previous = item.script.as_ref().map(|_| item.text.clone());
                item.text
                    .replace_range(edit.range.clone(), &edit.replacement);
                if let (Some(script), Some(previous)) = (&mut item.script, previous) {
                    script.reconcile_text(&previous, &item.text);
                }
            }
            if body_changed || (selected_only && body == editor) || is_selected(&field) {
                collapse_selection(ui.ctx(), body, &item.text, body_changed);
            }
            if let Some(previous) = previous_body.as_ref() {
                item.mark_body_modified();
                let old = Document {
                    id: document,
                    text: previous,
                    is_in_writing: in_writing && item.kind != Kind::Draft,
                    included: item.included,
                };
                let new = Document {
                    text: &item.text,
                    ..old
                };
                targets
                    .get_or_insert_with(Default::default)
                    .record_edit(&old, &new);
            } else if title_changed {
                item.mark_modified();
            }
            if let Some(before) = before {
                entries.push((document, body, before));
            }
        }
        self.project.targets = targets;
        if selected_only {
            session.clear_spanning_selection();
        }
        if count > 0 {
            self.shared_text_history
                .record_group(ui, &self.project, entries, ACTION);
            ui.memory_mut(|memory| memory.request_focus(editor));
            self.edited();
        }
        self.find.report_scrivenings_replacements(ui.ctx(), count);
    }
}

fn collapse_selection(ctx: &egui::Context, editor: Id, text: &str, clear_undo: bool) {
    if let Some(mut state) = egui::TextEdit::load_state(ctx, editor) {
        if let Some(cursor) = state.cursor.char_range() {
            let at = cursor
                .as_sorted_char_range()
                .start
                .min(text.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(at),
                )));
        }
        if clear_undo {
            state.clear_undoer();
        }
        state.store(ctx, editor);
    }
}
