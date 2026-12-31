use std::ops::Range;

use uuid::Uuid;

use crate::{
    project::{Item, Project},
    rich_text::{CharacterFormat, FormattingLibrary, StyleKind, paragraph_breaks},
};

#[derive(Clone, Copy)]
enum Assignment {
    Character(Uuid),
    Paragraph(Uuid),
    Unstyled,
}

pub fn next_same_style(
    project: &Project,
    documents: &[Uuid],
    origin: Uuid,
    byte: usize,
    whole_paragraphs: bool,
) -> Option<(Uuid, Range<usize>)> {
    let index = documents.iter().position(|id| *id == origin)?;
    let item = project.get(origin)?;
    let byte = sample_byte(item, byte)?;
    let library = &project.formatting;
    let assignment = assignment_at(item, library, byte, whole_paragraphs)?;
    let original = occurrences(item, library, assignment);
    let current = original.iter().find(|range| range.contains(&byte))?;
    if let Some(range) = original.iter().find(|range| range.start >= current.end) {
        return Some((origin, range.clone()));
    }
    for &document in documents[index + 1..].iter().chain(&documents[..index]) {
        if let Some(item) = project.get(document)
            && let Some(range) = occurrences(item, library, assignment).into_iter().next()
        {
            return Some((document, range));
        }
    }
    Some((origin, original.first()?.clone()))
}

pub fn all_same_style(
    project: &Project,
    documents: &[Uuid],
    origin: Uuid,
    byte: usize,
    style: Option<Uuid>,
) -> Vec<(Uuid, Range<usize>)> {
    let library = &project.formatting;
    let assignment = if let Some(id) = style {
        library
            .styles
            .iter()
            .find(|style| style.id == id)
            .map(|style| {
                if style.kind.is_paragraph() {
                    Assignment::Paragraph(id)
                } else {
                    Assignment::Character(id)
                }
            })
    } else {
        project
            .get(origin)
            .and_then(|item| assignment_at(item, library, sample_byte(item, byte)?, false))
    };
    let Some(assignment) = assignment else {
        return Vec::new();
    };
    documents
        .iter()
        .filter_map(|&id| project.get(id).map(|item| (id, item)))
        .flat_map(|(id, item)| {
            occurrences(item, library, assignment)
                .into_iter()
                .map(move |range| (id, range))
        })
        .collect()
}

fn sample_byte(item: &Item, byte: usize) -> Option<usize> {
    if byte == item.text.len() {
        item.text.char_indices().next_back().map(|(byte, _)| byte)
    } else {
        item.text.is_char_boundary(byte).then_some(byte)
    }
}

fn assignment_at(
    item: &Item,
    library: &FormattingLibrary,
    byte: usize,
    whole_paragraphs: bool,
) -> Option<Assignment> {
    let format = item
        .rich_text
        .as_ref()
        .map_or_else(CharacterFormat::default, |rich| rich.format_at(byte));
    let character = character_style_id(library, format).map(Assignment::Character);
    let (body, terminator) = paragraphs(item)
        .find(|(body, terminator)| body.contains(&byte) || terminator.contains(&byte))?;
    let paragraph = paragraph_assignments(item, library, body, terminator)
        .find(|(range, _)| range.contains(&byte))
        .and_then(|(_, assignment)| assignment)
        .map(Assignment::Paragraph);
    Some(
        if whole_paragraphs {
            paragraph.or(character)
        } else {
            character.or(paragraph)
        }
        .unwrap_or(Assignment::Unstyled),
    )
}

pub fn paragraph_boundary(item: &Item, byte: usize) -> bool {
    byte == 0
        || byte == item.text.len()
        || paragraph_terminators(item).any(|terminator| terminator.end == byte)
}

