use std::ops::Range;

use scribbler::rich_text::{
    ListDefinition, ListKind, ListMarkerStyle, ListPrefix, RichText, alphabetic_list_ordinal,
};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Bullets,
    Numbered,
    Alphabetic,
    Remove,
    Indent,
    Outdent,
    Renumber,
    SoftBreak,
}

#[derive(Clone, Copy)]
enum Marker {
    Bullet,
    Number(usize),
    Alphabetic(usize),
}

impl Marker {
    fn style(self) -> ListMarkerStyle {
        let prefix = String::new();
        let suffix = ".".into();
        match self {
            Self::Bullet => ListMarkerStyle::Bullet("•".into()),
            Self::Number(_) => ListMarkerStyle::Decimal { prefix, suffix },
            Self::Alphabetic(_) => ListMarkerStyle::LowerAlpha { prefix, suffix },
        }
    }

    fn ordinal(self) -> usize {
        match self {
            Self::Bullet => 1,
            Self::Number(number) | Self::Alphabetic(number) => number,
        }
    }
}

struct Edit {
    range: Range<usize>,
    replacement: String,
    mark: Option<ListPrefix>,
}

pub(super) fn apply(
    text: &mut String,
    rich: &mut Option<RichText>,
    selection: Range<usize>,
    command: Command,
) -> bool {
    if matches!(command, Command::SoftBreak) {
        let rich = rich.get_or_insert_default();
        let offset = selection.start;
        if !rich.reconcile_edit(text, selection.clone(), "\n") {
            return false;
        }
        text.replace_range(selection, "\n");
        rich.mark_soft_break(text, offset);
        return true;
    }
    let (marks, soft_breaks) = rich.as_ref().map_or((&[][..], &[][..]), |rich| {
        (rich.list_prefixes(), rich.soft_breaks())
    });
    let edits = edits(text, selection, command, marks, soft_breaks);
    apply_edits(text, rich, edits)
}

fn apply_edits(text: &mut String, rich: &mut Option<RichText>, edits: Vec<Edit>) -> bool {
    let mut changed = false;
    for edit in edits.into_iter().rev() {
        if text[edit.range.clone()] != edit.replacement {
            if let Some(rich) = rich {
                rich.reconcile_edit(text, edit.range.clone(), &edit.replacement);
            }
            text.replace_range(edit.range.clone(), &edit.replacement);
            changed = true;
        }
        if let Some(mark) = edit.mark {
            changed |= rich.get_or_insert_default().set_list_prefix(text, mark);
        } else if let Some(rich) = rich {
            changed |= rich.remove_list_prefix(edit.range.start);
        }
    }
    changed
}

fn paragraphs<'a>(
    text: &'a str,
    soft_breaks: &'a [usize],
) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut start = 0;
    text.match_indices('\n')
        .map(|(offset, _)| offset)
        .filter(|offset| soft_breaks.binary_search(offset).is_err())
        .chain(std::iter::once(text.len()))
        .map(move |end| {
            let range = start..end;
            start = end + 1;
            range
        })
}

fn mark_at(marks: &[ListPrefix], start: usize) -> Option<&ListPrefix> {
    marks
        .binary_search_by_key(&start, |mark| mark.range.start)
        .ok()
        .map(|index| &marks[index])
}

fn selected_list<'a>(text: &str, rich: &'a RichText, start: usize) -> Option<&'a ListPrefix> {
    if start >= text.len() || !text.is_char_boundary(start) {
        return None;
    }
    let paragraph = text[..start]
        .rmatch_indices('\n')
        .map(|(offset, _)| offset)
        .find(|offset| rich.soft_breaks().binary_search(offset).is_err())
        .map_or(0, |offset| offset + 1);
    mark_at(rich.list_prefixes(), paragraph).filter(|mark| mark.is_valid(text))
}

pub(super) fn can_repair(text: &str, rich: Option<&RichText>, start: usize) -> bool {
    rich.is_some_and(|rich| selected_list(text, rich, start).is_some())
}

fn legacy_marker(text: &str, mark: &ListPrefix) -> Option<Marker> {
    let prefix = text
        .get(mark.range.clone())?
        .trim_start_matches([' ', '\t']);
    parse_marker(prefix, true).0
}

