use std::{ops::Range, sync::Arc};

use eframe::egui::{self, Id, Key, TextEdit};
use scribbler::{
    progress::Document,
    project::{Kind, Project},
    rich_text::FormatChange,
};
use uuid::Uuid;

use crate::{Workspace, find_view, rich_view, scrivenings};

#[derive(Clone)]
pub(super) struct Part {
    pub document: Uuid,
    pub widget: Id,
    pub range: Range<usize>,
    pub editable: bool,
    pub text_hash: u64,
}

#[derive(Clone)]
struct Selection {
    project: Uuid,
    primary: egui::text::CCursorRange,
    parts: Arc<[Part]>,
    view: View,
    pending: Option<Change>,
    invalid: bool,
    primary_stale: bool,
}

#[derive(Clone)]
pub(super) enum View {
    Single(Id),
    Continuous {
        pane: usize,
        scope: Option<Id>,
        documents: Arc<[Uuid]>,
    },
}

impl View {
    fn matches(&self, widget: Id, continuous: Option<(usize, &[Uuid])>) -> bool {
        match (self, continuous) {
            (Self::Single(expected), None) => *expected == widget,
            (
                Self::Continuous {
                    pane, documents, ..
                },
                Some((shown_pane, shown)),
            ) => *pane == shown_pane && documents.as_ref() == shown,
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Format(FormatChange),
    Named(Uuid),
}

fn state_id(ctx: &egui::Context) -> Id {
    Id::new(("style selection", ctx.viewport_id()))
}

fn stored_selection(ctx: &egui::Context) -> Option<Selection> {
    let id = state_id(ctx);
    let state = ctx.data(|data| data.get_temp::<Selection>(id))?;
    if !state.invalid
        && !state.primary_stale
        && TextEdit::load_state(ctx, state.parts[0].widget)
            .and_then(|state| state.cursor.char_range())
            .is_none_or(|range| {
                range.as_sorted_char_range() != state.primary.as_sorted_char_range()
            })
    {
        ctx.data_mut(|data| data.remove::<Selection>(id));
        return None;
    }
    Some(state)
}

fn selection(ctx: &egui::Context) -> Option<Selection> {
    stored_selection(ctx).filter(|state| !state.invalid)
}

pub(super) fn delete_target(ctx: &egui::Context) -> Option<Id> {
    selection(ctx)
        .filter(|state| !state.primary_stale)
        .map(|state| state.parts[0].widget)
}

pub(super) fn invalidate(ctx: &egui::Context) {
    if let Some(mut state) = selection(ctx) {
        // Keep consuming Delete until the user makes a new selection or moves the caret.
        state.invalid = true;
        state.pending = None;
        let id = state_id(ctx);
        ctx.data_mut(|data| data.insert_temp(id, state));
    }
}

pub(super) fn clear(ctx: &egui::Context) {
    let id = state_id(ctx);
    ctx.data_mut(|data| data.remove::<Selection>(id));
}

pub(super) fn clear_editor(ctx: &egui::Context, widget: Id) {
    if stored_selection(ctx)
        .is_some_and(|state| state.parts.iter().any(|part| part.widget == widget))
    {
        clear(ctx);
    }
}

pub(super) fn install(
    ctx: &egui::Context,
    project: Uuid,
    view: View,
    parts: Vec<Part>,
    text: &str,
) {
    let first = &parts[0];
    let primary = find_view::character_cursor(text, first.range.clone());
    clear(ctx);
    find_view::select_and_scroll(ctx, first.widget, text, first.range.clone(), true);
    if parts.len() == 1 {
        return;
    }
    let id = state_id(ctx);
    ctx.data_mut(|data| {
        data.insert_temp(
            id,
            Selection {
                project,
                primary,
                parts: parts.into(),
                view,
                pending: None,
                invalid: false,
                primary_stale: false,
            },
        );
    });
}

pub(super) fn active(ctx: &egui::Context, widget: Id) -> bool {
    selection(ctx).is_some_and(|state| state.parts[0].widget == widget)
}

pub(super) fn copy_parts(
    ctx: &egui::Context,
    project: Uuid,
    widget: Id,
    continuous: Option<(usize, &[Uuid])>,
) -> Option<Arc<[Part]>> {
    selection(ctx)
        .filter(|state| {
            state.project == project
                && state.parts[0].widget == widget
                && state.view.matches(widget, continuous)
        })
        .map(|state| state.parts)
}

pub(super) fn queue(ctx: &egui::Context, widget: Id, change: Change) -> bool {
    let Some(mut state) = selection(ctx).filter(|state| state.parts[0].widget == widget) else {
        return false;
    };
    state.pending = Some(change);
    let id = state_id(ctx);
    ctx.data_mut(|data| data.insert_temp(id, state));
    true
}

pub(super) fn lookup(ctx: &egui::Context, document: Uuid, widget: Id, style: Uuid) {
    let id = state_id(ctx).with("lookup");
    ctx.data_mut(|data| data.insert_temp(id, (document, widget, style)));
}

pub(super) fn take_lookup(ctx: &egui::Context) -> Option<(Uuid, Id, Uuid)> {
    let id = state_id(ctx).with("lookup");
    ctx.data_mut(|data| {
        let request = data.get_temp(id);
        data.remove::<(Uuid, Id, Uuid)>(id);
        request
    })
}

pub(super) fn text_hash(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
pub(super) fn selected_parts(ctx: &egui::Context) -> Vec<(Uuid, Range<usize>)> {
    selection(ctx).map_or_else(Vec::new, |state| {
        state
            .parts
            .iter()
            .map(|part| (part.document, part.range.clone()))
            .collect()
    })
}

#[cfg(test)]
pub(super) fn set_primary_range_for_test(ctx: &egui::Context, range: Range<usize>) {
    let mut selection = stored_selection(ctx).unwrap();
    Arc::make_mut(&mut selection.parts)[0].range = range;
    let id = state_id(ctx);
    ctx.data_mut(|data| data.insert_temp(id, selection));
}

pub(super) fn validate_view(
    ctx: &egui::Context,
    project: Uuid,
    widget: Id,
    continuous: Option<(usize, &[Uuid])>,
    writable: bool,
) {
    if let Some(state) = selection(ctx)
        && (project != state.project || !state.view.matches(widget, continuous) || !writable)
    {
        invalidate(ctx);
    }
}

pub(super) fn validate_continuous(
    ctx: &egui::Context,
    pane: usize,
    scope: Id,
    shown: &[Uuid],
    writable: bool,
) {
    if let Some(state) = selection(ctx)
        && let View::Continuous {
            pane: expected,
            scope: expected_scope,
            documents,
        } = &state.view
        && *expected == pane
        && (*expected_scope != Some(scope) || documents.as_ref() != shown || !writable)
    {
        invalidate(ctx);
    }
}

#[derive(Clone, Copy)]
pub(super) enum Removal {
    Delete,
    Cut,
}

impl Removal {
    fn label(self) -> &'static str {
        match self {
            Self::Delete => "Delete",
            Self::Cut => "Cut",
        }
    }
}

fn moves_caret(event: &egui::Event) -> bool {
    let egui::Event::Key {
        key,
        pressed: true,
        modifiers,
        ..
    } = event
    else {
        return false;
    };
    matches!(
        key,
        Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
    ) || (*key == Key::A && modifiers.command)
}

pub(super) fn guard_input(
    ctx: &egui::Context,
    project: &Project,
    manuscript_focus: bool,
) -> (Option<Id>, Option<(Id, Removal)>) {
    let typing_id = state_id(ctx).with("typing");
    ctx.data_mut(|data| data.remove::<Vec<egui::Event>>(typing_id));
    let Some(mut state) = stored_selection(ctx) else {
        return (None, None);
    };
    let widget = state.parts[0].widget;
    let editor_focused = ctx.memory(|memory| memory.has_focus(widget));
    let first = &state.parts[0];
    let primary_matches = state.project == project.id
        && project.get(first.document).is_some_and(|item| {
            let title = matches!(state.view, View::Continuous { pane, .. }
            if scrivenings::title_id(first.document, pane != 0) == widget);
            let text = if title { &item.title } else { &item.text };
            text_hash(text) == first.text_hash
        });
    if !primary_matches && !state.primary_stale {
        state.primary_stale = true;
        let id = state_id(ctx);
        ctx.data_mut(|data| data.insert_temp(id, state.clone()));
    }
    let active = !state.invalid && state.project == project.id;
    let valid = active && !state.primary_stale;
    let (moves_caret, has_text) = ctx.input(|input| {
        let moves_caret = input.events.iter().any(moves_caret);
        let has_text = input
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::Text(_) | egui::Event::Ime(_)));
        (moves_caret, has_text)
    });
    if (!valid || !editor_focused)
        && (editor_focused || manuscript_focus)
        && moves_caret
        && !has_text
    {
        clear(ctx);
        return (None, None);
    }
    let (copy, removal, blocked, typing) = ctx.input_mut(|input| {
        let mut copy = false;
        let mut removal = None;
        let mut blocked = false;
        let mut typing = Vec::new();
        let interrupts_typing = moves_caret
            || input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Ime(egui::ImeEvent::Preedit(_) | egui::ImeEvent::Commit(_))
                        | egui::Event::PointerButton {
                            button: egui::PointerButton::Primary,
                            ..
                        }
                        | egui::Event::Key {
                            key: Key::Z | Key::Y,
                            pressed: true,
                            modifiers: egui::Modifiers { command: true, .. },
                            ..
                        }
                )
            });
        input.events.retain(|event| {
            match event {
                egui::Event::Key {
                    key: Key::Backspace | Key::Delete,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.is_none() && (editor_focused || manuscript_focus) => {
                    removal = Some(Removal::Delete)
                }
                egui::Event::Cut if editor_focused || manuscript_focus => {
                    removal = Some(Removal::Cut);
                }
                egui::Event::Key {
                    key: Key::X,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.matches_exact(egui::Modifiers::COMMAND)
                    && (editor_focused || manuscript_focus) =>
                {
                    removal = Some(Removal::Cut);
                }
                egui::Event::Text(text) if editor_focused || manuscript_focus => {
                    if valid
                        && editor_focused
                        && !interrupts_typing
                        && !text.is_empty()
                        && text.chars().all(|character| !character.is_control())
                    {
                        typing.push(event.clone());
                    } else {
                        blocked = true;
                    }
                }
                egui::Event::Ime(_) if editor_focused || manuscript_focus => {
                    blocked = true;
                }
                _ if !active || !editor_focused => return true,
                egui::Event::Copy => copy = true,
                egui::Event::Key {
                    key: Key::C,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.matches_exact(egui::Modifiers::COMMAND) => copy = true,
                egui::Event::Paste(_) => blocked = true,
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if matches!(key, Key::Backspace | Key::Delete | Key::Enter | Key::Tab)
                    || (modifiers.command && matches!(key, Key::C | Key::X | Key::V))
                    || (modifiers.ctrl && matches!(key, Key::H | Key::K | Key::U | Key::W)) =>
                {
                    blocked = true;
                }
                _ => return true,
            }
            false
        });
        (copy, removal, blocked, typing)
    });
    if !typing.is_empty() && removal.is_none() && !copy {
        ctx.data_mut(|data| data.insert_temp(typing_id, typing));
    }
    if blocked || (removal.is_some() && (!valid || !editor_focused)) {
        crate::beep();
    }
    (
        copy.then_some(widget),
        removal
            .filter(|_| valid && editor_focused)
            .map(|edit| (widget, edit)),
    )
}

