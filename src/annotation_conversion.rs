use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use eframe::egui::{self, Id};
use scribbler::{
    project::{Item, Kind},
    rich_text::{
        Annotation, AnnotationKind, CharacterFormat, CommentDetails,
        DEFAULT_INLINE_ANNOTATION_COLOR, FormatChange, FormatSpan, RichText, TextColor,
    },
};
use uuid::Uuid;

use crate::{Workspace, rich_view, scrivenings};

const PLACEHOLDER: &str = "(Linked Comment)";
const FOOTNOTE_PLACEHOLDER: &str = "(Unattached Footnote)";

#[derive(Clone, Copy)]
pub(super) enum Direction {
    InspectorComment,
    InlineAnnotation,
    InspectorFootnote,
    InlineFootnote,
}

impl Direction {
    fn label(self) -> &'static str {
        match self {
            Self::InspectorComment => "Convert Inline Annotations to Inspector Comments",
            Self::InlineAnnotation => "Convert Inspector Comments to Inline Annotations",
            Self::InspectorFootnote => "Convert Inline Footnotes to Inspector Footnotes",
            Self::InlineFootnote => "Convert Inspector Footnotes to Inline Footnotes",
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::InspectorComment => "Convert Annotations",
            Self::InlineAnnotation => "Convert Comments",
            Self::InspectorFootnote | Self::InlineFootnote => "Convert Footnotes",
        }
    }

    fn kinds(self) -> (AnnotationKind, AnnotationKind) {
        use AnnotationKind::{Comment, Footnote, InlineAnnotation, InlineFootnote};
        match self {
            Self::InspectorComment => (InlineAnnotation, Comment),
            Self::InlineAnnotation => (Comment, InlineAnnotation),
            Self::InspectorFootnote => (InlineFootnote, Footnote),
            Self::InlineFootnote => (Footnote, InlineFootnote),
        }
    }

    fn accepts(self, note: &Annotation) -> bool {
        let (source, _) = self.kinds();
        note.kind == source && (source.is_inline() || !note.body_missing)
    }

    fn color(self, source: Option<TextColor>) -> TextColor {
        let rgb = match source {
            Some(color) => color,
            None if matches!(self, Self::InspectorComment) => DEFAULT_INLINE_ANNOTATION_COLOR,
            None => return TextColor::rgb(255, 0, 0),
        };
        let channels = [rgb.red, rgb.green, rgb.blue].map(|byte| f64::from(byte) / 255.0);
        let min = channels.into_iter().fold(1.0_f64, f64::min);
        let max = channels.into_iter().fold(0.0_f64, f64::max);
        let lightness = (max + min) / 2.0;
        let target = if matches!(self, Self::InspectorComment) {
            (lightness * 2.5).clamp(0.89, 0.97)
        } else {
            lightness * 0.4
        };
        // Scale the channel offsets around lightness to retain HSL hue and saturation.
        let scale = if max == min {
            0.0
        } else {
            (1.0 - (2.0 * target - 1.0).abs()) / (1.0 - (2.0 * lightness - 1.0).abs())
        };
        let [red, green, blue] = channels
            .map(|channel| ((target + (channel - lightness) * scale) * 255.0).round() as u8);
        TextColor::rgb(red, green, blue)
    }
}

