use std::ops::Range;

use crate::rich_text::{AnnotationKind, RichText, TextColor};

const ANNOTATION_START: &str = r"{\Scrv_annot \color={";
const ANNOTATION_END: &str = r"\end_Scrv_annot}";
const FOOTNOTE_START: &str = r"{\Scrv_fn=";
const FOOTNOTE_END: &str = r"\end_Scrv_fn}";

struct Note {
    opening: Range<usize>,
    closing: Range<usize>,
    kind: AnnotationKind,
    color: Option<TextColor>,
}

pub(super) fn restore(text: &mut String, rich: &mut RichText) {
    let notes = find_notes(text);
    // Work backward so all stored framing offsets remain valid. The existing edit
    // remapper keeps formatting, links, Inspector notes, and attachment anchors.
    for note in notes.iter().rev() {
        for delimiter in [&note.closing, &note.opening] {
            rich.reconcile_edit(text, delimiter.clone(), "");
            text.replace_range(delimiter.clone(), "");
        }
    }

    let mut removed = 0;
    for note in notes {
        let start = note.opening.start - removed;
        let end = start + (note.closing.start - note.opening.end);
        if let Some(id) = rich.add_annotation(text, start..end, note.kind, "")
            && let Some(annotation) = rich.annotation_mut(id)
        {
            annotation.color = note.color;
        }
        removed += note.opening.len() + note.closing.len();
    }
}

fn find_notes(text: &str) -> Vec<Note> {
    let mut opening = None;
    let mut notes = Vec::new();
    for (at, marker) in text.match_indices(['{', '\\']) {
        let tail = &text[at..];
        if marker == "{" {
            if strip_prefix(tail, ANNOTATION_START).is_some() {
                opening = Some((at, AnnotationKind::InlineAnnotation));
            } else if strip_prefix(tail, FOOTNOTE_START).is_some() {
                opening = Some((at, AnnotationKind::InlineFootnote));
            }
            continue;
        }

        let Some((start, kind)) = opening else {
            continue;
        };
        let (prefix, suffix) = match kind {
            AnnotationKind::InlineAnnotation => (ANNOTATION_START, ANNOTATION_END),
            _ => (FOOTNOTE_START, FOOTNOTE_END),
        };
        if strip_prefix(tail, suffix).is_none() {
            continue;
        }
        opening = None;

        let header_end = start + prefix.len();
        let (body_start, color) = if kind == AnnotationKind::InlineAnnotation {
            let Some((header, after_color)) = text[header_end..at].split_once('}') else {
                continue;
            };
            let Some(body) = strip_prefix(after_color, r" \text=") else {
                continue;
            };
            let Some(color) = parse_color(header) else {
                continue;
            };
            (at - body.len(), Some(color))
        } else {
            (header_end, None)
        };
        if body_start < at {
            notes.push(Note {
                opening: start..body_start,
                closing: at..at + suffix.len(),
                kind,
                color,
            });
        }
    }
    notes
}

fn strip_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len())?
        .eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

fn parse_color(header: &str) -> Option<TextColor> {
    if let Some(hex) = header.strip_prefix('#') {
        return Some(
            hex_bytes(hex)
                .map(|[red, green, blue]| TextColor::rgb(red, green, blue))
                .unwrap_or(TextColor::rgb(255, 0, 0)),
        );
    }

    let mut parts = header.strip_prefix('\\')?.split('\\');
    let red = decimal_component(parts.next()?, "R=")?;
    let green = decimal_component(parts.next()?, "G=")?;
    let blue = decimal_component(parts.next()?, "B=")?;
    parts
        .next()
        .is_none()
        .then(|| TextColor::rgb(red, green, blue))
}

fn hex_bytes(hex: &str) -> Option<[u8; 3]> {
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..], 16).ok()?,
    ])
}

fn decimal_component(text: &str, prefix: &str) -> Option<u8> {
    let value = strip_prefix(text, prefix)?.parse::<f64>().ok()?;
    (0.0..=1.0)
        .contains(&value)
        .then(|| (value * 255.0).round() as u8)
}