/// Repairs one segment and translates both endpoints through its prefix edits.
pub(super) fn repair(
    text: &mut String,
    rich: &mut Option<RichText>,
    selection: Range<usize>,
) -> Option<Range<usize>> {
    let document = rich.as_ref()?;
    let selected = selected_list(text, document, selection.start)?;
    if !text.is_char_boundary(selection.end) {
        return None;
    }
    let style = match &selected.list {
        Some(list) => list.style.clone(),
        None => legacy_marker(text, selected)?.style(),
    };
    let belongs = |mark: &ListPrefix| match (&selected.list, &mark.list) {
        (Some(selected), Some(list)) => selected.id == list.id,
        (None, None) => legacy_marker(text, mark).is_some_and(|marker| marker.style() == style),
        _ => false,
    };
    let mut segment = Vec::new();
    for paragraph in paragraphs(text, document.soft_breaks()) {
        match mark_at(document.list_prefixes(), paragraph.start).filter(|mark| mark.is_valid(text))
        {
            Some(mark) if mark.depth > selected.depth => continue,
            Some(mark) if mark.depth == selected.depth && belongs(mark) => segment.push(mark),
            _ if paragraph.start > selected.range.start => break,
            _ => segment.clear(),
        }
    }
    let start = selected.list.as_ref().map_or(1, |list| list.start);
    let edits: Vec<_> = segment
        .into_iter()
        .enumerate()
        .map(|(index, mark)| {
            let prefix = &text[mark.range.clone()];
            let ordinal = start.saturating_add(index);
            let marker = style.marker(ordinal);
            let replacement = if let Some(indent) = mark.tab_delimited_indent(prefix) {
                format!("{}\t{marker}\t", &prefix[..indent])
            } else if prefix.is_empty() {
                format!("\t{marker}\t")
            } else {
                let indent = prefix.len() - prefix.trim_start_matches([' ', '\t']).len();
                format!("{}{marker} ", &prefix[..indent])
            };
            let replacement_mark = ListPrefix {
                range: mark.range.start..mark.range.start + replacement.len(),
                kind: style.kind(ordinal),
                ..mark.clone()
            };
            Edit {
                range: mark.range.clone(),
                replacement,
                mark: Some(replacement_mark),
            }
        })
        .collect();
    let mut adjusted = selection;
    for edit in edits.iter().rev() {
        let translate = |offset: usize| {
            if offset >= edit.range.end {
                edit.range.start + edit.replacement.len() + (offset - edit.range.end)
            } else if offset > edit.range.start {
                let mut local = (offset - edit.range.start).min(edit.replacement.len());
                while !edit.replacement.is_char_boundary(local) {
                    local -= 1;
                }
                edit.range.start + local
            } else {
                offset
            }
        };
        adjusted = translate(adjusted.start)..translate(adjusted.end);
    }
    apply_edits(text, rich, edits).then_some(adjusted)
}

fn edits(
    text: &str,
    selection: Range<usize>,
    command: Command,
    marks: &[ListPrefix],
    soft_breaks: &[usize],
) -> Vec<Edit> {
    let mut result = Vec::new();
    let mut counters = Vec::new();
    let mut groups: Vec<Option<ListDefinition>> = Vec::new();
    for paragraph in paragraphs(text, soft_breaks) {
        let offset = paragraph.start;
        let end = paragraph.end;
        let line = &text[paragraph];
        let selected = if selection.is_empty() {
            (offset..=end).contains(&selection.start)
        } else {
            offset < selection.end && end >= selection.start
        };
        let indent = line
            .bytes()
            .take_while(|ch| matches!(ch, b' ' | b'\t'))
            .count();
        let text_level = line[..indent]
            .bytes()
            .map(|ch| if ch == b'\t' { 4 } else { 1 })
            .sum::<usize>()
            / 4;
        let marked = mark_at(marks, offset).filter(|mark| mark.is_valid(text));
        let (parsed, size) = parse_marker(&line[indent..], marked.is_some());
        let level = marked.map_or(text_level, |mark| mark.depth);
        let marker = marked.map_or(parsed, |mark| {
            let ordinal = match mark.kind {
                ListKind::Bullet => return Some(Marker::Bullet),
                ListKind::Numbered(ordinal) => ordinal,
            };
            match mark.list.as_ref().map(|list| &list.style) {
                Some(
                    ListMarkerStyle::LowerAlpha { .. }
                    | ListMarkerStyle::UpperAlpha { .. }
                    | ListMarkerStyle::LowerAlphaCyclic { .. }
                    | ListMarkerStyle::UpperAlphaCyclic { .. },
                ) => Some(Marker::Alphabetic(ordinal)),
                Some(_) => Some(Marker::Number(ordinal)),
                None => parsed,
            }
        });
        let mut output = marker;
        let mut new_level = level;
        if selected {
            match command {
                Command::Bullets => output = Some(Marker::Bullet),
                Command::Numbered => output = Some(Marker::Number(1)),
                Command::Alphabetic => output = Some(Marker::Alphabetic(1)),
                Command::Remove => output = None,
                Command::Indent if marker.is_some() => new_level = level + 1,
                Command::Outdent if marker.is_some() => new_level = level.saturating_sub(1),
                _ => {}
            }
        }
        counters.truncate(new_level + 1);
        if let Some(marker @ (Marker::Number(number) | Marker::Alphabetic(number))) = output {
            counters.resize(new_level + 1, 0_usize);
            let counter = &mut counters[new_level];
            *counter = if selected
                && matches!(
                    command,
                    Command::Numbered | Command::Alphabetic | Command::Renumber
                ) {
                counter.saturating_add(1)
            } else {
                number
            };
            output = Some(match marker {
                Marker::Alphabetic(_) => Marker::Alphabetic(*counter),
                _ => Marker::Number(*counter),
            });
        } else {
            counters.truncate(new_level);
        }
        groups.truncate(new_level + 1);
        if !selected || output.is_none() {
            groups.truncate(new_level);
        }
        if selected && (marker.is_some() || output.is_some()) {
            let mut replacement = String::new();
            let mark = output.map(|marker| {
                replacement = " ".repeat(new_level * 4);
                let preserve_style = matches!(
                    command,
                    Command::Indent | Command::Outdent | Command::Renumber
                );
                let style = marked
                    .and_then(|mark| mark.list.as_ref())
                    .filter(|_| preserve_style)
                    .map_or_else(|| marker.style(), |list| list.style.clone());
                replacement.push_str(&style.marker(marker.ordinal()));
                replacement.push(' ');
                let kind = style.kind(marker.ordinal());
                let existing = marked
                    .filter(|mark| mark.depth == new_level)
                    .and_then(|mark| mark.list.as_ref())
                    .filter(|list| list.style == style);
                groups.resize_with(new_level + 1, || None);
                let group = &mut groups[new_level];
                if let Some(existing) = existing {
                    *group = Some(existing.clone());
                } else if group.as_ref().is_none_or(|list| list.style != style) {
                    *group = Some(ListDefinition {
                        id: Uuid::new_v4(),
                        start: 1,
                        style,
                    });
                }
                ListPrefix {
                    range: offset..offset + replacement.len(),
                    depth: new_level,
                    kind,
                    list: group.clone(),
                }
            });
            let range = marked.map_or(offset..offset + indent + size, |mark| mark.range.clone());
            result.push(Edit {
                range,
                replacement,
                mark,
            });
        }
    }
    result
}