fn editable(item: &Item) -> bool {
    matches!(item.kind, Kind::Text | Kind::Folder)
        && item.external_media.is_none()
        && (item.attachments.is_empty() || !item.text.is_empty())
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn anchor(
    text: &str,
    rich: &RichText,
    scope: &Range<usize>,
    position: usize,
    include_punctuation: bool,
) -> Option<Range<usize>> {
    let mut candidates = Vec::new();
    let mut start = None;
    for (relative, ch) in text[scope.clone()]
        .char_indices()
        .chain([(scope.len(), ' ')])
    {
        let at = scope.start + relative;
        if ch.is_alphanumeric() || ch == '_' {
            start.get_or_insert(at);
        } else {
            if let Some(start) = start.take() {
                candidates.push(start..at);
            }
            if include_punctuation
                && !ch.is_whitespace()
                && !ch.is_control()
                && ch != scribbler::rich_text::IMAGE_MARKER
            {
                candidates.push(at..at + ch.len_utf8());
            }
        }
    }
    candidates
        .into_iter()
        .filter(|candidate| {
            !rich
                .annotations()
                .iter()
                .any(|note| overlaps(candidate, &note.range))
                && !rich
                    .links()
                    .iter()
                    .any(|link| overlaps(candidate, &link.range))
        })
        .min_by_key(|candidate| {
            let distance =
                candidate.start.saturating_sub(position) + position.saturating_sub(candidate.end);
            (distance, candidate.end <= position)
        })
}

fn replace(
    item: &mut Item,
    rich: &mut RichText,
    range: Range<usize>,
    replacement: &str,
    cursor: &mut Range<usize>,
) {
    let remap = |at: usize| {
        if at <= range.start {
            at
        } else if at >= range.end {
            at - range.len() + replacement.len()
        } else {
            range.start
        }
    };
    *cursor = remap(cursor.start)..remap(cursor.end);
    rich.reconcile_edit(&item.text, range.clone(), replacement);
    if let Some(script) = &mut item.script {
        let old = item.text.clone();
        item.text.replace_range(range, replacement);
        script.reconcile_text(&old, &item.text);
    } else {
        item.text.replace_range(range, replacement);
    }
}

fn can_remove_inline(text: &str, rich: &RichText, source: &Annotation) -> bool {
    !rich
        .annotations()
        .iter()
        .any(|note| note.id != source.id && overlaps(&note.range, &source.range))
        && !text[source.range.clone()].contains(scribbler::rich_text::IMAGE_MARKER)
}

fn inline_body(text: &str, rich: &RichText, range: Range<usize>) -> (String, Vec<FormatSpan>) {
    let raw = &text[range.clone()];
    let trimmed = raw.trim_start();
    let start = range.start + raw.len() - trimmed.len();
    let body = trimmed.trim_end().to_owned();
    let end = start + body.len();
    let emphasis = rich
        .spans()
        .iter()
        .filter_map(|span| {
            let from = start.max(span.range.start);
            let to = end.min(span.range.end);
            let format = CharacterFormat {
                bold: span.format.bold,
                italic: span.format.italic,
                underline: span.format.underline,
                strikethrough: span.format.strikethrough,
                ..Default::default()
            };
            (from < to && format != CharacterFormat::default()).then(|| FormatSpan {
                range: from - start..to - start,
                format,
            })
        })
        .collect();
    (body, emphasis)
}

fn resolve_named_footnotes(
    item: &mut Item,
    rich: &mut RichText,
    sources: &[Annotation],
    scope: &mut Range<usize>,
    cursor: &mut Range<usize>,
) -> HashMap<Uuid, (String, Vec<FormatSpan>)> {
    let mut names = HashMap::new();
    let mut definitions = HashSet::new();
    let mut references = HashMap::new();
    // Sources are in reverse edit order. Match against the original text in reading order.
    for source in sources {
        let name = item.text[source.range.clone()].trim();
        if !(name.starts_with('[')
            && name.ends_with(']')
            && name.encode_utf16().take(3).count() == 3
            && can_remove_inline(&item.text, rich, source))
        {
            continue;
        }
        let definition = names.entry(name).or_insert_with(|| {
            sources.iter().rev().find_map(|candidate| {
                let raw = &item.text[candidate.range.clone()];
                let trimmed = raw.trim_start();
                let tail = trimmed.trim_end().strip_prefix(name)?;
                if tail.is_empty() || !can_remove_inline(&item.text, rich, candidate) {
                    return None;
                }
                let body_start = candidate.range.start + raw.len() - trimmed.len() + name.len();
                definitions.insert(candidate.id);
                Some(inline_body(
                    &item.text,
                    rich,
                    body_start..candidate.range.end,
                ))
            })
        });
        if let Some(body) = definition {
            references.insert(source.id, body.clone());
        }
    }

    // Remove definitions before choosing manuscript anchors for any of the resulting notes.
    for source in sources
        .iter()
        .filter(|source| definitions.contains(&source.id))
    {
        let start = source.range.start;
        scope.start = scope.start.min(start);
        let whitespace_start = scope.start + item.text[scope.start..start].trim_end().len();
        // Keep existing annotations and links on the whitespace immediately before a definition.
        let start = rich
            .annotations()
            .iter()
            .map(|note| &note.range)
            .chain(rich.links().iter().map(|link| &link.range))
            .filter(|range| range.start < start)
            .map(|range| range.end.min(start))
            .fold(whitespace_start, usize::max);
        let edit = start..source.range.end;
        rich.remove_annotation(source.id);
        scope.end -= edit.len();
        replace(item, rich, edit, "", cursor);
    }
    references
}

struct ConversionOptions<'a> {
    author: &'a str,
    include_punctuation: bool,
    footnote_marker: Option<&'a str>,
}