// Release printable input only at the body editor that owns the primary range.
pub(super) fn release_typing(
    ui: &egui::Ui,
    project: Uuid,
    widget: Id,
    document: Uuid,
    text: &str,
    continuous: Option<(usize, &[Uuid])>,
) {
    let ctx = ui.ctx();
    let Some(state) = selection(ctx) else { return };
    let part = &state.parts[0];
    if widget != part.widget {
        return;
    }
    let typing_id = state_id(ctx).with("typing");
    let Some(events) = ctx.data_mut(|data| data.remove_temp::<Vec<egui::Event>>(typing_id)) else {
        return;
    };
    if state.primary_stale
        || state.project != project
        || part.document != document
        || !state.view.matches(widget, continuous)
        || !part.editable
        || !ui.is_enabled()
        || !ui.memory(|memory| memory.has_focus(widget))
        || part.range.is_empty()
        || text.get(part.range.clone()).is_none()
        || text_hash(text) != part.text_hash
        || find_view::character_cursor(text, part.range.clone()).as_sorted_char_range()
            != state.primary.as_sorted_char_range()
    {
        crate::beep();
        return;
    }
    clear(ctx);
    ui.input_mut(|input| input.events.extend(events));
}

pub(super) fn paint(ui: &egui::Ui, output: &egui::text_edit::TextEditOutput) {
    if output.response.clicked_by(egui::PointerButton::Primary) || output.response.drag_started() {
        clear(ui.ctx());
        return;
    }
    let Some(state) = selection(ui.ctx()) else {
        return;
    };
    let text = output.galley.text();
    let painter = ui.painter().with_clip_rect(output.text_clip_rect);
    for part in state
        .parts
        .iter()
        .skip(1)
        .filter(|part| part.widget == output.response.id)
    {
        let Some((prefix, selected)) = text
            .get(..part.range.start)
            .zip(text.get(part.range.clone()))
        else {
            continue;
        };
        let start = prefix.chars().count();
        let end = start + selected.chars().count();
        let mut offset = 0;
        for row in &output.galley.rows {
            let from = start.max(offset);
            let next = offset + row.char_count_including_newline();
            let to = end.min(next);
            if from < to {
                let visible = row.char_count_excluding_newline();
                let from = (from - offset).min(visible);
                let end = (to - offset).min(visible);
                let spans = if row.is_bidirectional() {
                    row.bidi_selection_spans(from..end)
                } else {
                    vec![row.x_offset(from)..row.x_offset(end)]
                };
                let color = ui.visuals().selection.bg_fill.gamma_multiply(0.65);
                for span in spans {
                    let rect = egui::Rect::from_min_max(
                        egui::pos2(row.pos.x + span.start, row.min_y()),
                        egui::pos2(row.pos.x + span.end, row.max_y()),
                    );
                    painter.rect_filled(rect.translate(output.galley_pos.to_vec2()), 0.0, color);
                }
                if to - offset > visible {
                    let min = egui::pos2(row.pos.x + row.x_offset(visible), row.min_y());
                    let rect = egui::Rect::from_min_size(
                        min,
                        egui::vec2(
                            (row.max_y() - row.min_y()) * 0.35,
                            row.max_y() - row.min_y(),
                        ),
                    );
                    painter.rect_filled(rect.translate(output.galley_pos.to_vec2()), 0.0, color);
                }
            }
            offset = next;
            if offset >= end {
                break;
            }
        }
    }
}