fn parse_marker(line: &str, marked: bool) -> (Option<Marker>, usize) {
    for bullet in ["• ", "- ", "* "] {
        if line.starts_with(bullet) {
            return (Some(Marker::Bullet), bullet.len());
        }
    }
    if let Some((value, _)) = line.split_once(". ") {
        if !value.is_empty()
            && value.bytes().all(|ch| ch.is_ascii_digit())
            && let Ok(number) = value.parse::<usize>()
        {
            return (Some(Marker::Number(number)), value.len() + 2);
        }
        if (marked || value.len() == 1)
            && let Some(number) = alphabetic_list_ordinal(value)
        {
            return (Some(Marker::Alphabetic(number)), value.len() + 2);
        }
    }
    (None, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, range: Range<usize>, command: Command) -> String {
        let mut updated = text.to_owned();
        for edit in edits(text, range, command, &[], &[]).into_iter().rev() {
            updated.replace_range(edit.range, &edit.replacement);
        }
        updated
    }

    #[test]
    fn nested_lists_keep_level_specific_numbering_and_unselected_paragraphs() {
        let source = "1. First\n    • Child\n9. Last\nAfter";
        let end = source.find("After").unwrap();
        assert_eq!(
            apply(source, 0..end, Command::Renumber),
            "1. First\n    • Child\n2. Last\nAfter"
        );
        let child = source.find("Child").unwrap();
        assert_eq!(
            apply(source, child..child, Command::Outdent),
            "1. First\n• Child\n9. Last\nAfter"
        );
        assert_eq!(apply("é\n😀", 0..2, Command::Numbered), "1. é\n😀");
    }

    #[test]
    fn editor_commands_mark_unchanged_prefixes_and_keep_authored_markdown_literal() {
        let mut text = "• First\n    Next\n- Authored".to_owned();
        let mut rich = None;
        assert!(super::apply(&mut text, &mut rich, 0..0, Command::Bullets));
        assert!(!super::apply(&mut text, &mut rich, 0..0, Command::Bullets));
        let next = text.find("Next").unwrap();
        assert!(super::apply(
            &mut text,
            &mut rich,
            next..next,
            Command::Alphabetic
        ));
        let after_next = text.find("\n-").unwrap();
        assert!(super::apply(
            &mut text,
            &mut rich,
            after_next..after_next,
            Command::SoftBreak
        ));
        assert_eq!(text, "• First\n    a. Next\n\n- Authored");
        let marks = rich.as_ref().unwrap().list_prefixes();
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].kind, ListKind::Bullet);
        assert_eq!(marks[1].kind, ListKind::Numbered(1));
        assert_eq!(marks[1].depth, 1);
        assert_eq!(rich.as_ref().unwrap().soft_breaks(), &[after_next]);
        assert!(super::apply(&mut text, &mut rich, 0..0, Command::Remove));
        assert_eq!(rich.unwrap().list_prefixes().len(), 1);
    }
}

#[cfg(test)]
#[path = "list_edit/repair_tests.rs"]
mod repair_tests;