fn convert_item(
    item: &mut Item,
    direction: Direction,
    mut scope: Range<usize>,
    cursor: &mut Range<usize>,
    options: &ConversionOptions<'_>,
) -> bool {
    let (source_kind, target_kind) = direction.kinds();
    let footnotes = matches!(
        direction,
        Direction::InspectorFootnote | Direction::InlineFootnote
    );
    let marker = options.footnote_marker.filter(|_| footnotes);
    let Some(mut rich) = item.rich_text.take() else {
        return false;
    };
    let mut sources = rich
        .annotations()
        .iter()
        .filter(|note| {
            direction.accepts(note)
                && (scope.start <= note.range.start
                    || (footnotes && source_kind.is_inline() && scope.start < note.range.end))
                && note.range.end <= scope.end
                && item
                    .text
                    .get(note.range.clone())
                    .is_some_and(|text| !text.is_empty())
        })
        .cloned()
        .collect::<Vec<_>>();
    sources.sort_by_key(|note| std::cmp::Reverse((note.range.end, note.range.start)));
    let mut named_bodies = if matches!(direction, Direction::InspectorFootnote) {
        resolve_named_footnotes(item, &mut rich, &sources, &mut scope, cursor)
    } else {
        HashMap::new()
    };
    let mut changed = !named_bodies.is_empty();

    for source in sources {
        let Some(source) = rich
            .annotations()
            .iter()
            .find(|note| note.id == source.id)
            .cloned()
        else {
            continue;
        };
        let range = source.range.clone();
        if source_kind.is_inline() {
            // Preserve manuscript metadata when the source contains another note or object.
            if !can_remove_inline(&item.text, &rich, &source) {
                continue;
            }
            let (body, emphasis) = named_bodies
                .remove(&source.id)
                .unwrap_or_else(|| inline_body(&item.text, &rich, range.clone()));
            rich.remove_annotation(source.id);
            let starts_at_note = scope.start >= range.start;
            scope.start = scope.start.min(range.start);
            replace(item, &mut rich, range.clone(), "", cursor);
            scope.end -= range.len();
            let at = range.start;
            let include_punctuation = footnotes || options.include_punctuation;
            let candidate = if marker.is_none() {
                anchor(&item.text, &rich, &scope, at, include_punctuation).or_else(|| {
                    if footnotes && starts_at_note {
                        anchor(&item.text, &rich, &(0..at), at, include_punctuation)
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            let anchor = candidate.unwrap_or_else(|| {
                let replacement = marker.unwrap_or(if footnotes {
                    FOOTNOTE_PLACEHOLDER
                } else {
                    PLACEHOLDER
                });
                replace(item, &mut rich, at..at, replacement, cursor);
                scope.end += replacement.len();
                at..at + replacement.len()
            });
            let id = rich
                .add_annotation(&item.text, anchor, target_kind, body)
                .expect("anchor is within the updated manuscript");
            let note = rich.annotation_mut(id).expect("linked note was added");
            if !footnotes {
                note.color = Some(direction.color(source.color));
            }
            if !footnotes || !emphasis.is_empty() {
                note.comment_details = Some(CommentDetails {
                    author: if footnotes {
                        String::new()
                    } else {
                        options.author.to_owned()
                    },
                    emphasis,
                });
            }
        } else {
            let remove_marker = marker.is_some_and(|marker| &item.text[range.clone()] == marker);
            let edit = if remove_marker {
                range.clone()
            } else {
                range.end..range.end
            };
            let at = edit.start;
            if remove_marker
                && (rich
                    .annotations()
                    .iter()
                    .any(|note| note.id != source.id && overlaps(&note.range, &edit))
                    || rich.links().iter().any(|link| overlaps(&link.range, &edit))
                    || item.text[edit.clone()].contains(scribbler::rich_text::IMAGE_MARKER))
            {
                continue;
            }
            if rich
                .annotations()
                .iter()
                .any(|note| note.id != source.id && note.range.start < at && at < note.range.end)
                || rich
                    .links()
                    .iter()
                    .any(|link| link.range.start < at && at < link.range.end)
            {
                continue;
            }
            let insertion = format!(" {}", source.body);
            rich.remove_annotation(source.id);
            replace(item, &mut rich, edit, &insertion, cursor);
            let inserted = at..at + insertion.len();
            rich.apply(&item.text, inserted.clone(), FormatChange::Clear);
            if let Some(details) = source.comment_details {
                for span in details.emphasis {
                    if source.body.get(span.range.clone()).is_some() {
                        rich.apply(
                            &item.text,
                            at + 1 + span.range.start..at + 1 + span.range.end,
                            FormatChange::Set(span.format),
                        );
                    }
                }
            }
            let id = rich
                .add_annotation(&item.text, inserted, target_kind, "")
                .expect("inserted span is disjoint from other inline notes");
            if !footnotes {
                rich.annotation_mut(id)
                    .expect("inline note was added")
                    .color = Some(direction.color(source.color));
            }
        }
        changed = true;
    }
    item.rich_text = Some(rich);
    changed
}

pub(super) fn menu(ui: &mut egui::Ui, enabled: bool) -> Option<Direction> {
    let mut command = None;
    ui.menu_button("Transformations", |ui| {
        for direction in [
            Direction::InspectorComment,
            Direction::InlineAnnotation,
            Direction::InspectorFootnote,
            Direction::InlineFootnote,
        ] {
            if ui
                .add_enabled(enabled, egui::Button::new(direction.label()))
                .clicked()
            {
                command = Some(direction);
                ui.close();
            }
        }
    });
    command
}

impl Workspace {
    fn annotation_transformation_target(&self, ui: &egui::Ui) -> Option<(Uuid, Id)> {
        self.editor_history_target(ui)
            .map(|(body, item)| (item.id, body))
            .or_else(|| {
                let (document, body) = self.completion.active_editor()?;
                let focused = ui.memory(|memory| memory.focused());
                (focused == Some(body)
                    || (focused.is_none()
                        && self
                            .typewriter_focus
                            .is_some_and(|(_, editor)| editor == body)))
                .then_some((document, body))
            })
    }

    pub(super) fn annotation_transformations(&mut self, ui: &mut egui::Ui) {
        let target = self
            .annotation_transformation_target(ui)
            .filter(|(_, body)| !crate::style_selection::active(ui.ctx(), *body));
        let enabled = target
            .and_then(|(id, _)| self.project.get(id))
            .is_some_and(editable);
        if let Some(direction) = menu(ui, enabled)
            && let Some((document, body)) = target
        {
            self.convert_active_annotations(ui, document, body, direction);
        }
    }

    fn convert_active_annotations(
        &mut self,
        ui: &egui::Ui,
        document: Uuid,
        body: Id,
        direction: Direction,
    ) -> bool {
        let secondary = body == scrivenings::body_id(document, true);
        let pane = usize::from(secondary);
        let documents = &self.formatting_editors.previous_continuous[pane];
        let selection =
            self.scrivenings_sessions[pane].conversion_selection(ui.ctx(), documents, secondary);
        let scopes = self.annotation_scopes(ui, document, body, documents, selection);
        let changed = self.convert_annotations(ui, (document, body), scopes, direction);
        if changed && selection.is_some() {
            self.scrivenings_sessions[pane].clear_spanning_selection();
        }
        changed
    }

    fn annotation_scopes(
        &self,
        ui: &egui::Ui,
        document: Uuid,
        body: Id,
        documents: &[Uuid],
        spanning: Option<scrivenings::ConversionSelection>,
    ) -> Vec<Scope> {
        let Some(item) = self.project.get(document) else {
            return Vec::new();
        };
        let ordinary_selection = rich_view::selected_bytes(ui.ctx(), body, &item.text);
        let secondary = body == scrivenings::body_id(document, true);
        if !documents.contains(&document) || body != scrivenings::body_id(document, secondary) {
            return vec![Scope {
                document,
                body,
                range: ordinary_selection.unwrap_or(0..item.text.len()),
            }];
        }
        if let Some(selection) = spanning
            && let Some(start) = documents.iter().position(|id| *id == selection.start.0)
            && let Some(end) = documents.iter().position(|id| *id == selection.end.0)
        {
            return documents[start..=end]
                .iter()
                .enumerate()
                .filter_map(|(index, id)| {
                    let item = self.project.get(*id)?;
                    let from = if index == 0 {
                        crate::char_byte(&item.text, selection.start.1)?
                    } else {
                        0
                    };
                    let to = if index + start == end {
                        crate::char_byte(&item.text, selection.end.1)?
                    } else {
                        item.text.len()
                    };
                    Some(Scope {
                        document: *id,
                        body: scrivenings::body_id(*id, secondary),
                        range: from..to,
                    })
                })
                .collect();
        }
        if let Some(range) = ordinary_selection {
            return vec![Scope {
                document,
                body,
                range,
            }];
        }
        documents
            .iter()
            .filter_map(|id| {
                let item = self.project.get(*id)?;
                Some(Scope {
                    document: *id,
                    body: scrivenings::body_id(*id, secondary),
                    range: 0..item.text.len(),
                })
            })
            .collect()
    }

    pub(super) fn convert_reference_annotations(
        &mut self,
        ui: &egui::Ui,
        document: Uuid,
        body: Id,
        direction: Direction,
    ) {
        let scopes = self.annotation_scopes(ui, document, body, &[], None);
        self.convert_annotations(ui, (document, body), scopes, direction);
    }

    fn convert_annotations(
        &mut self,
        ui: &egui::Ui,
        focus: (Uuid, Id),
        scopes: Vec<Scope>,
        direction: Direction,
    ) -> bool {
        if !ui.is_enabled() {
            return false;
        }
        let mut entries = Vec::new();
        let marker = self
            .project
            .footnote_marker
            .active_text()
            .map(str::to_owned);
        let options = ConversionOptions {
            author: self.preferences.author.full_name.trim(),
            include_punctuation: self.preferences.punctuation.comment_anchor_punctuation,
            footnote_marker: marker.as_deref(),
        };
        for scope in scopes.into_iter().rev() {
            let Some(item) = self
                .project
                .get_mut(scope.document)
                .filter(|item| editable(item))
            else {
                continue;
            };
            let before = rich_view::TextSnapshot::capture(ui.ctx(), scope.body, item);
            let mut cursor =
                rich_view::cursor_bytes(ui.ctx(), scope.body, &item.text).unwrap_or_default();
            if convert_item(item, direction, scope.range, &mut cursor, &options) {
                let mut state =
                    egui::TextEdit::load_state(ui.ctx(), scope.body).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(item.text[..cursor.end].chars().count()),
                        egui::text::CCursor::new(item.text[..cursor.start].chars().count()),
                    )));
                state.clear_undoer();
                state.store(ui.ctx(), scope.body);
                item.mark_body_modified();
                entries.push((scope.document, scope.body, before));
            }
        }
        if entries.is_empty() {
            return false;
        }
        if !entries.iter().any(|(document, _, _)| *document == focus.0)
            && let Some(item) = self.project.get(focus.0)
        {
            entries.push((
                focus.0,
                focus.1,
                rich_view::TextSnapshot::capture(ui.ctx(), focus.1, item),
            ));
        }
        self.shared_text_history
            .record_group(ui, &self.project, entries, direction.action());
        self.find.clear_match();
        self.edited();
        ui.memory_mut(|memory| memory.request_focus(focus.1));
        ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
        true
    }
}

struct Scope {
    document: Uuid,
    body: Id,
    range: Range<usize>,
}

#[cfg(test)]
mod tests;