impl Workspace {
    pub(super) fn remove_style_selection(
        &mut self,
        ui: &egui::Ui,
        widget: Id,
        active_document: Uuid,
        pane: Option<usize>,
        removal: Removal,
    ) -> bool {
        let ctx = ui.ctx();
        let continuous =
            pane.map(|pane| (pane, self.formatting_editors.continuous[pane].as_slice()));
        if delete_target(ctx) != Some(widget) {
            return false;
        }
        let Some(parts) = copy_parts(ctx, self.project.id, widget, continuous) else {
            return false;
        };
        if parts[0].document != active_document {
            return false;
        }

        // Parts use field-local byte offsets. A divider has no editable field.
        // Keep range validation separate from all manuscript and history writes.
        let mut fields = Vec::new();
        let mut previous = None;
        for part in parts.iter() {
            let Some(item) = self.project.get(part.document) else {
                return false;
            };
            let (member, title) = if let Some((pane, documents)) = continuous {
                let Some(member) = documents.iter().position(|&id| id == part.document) else {
                    return false;
                };
                let secondary = pane != 0;
                if part.widget == scrivenings::body_id(part.document, secondary) {
                    (member, false)
                } else if part.widget == scrivenings::title_id(part.document, secondary)
                    && scrivenings::shows_title(item, self.preferences.scrivenings)
                {
                    (member, true)
                } else {
                    return false;
                }
            } else if part.document == active_document && part.widget == widget {
                (0, false)
            } else {
                return false;
            };
            let text = if title { &item.title } else { &item.text };
            let order = (member, !title);
            if !part.editable
                || !ctx
                    .read_response(part.widget)
                    .is_none_or(|response| response.enabled())
                || part.range.is_empty()
                || text.get(part.range.clone()).is_none()
                || match previous {
                    Some((field, end, hash)) if order == field => {
                        part.range.start < end || part.text_hash != hash
                    }
                    Some((field, ..)) if order < field => true,
                    _ => text_hash(text) != part.text_hash,
                }
            {
                return false;
            }
            fields.push(title);
            previous = Some((order, part.range.end, part.text_hash));
        }

        if matches!(removal, Removal::Cut) {
            let fragments = parts.iter().zip(&fields).map(|(part, &title)| {
                let item = self.project.get(part.document).expect("validated document");
                let (text, rich) = if title {
                    (item.title.as_str(), None)
                } else {
                    (item.text.as_str(), item.rich_text.as_ref())
                };
                (text, rich, part.range.clone())
            });
            if !crate::rich_clipboard::cut_selection(ctx, fragments, &self.project) {
                ctx.memory_mut(|memory| memory.request_focus(widget));
                return false;
            }
        }

        clear(ctx);
        let mut entries = Vec::new();
        let mut targets = self.project.targets.take();
        let mut offset = 0;
        for matching in parts.chunk_by(|left, right| left.document == right.document) {
            let first = &matching[0];
            let document = first.document;
            let in_writing = self.project.binder_parent_is_in_draft(document);
            let item = self.project.get_mut(document).expect("validated document");
            let titles = &fields[offset..offset + matching.len()];
            offset += matching.len();
            let mut before = rich_view::TextSnapshot::capture(ctx, first.widget, item);
            if titles.contains(&true) {
                before = before.with_title(item);
            }
            let original_body = titles.contains(&false).then(|| item.text.clone());
            for (part, &title) in matching.iter().zip(titles).rev() {
                if title {
                    item.title.replace_range(part.range.clone(), "");
                } else {
                    if let Some(rich) = &mut item.rich_text {
                        rich.reconcile_edit(&item.text, part.range.clone(), "");
                    }
                    let previous = item.script.as_ref().map(|_| item.text.clone());
                    item.text.replace_range(part.range.clone(), "");
                    if let (Some(script), Some(previous)) = (&mut item.script, previous) {
                        script.reconcile_text(&previous, &item.text);
                    }
                }
            }
            let mut index = 0;
            for field in matching.chunk_by(|left, right| left.widget == right.widget) {
                let part = &field[0];
                let text = if titles[index] {
                    &item.title
                } else {
                    &item.text
                };
                index += field.len();
                let start = part.range.start;
                find_view::select_and_scroll(
                    ctx,
                    part.widget,
                    text,
                    start..start,
                    part.widget == widget,
                );
            }
            if let Some(original) = original_body.as_ref() {
                item.mark_body_modified();
                let old = Document {
                    id: document,
                    text: original,
                    is_in_writing: in_writing && item.kind != Kind::Draft,
                    included: item.included,
                };
                targets.get_or_insert_with(Default::default).record_edit(
                    &old,
                    &Document {
                        text: &item.text,
                        ..old
                    },
                );
            } else {
                item.mark_modified();
            }
            entries.push((document, first.widget, before));
        }

        self.project.targets = targets;
        if let Some(pane) = pane {
            let session = &mut self.scrivenings_sessions[pane];
            session.clear_spanning_selection();
            session.current = Some(active_document);
            session
                .history
                .record_session_group(ui, &self.project, entries, removal.label());
        } else {
            self.shared_text_history
                .record_group(ui, &self.project, entries, removal.label());
        }
        self.find.clear_match();
        self.edited();
        ctx.request_repaint();
        true
    }