fn occurrences(
    item: &Item,
    library: &FormattingLibrary,
    assignment: Assignment,
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    if let Assignment::Character(id) = assignment {
        for span in item.rich_text.iter().flat_map(|rich| rich.spans()) {
            if span.format.named_style == Some(id) && item.text.get(span.range.clone()).is_some() {
                extend(&mut ranges, span.range.clone());
            }
        }
        return ranges;
    }
    let wanted = match assignment {
        Assignment::Paragraph(id) => Some(id),
        Assignment::Unstyled => None,
        Assignment::Character(_) => unreachable!("character assignments handled above"),
    };
    for (body, terminator) in paragraphs(item) {
        for (range, style) in paragraph_assignments(item, library, body, terminator) {
            if style == wanted {
                extend(&mut ranges, range);
            }
        }
    }
    ranges
}

fn paragraph_assignments<'a>(
    item: &'a Item,
    library: &'a FormattingLibrary,
    body: Range<usize>,
    terminator: Range<usize>,
) -> impl Iterator<Item = (Range<usize>, Option<Uuid>)> + 'a {
    let paragraph = body.start..terminator.end;
    let spans = overlapping_spans(item, &paragraph);
    let (legacy, exact) = if spans
        .clone()
        .any(|span| span.format.paragraph_named_style.is_some())
    {
        (None, paragraph)
    } else {
        let id = spans
            .clone()
            .find_map(|span| paragraph_style_id(library, span.format));
        (Some((body, id)), terminator)
    };
    let end = exact.end;
    let mut position = exact.start;
    let assignments = overlapping_spans(item, &exact)
        .map(move |span| {
            (
                span.range.start.max(exact.start)..span.range.end.min(end),
                paragraph_style_id(library, span.format),
            )
        })
        .chain(std::iter::once((end..end, None)))
        .flat_map(move |(range, style)| {
            let gap = position..range.start;
            position = range.end;
            [(gap, None), (range, style)]
        });
    legacy.into_iter().chain(assignments)
}

fn character_style_id(library: &FormattingLibrary, format: CharacterFormat) -> Option<Uuid> {
    format.named_style.filter(|id| {
        library
            .styles
            .iter()
            .any(|style| style.id == *id && style.kind == StyleKind::Character)
    })
}

fn paragraph_style_id(library: &FormattingLibrary, format: CharacterFormat) -> Option<Uuid> {
    format.paragraph_style_identity().filter(|id| {
        library
            .styles
            .iter()
            .any(|style| style.id == *id && style.kind.is_paragraph())
    })
}

fn overlapping_spans<'a>(
    item: &'a Item,
    paragraph: &Range<usize>,
) -> std::slice::Iter<'a, crate::rich_text::FormatSpan> {
    let spans = item.rich_text.as_ref().map_or(&[][..], |rich| rich.spans());
    let start = spans.partition_point(|span| span.range.end <= paragraph.start);
    let end = spans.partition_point(|span| span.range.start < paragraph.end);
    spans[start..end].iter()
}

fn paragraph_terminators(item: &Item) -> impl Iterator<Item = Range<usize>> + '_ {
    let soft_breaks = item
        .rich_text
        .as_ref()
        .map_or(&[][..], |rich| rich.soft_breaks());
    paragraph_breaks(&item.text).filter(|range| soft_breaks.binary_search(&range.start).is_err())
}

fn paragraphs(item: &Item) -> impl Iterator<Item = (Range<usize>, Range<usize>)> + '_ {
    let end = item.text.len();
    paragraph_terminators(item)
        .chain(std::iter::once(end..end))
        .scan(0, |start, terminator| {
            let body = std::mem::replace(start, terminator.end)..terminator.start;
            Some((body, terminator))
        })
        .filter(|(body, terminator)| !body.is_empty() || !terminator.is_empty())
}

fn extend(ranges: &mut Vec<Range<usize>>, range: Range<usize>) {
    if range.is_empty() {
        return;
    }
    if let Some(previous) = ranges
        .last_mut()
        .filter(|previous| previous.end == range.start)
    {
        previous.end = range.end;
    } else {
        ranges.push(range);
    }
}
