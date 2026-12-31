use super::{Section, page_geometry};
use crate::{
    compile::{CompileFormat, TableOptions},
    print::PageLayout,
    rich_text::Table,
};
use std::{borrow::Cow, io};

type StitchedTables<'a> = Vec<(usize, Cow<'a, Table>)>;

pub(in crate::compile) fn stitch<'a>(
    sections: &[Section<'a>],
    options: TableOptions,
    format: CompileFormat,
    design_layout: Option<&PageLayout>,
    width_limit_layout: Option<&PageLayout>,
) -> io::Result<Vec<StitchedTables<'a>>> {
    let mut output: Vec<StitchedTables<'a>> = sections.iter().map(|_| Vec::new()).collect();
    let mut previous = None;
    let mut origin = 0;

    for (section_index, section) in sections.iter().enumerate() {
        for placed in section.tables {
            let position = (section_index, placed.offset);
            let can_join =
                previous.is_some_and(|before| gap_is_whitespace(sections, before, position));
            if let Some((_, first)) = output[origin].last_mut()
                && can_join
                && first.column_count() == placed.table.column_count()
            {
                if matches!(first, Cow::Borrowed(_)) {
                    let widths = stitched_widths(first, format, design_layout, width_limit_layout);
                    first.to_mut().set_column_widths_twips(widths);
                }
                if !first
                    .to_mut()
                    .append_compile_rows(placed.table, options.blank_separator_row)
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "A stitched table exceeds the maximum grid size.",
                    ));
                }
            } else {
                origin = section_index;
                output[origin].push((placed.offset, Cow::Borrowed(placed.table)));
            }
            previous = Some(position);
        }
    }
    Ok(output)
}

fn gap_is_whitespace(
    sections: &[Section<'_>],
    (first, start): (usize, usize),
    (last, end): (usize, usize),
) -> bool {
    if first == last {
        return body_gap(&sections[first], start, end);
    }
    for (index, section) in sections.iter().enumerate().take(last + 1).skip(first) {
        if index > first
            && (section.page_break_before
                || !whitespace(section.title.unwrap_or_default())
                || !whitespace(section.subtitle.unwrap_or_default())
                || !whitespace(section.synopsis.unwrap_or_default())
                || (!section.notes_after_text && !whitespace(section.notes.unwrap_or_default())))
        {
            return false;
        }
        if index < last
            && section.notes_after_text
            && !whitespace(section.notes.unwrap_or_default())
        {
            return false;
        }
        let start = if index == first { start } else { 0 };
        let end = if index == last {
            end
        } else {
            section.text.unwrap_or_default().len()
        };
        if !body_gap(section, start, end) {
            return false;
        }
    }
    true
}

fn body_gap(section: &Section<'_>, start: usize, end: usize) -> bool {
    let text = section.text.unwrap_or_default();
    let in_gap = |offset| start <= offset && offset <= end;
    text.get(start..end).is_some_and(whitespace)
        && !section.images.iter().any(|image| in_gap(image.offset))
        && !section.inserts.iter().any(|insert| in_gap(insert.offset))
        && !section
            .comments
            .iter()
            .any(|comment| in_gap(comment.range.start) || in_gap(comment.range.end))
}

fn whitespace(text: &str) -> bool {
    text.chars()
        .all(|character| character != '\u{c}' && character.is_whitespace())
}

fn stitched_widths(
    first: &Table,
    format: CompileFormat,
    design_layout: Option<&PageLayout>,
    width_limit_layout: Option<&PageLayout>,
) -> Vec<u32> {
    let printable = |layout: &PageLayout| {
        let (paper, _, [_, right, _, left]) = page_geometry(layout);
        paper.saturating_sub(left.saturating_add(right))
    };
    let columns = first.column_count() as u32;
    let default_width = if format == CompileFormat::Docx {
        9_000
    } else {
        design_layout.map_or(9_360, printable)
    };
    let mut widths = (0..columns)
        .map(|column| {
            first
                .column_widths_twips()
                .get(column as usize)
                .copied()
                .filter(|width| *width > 0)
                .unwrap_or_else(|| {
                    if format == CompileFormat::Docx {
                        (default_width / columns).max(1)
                    } else {
                        let total = u64::from(default_width.max(columns));
                        let columns = u64::from(columns);
                        let column = u64::from(column);
                        (total * (column + 1) / columns - total * column / columns) as u32
                    }
                })
        })
        .collect::<Vec<_>>();
    if let Some(width_limit_layout) = width_limit_layout {
        let (last, preceding) = widths
            .split_last_mut()
            .expect("validated table has columns");
        let preceding = preceding.iter().map(|&width| u64::from(width)).sum::<u64>();
        if let Some(remaining) = u64::from(printable(width_limit_layout))
            .checked_sub(preceding)
            .filter(|remaining| *remaining > 0)
        {
            *last = (*last).min(remaining as u32);
        }
    }
    widths
}

#[cfg(test)]
mod tests;