    pub(super) fn apply_style_selection_change(&mut self, ui: &egui::Ui) {
        let Some(mut state) = selection(ui.ctx()).filter(|state| state.project == self.project.id)
        else {
            return;
        };
        let Some(change) = state.pending.take() else {
            return;
        };
        let id = state_id(ui.ctx());
        ui.data_mut(|data| data.insert_temp(id, state.clone()));
        let documents = state
            .parts
            .chunk_by(|left, right| left.document == right.document);
        if documents.clone().any(|parts| {
            self.project
                .get(parts[0].document)
                .is_none_or(|item| text_hash(&item.text) != parts[0].text_hash)
        }) {
            invalidate(ui.ctx());
            crate::beep();
            return;
        }
        let library = matches!(change, Change::Named(_)).then(|| self.project.formatting.clone());
        let mut entries = Vec::new();
        let mut anchor = None;
        for parts in documents {
            let document = parts[0].document;
            let editor = parts[0].widget;
            let Some(item) = self.project.get_mut(document) else {
                continue;
            };
            if !parts.iter().any(|part| part.editable) {
                continue;
            }
            let before = rich_view::TextSnapshot::capture(ui.ctx(), editor, item);
            let mut rich = item.rich_text.clone().unwrap_or_default();
            let mut changed = false;
            for part in parts.iter().filter(|part| part.editable) {
                changed |= match change {
                    Change::Format(change) => rich.apply(&item.text, part.range.clone(), change),
                    Change::Named(id) => library.as_ref().unwrap().apply_style(
                        id,
                        &mut rich,
                        &item.text,
                        part.range.clone(),
                    ),
                };
            }
            if changed {
                item.rich_text = Some(rich);
                item.mark_body_modified();
                entries.push((document, editor, before));
            } else if document == state.parts[0].document {
                anchor = Some((document, editor, before));
            }
        }
        if !entries.is_empty() {
            if let Some(anchor) = anchor {
                entries.insert(0, anchor);
            }
            if let View::Continuous { pane, .. } = state.view {
                self.scrivenings_sessions[pane]
                    .history
                    .record_session_group(ui, &self.project, entries, "Change Formatting");
            } else {
                self.shared_text_history.record_group(
                    ui,
                    &self.project,
                    entries,
                    "Change Formatting",
                );
            }
            self.edited();
            ui.ctx().request_repaint();
        }
    }
}
