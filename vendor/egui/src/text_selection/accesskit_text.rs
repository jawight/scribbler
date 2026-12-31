use std::ops::Range;

use emath::TSTransform;
use epaint::text::PlacedRow;

use crate::{Context, Galley, Id};

use super::{CCursorRange, text_cursor_state::is_word_char};

/// AccessKit's `word_starts` uses `u8` indices, so text runs cannot exceed this length.
pub(crate) const MAX_CHARS_PER_TEXT_RUN: usize = 255;

pub(super) fn text_runs(row: &PlacedRow) -> Vec<Range<usize>> {
    let end = row.char_count_including_newline();
    let mut start = 0;
    let mut runs = Vec::new();
    while start < end {
        let rtl = row.glyph_is_rtl(start);
        let next = (start + 1..(start + MAX_CHARS_PER_TEXT_RUN).min(end))
            .find(|&index| row.glyph_is_rtl(index) != rtl)
            .unwrap_or_else(|| (start + MAX_CHARS_PER_TEXT_RUN).min(end));
        runs.push(start..next);
        start = next;
    }
    if runs.is_empty() {
        runs.push(0..0);
    }
    runs
}

/// Convert a logical row and column to the corresponding accessible text run.
fn text_run_position(
    parent_id: Id,
    galley: &Galley,
    row: usize,
    column: usize,
) -> accesskit::TextPosition {
    let runs = galley.rows.get(row).map(text_runs).unwrap_or_default();
    let (chunk, character_index) = runs
        .iter()
        .enumerate()
        .find(|(_, range)| column <= range.end)
        .map_or((0, column), |(chunk, range)| (chunk, column - range.start));
    accesskit::TextPosition {
        node: parent_id.with(row).with(chunk).accesskit_id(),
        character_index,
    }
}

/// Update accesskit with the current text state.
pub fn update_accesskit_for_text_widget(
    ctx: &Context,
    widget_id: Id,
    cursor_range: Option<CCursorRange>,
    role: accesskit::Role,
    global_from_galley: TSTransform,
    galley: &Galley,
) {
    let parent_id = ctx.accesskit_node_builder(widget_id, |builder| {
        let parent_id = widget_id;

        if let Some(cursor_range) = &cursor_range {
            let anchor = galley.layout_from_cursor(cursor_range.secondary);
            let focus = galley.layout_from_cursor(cursor_range.primary);
            builder.set_text_selection(accesskit::TextSelection {
                anchor: text_run_position(parent_id, galley, anchor.row, anchor.column),
                focus: text_run_position(parent_id, galley, focus.row, focus.column),
            });
        }

        builder.set_role(role);

        parent_id
    });

    let Some(parent_id) = parent_id else {
        return;
    };

    let mut prev_row_ended_with_newline = true;

    for (row_index, row) in galley.rows.iter().enumerate() {
        let glyph_count = row.glyphs.len();
        let mut value = String::with_capacity(glyph_count);
        let mut character_lengths = Vec::<u8>::with_capacity(glyph_count);
        let mut character_positions = Vec::<f32>::with_capacity(glyph_count);
        let mut character_widths = Vec::<f32>::with_capacity(glyph_count);
        let mut word_starts = Vec::<usize>::new();
        // For soft-wrapped continuation rows, treat the start as a word
        // boundary so the first word character gets a `word_starts` entry.
        // Paragraph-starting runs (first row or after a newline) get an
        // implicit word start from AccessKit, so they don't need this.
        let mut was_at_word_end = !prev_row_ended_with_newline;

        for glyph in &row.glyphs {
            let is_word_char = is_word_char(glyph.chr);
            if is_word_char && was_at_word_end {
                word_starts.push(character_lengths.len());
            }
            was_at_word_end = !is_word_char;
            let old_len = value.len();
            value.push(glyph.chr);
            character_lengths.push((value.len() - old_len) as _);
            character_positions.push(glyph.pos.x);
            character_widths.push(glyph.advance_width);
        }

        if row.ends_with_newline {
            value.push('\n');
            character_lengths.push(1);
            character_positions.push(row.x_offset(glyph_count));
            character_widths.push(0.0);
        }

        let runs = text_runs(row);
        let mut byte_offset = 0;
        for (chunk, range) in runs.iter().enumerate() {
            let byte_start = byte_offset;
            byte_offset += character_lengths[range.clone()]
                .iter()
                .map(|&len| usize::from(len))
                .sum::<usize>();
            let run_id = parent_id.with(row_index).with(chunk);
            ctx.register_accesskit_parent(run_id, parent_id);
            ctx.accesskit_node_builder(run_id, |builder| {
                let rtl = row.glyph_is_rtl(range.start);
                builder.set_role(accesskit::Role::TextRun);
                builder.set_text_direction(if rtl {
                    accesskit::TextDirection::RightToLeft
                } else {
                    accesskit::TextDirection::LeftToRight
                });
                if chunk > 0 {
                    builder.set_previous_on_line(
                        parent_id.with(row_index).with(chunk - 1).accesskit_id(),
                    );
                }
                if chunk + 1 < runs.len() {
                    builder
                        .set_next_on_line(parent_id.with(row_index).with(chunk + 1).accesskit_id());
                }
                let positions = &character_positions[range.clone()];
                let widths = &character_widths[range.clone()];
                let left = positions.iter().copied().reduce(f32::min).unwrap_or(0.0);
                let right = positions
                    .iter()
                    .zip(widths)
                    .map(|(x, width)| x + width)
                    .reduce(f32::max)
                    .unwrap_or(row.size.x);
                let rect = global_from_galley
                    * emath::Rect::from_min_max(
                        emath::pos2(row.pos.x + left, row.min_y()),
                        emath::pos2(row.pos.x + right, row.max_y()),
                    );
                builder.set_bounds(accesskit::Rect {
                    x0: rect.min.x.into(),
                    y0: rect.min.y.into(),
                    x1: rect.max.x.into(),
                    y1: rect.max.y.into(),
                });
                builder.set_value(value[byte_start..byte_offset].to_owned());
                builder.set_character_lengths(character_lengths[range.clone()].to_vec());
                builder.set_character_positions(
                    positions
                        .iter()
                        .zip(widths)
                        .map(
                            |(&x, &width)| {
                                if rtl { right - (x + width) } else { x - left }
                            },
                        )
                        .collect::<Vec<_>>(),
                );
                builder.set_character_widths(widths.to_vec());
                builder.set_word_starts(
                    word_starts
                        .iter()
                        .filter(|&&index| range.contains(&index))
                        .map(|&index| (index - range.start) as u8)
                        .collect::<Vec<_>>(),
                );
            });
        }

        prev_row_ended_with_newline = row.ends_with_newline;
    }
}
