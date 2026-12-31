//! Bidirectional positions for logical glyph and cursor indices.

use std::{ops::Range, sync::Arc};

use unicode_bidi::{BidiInfo, Level, ParagraphBidiInfo};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{BidiDirection, Glyph, LayoutJob, PlacedRow, Row};

pub(super) struct Paragraph {
    start: usize,
    text: String,
    /// Input byte offsets in the transient bidi string, one per manuscript scalar.
    offsets: Vec<usize>,
    level: Option<Level>,
}

impl Paragraph {
    pub(super) fn from_job(job: &LayoutJob) -> Vec<Self> {
        let Some(bidi) = &job.bidi else {
            return Vec::new();
        };
        let mut start = 0;
        let mut inline = bidi.inline.iter().peekable();
        let mut paragraphs = bidi.paragraphs.iter().peekable();
        let mut result = Vec::new();
        let lines = job.text.split(|chr| job.break_on_newline && chr == '\n');
        for line in lines {
            let level = paragraphs
                .next_if(|(offset, _)| *offset == start)
                .map(|(_, direction)| match direction {
                    BidiDirection::LeftToRight => Level::ltr(),
                    BidiDirection::RightToLeft => Level::rtl(),
                });
            let mut text = String::new();
            let mut offsets = Vec::new();
            let mut embed_end = None;
            for (byte, chr) in line.char_indices() {
                let byte = start + byte;
                if embed_end.is_some_and(|end| byte >= end) {
                    text.push('\u{202c}'); // PDF
                    embed_end = None;
                }
                while inline.peek().is_some_and(|(range, _)| range.end <= byte) {
                    inline.next();
                }
                if embed_end.is_none()
                    && let Some((range, direction)) = inline.peek()
                    && range.contains(&byte)
                {
                    text.push(match direction {
                        BidiDirection::LeftToRight => '\u{202a}', // LRE
                        BidiDirection::RightToLeft => '\u{202b}', // RLE
                    });
                    embed_end = Some(range.end);
                }
                offsets.push(text.len());
                text.push(chr);
            }
            if embed_end.is_some() {
                text.push('\u{202c}');
            }
            result.push(Self {
                start,
                text,
                offsets,
                level,
            });
            start += line.len() + 1;
        }
        result
    }

    pub(super) fn resolve(&self) -> ResolvedParagraph<'_> {
        ResolvedParagraph {
            source: self,
            info: ParagraphBidiInfo::new(&self.text, self.level),
        }
    }
}

pub(super) struct ResolvedParagraph<'a> {
    source: &'a Paragraph,
    info: ParagraphBidiInfo<'a>,
}

pub(super) fn mirrored_chars(
    job: &LayoutJob,
    paragraphs: &[ResolvedParagraph<'_>],
) -> Vec<(usize, char)> {
    paragraphs
        .iter()
        .flat_map(|paragraph| {
            job.text[paragraph.source.start..]
                .char_indices()
                .zip(&paragraph.source.offsets)
                .filter_map(move |((byte, chr), &offset)| {
                    if paragraph.info.levels[offset].is_rtl() {
                        unicode_bidi_mirroring::get_mirrored(chr)
                            .map(|glyph| (paragraph.source.start + byte, glyph))
                    } else {
                        None
                    }
                })
        })
        .collect()
}

pub(super) fn position_rows(rows: &mut [PlacedRow], paragraphs: &[ResolvedParagraph<'_>]) {
    let mut paragraph_index = 0;
    let mut offset = 0;
    for placed_row in rows {
        let Some(paragraph) = paragraphs.get(paragraph_index) else {
            break;
        };
        let row = Arc::make_mut(&mut placed_row.row);
        let len = row.glyphs.len();
        if len > 0
            && let Some(offsets) = paragraph.source.offsets.get(offset..offset + len)
        {
            let last = *offsets.last().unwrap();
            let last_char_len = paragraph.source.text[last..]
                .chars()
                .next()
                .unwrap()
                .len_utf8();
            let first = offsets[0];
            let levels = paragraph
                .info
                .reordered_line_levels(first..last + last_char_len);
            let levels: Vec<_> = offsets.iter().map(|&byte| levels[byte - first]).collect();
            row.bidi = VisualRow::place(
                &mut row.glyphs,
                &levels,
                paragraph.info.paragraph_level.is_rtl(),
            );
        }
        if placed_row.ends_with_newline {
            paragraph_index += 1;
            offset = 0;
        } else {
            offset += len;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct VisualRow {
    order: Vec<usize>,
    rtl: Vec<bool>,
    base_rtl: bool,
}

impl VisualRow {
    fn place(glyphs: &mut [Glyph], levels: &[Level], base_rtl: bool) -> Self {
        if !base_rtl && !levels.iter().any(Level::is_rtl) {
            return Self::default();
        }

        // Reorder whole graphemes so combining marks stay with their base character.
        let text: String = glyphs.iter().map(|glyph| glyph.chr).collect();
        let mut start = 0;
        let clusters: Vec<_> = text
            .graphemes(true)
            .map(|cluster| {
                let end = start + cluster.chars().count();
                let range = start..end;
                start = end;
                range
            })
            .collect();
        let cluster_levels: Vec<_> = clusters.iter().map(|range| levels[range.start]).collect();
        let order: Vec<_> = BidiInfo::reorder_visual(&cluster_levels)
            .into_iter()
            .flat_map(|cluster| {
                let range = clusters[cluster].clone();
                let rtl = cluster_levels[cluster].is_rtl()
                    && glyphs[range.clone()]
                        .iter()
                        .any(|glyph| glyph.shaped.is_some());
                (0..range.len()).map(move |offset| {
                    if rtl {
                        range.end - 1 - offset
                    } else {
                        range.start + offset
                    }
                })
            })
            .collect();

        // Each slot carries the advance and the spacing before it in the logical wrap.
        let mut previous_end = glyphs[0].pos.x;
        let gaps: Vec<_> = glyphs
            .iter()
            .map(|glyph| {
                let gap = glyph.pos.x - previous_end;
                previous_end = glyph.max_x();
                gap
            })
            .collect();
        let mut x = glyphs[0].pos.x;
        for &index in &order {
            x += gaps[index];
            glyphs[index].pos.x = x;
            x += glyphs[index].advance_width;
        }

        let rtl = levels.iter().map(Level::is_rtl).collect();
        Self {
            order,
            rtl,
            base_rtl,
        }
    }
}

impl Row {
    /// Whether this row has right-to-left content.
    pub fn is_bidirectional(&self) -> bool {
        !self.bidi.order.is_empty()
    }

    /// Whether the paragraph base direction is right to left.
    pub fn paragraph_is_rtl(&self) -> bool {
        self.bidi.base_rtl
    }

    /// Logical glyph indices in left-to-right visual order.
    pub fn visual_glyph_indices(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.glyphs.len()).map(|index| self.bidi.order.get(index).copied().unwrap_or(index))
    }

    /// True for a logical glyph resolved to a right-to-left run.
    pub fn glyph_is_rtl(&self, index: usize) -> bool {
        self.bidi.rtl.get(index).copied().unwrap_or(false)
    }

    pub(super) fn bidi_x_offset(&self, column: usize, trailing: bool) -> f32 {
        if trailing && column > 0 || column == self.glyphs.len() {
            let glyph = &self.glyphs[column - 1];
            if self.bidi.rtl[column - 1] {
                glyph.pos.x
            } else {
                glyph.max_x()
            }
        } else {
            let glyph = &self.glyphs[column];
            if self.bidi.rtl[column] {
                glyph.max_x()
            } else {
                glyph.pos.x
            }
        }
    }

    pub(super) fn bidi_hit(&self, x: f32) -> (usize, bool) {
        let mut previous = (0, true, f32::NEG_INFINITY);
        for index in self.visual_glyph_indices() {
            let [left, right] = self.bidi_glyph_edges(index);
            if x < left.2 {
                return if x - previous.2 <= left.2 - x {
                    (previous.0, previous.1)
                } else {
                    (left.0, left.1)
                };
            }
            if x < self.glyphs[index].logical_rect().center().x {
                return (left.0, left.1);
            }
            if x < right.2 {
                return (right.0, right.1);
            }
            previous = right;
        }
        (previous.0, previous.1)
    }

    pub(super) fn bidi_move(&self, column: usize, x: f32, right: bool) -> Option<(usize, bool)> {
        let distance = |edge: f32| if right { edge - x } else { x - edge };
        let (column, leading, _) = self
            .bidi_edges()
            .filter(|&(candidate, _, edge)| candidate != column && distance(edge) > 0.001)
            .min_by(|&(_, _, lhs), &(_, _, rhs)| distance(lhs).total_cmp(&distance(rhs)))?;
        Some((column, leading))
    }

    fn bidi_edges(&self) -> impl Iterator<Item = (usize, bool, f32)> + '_ {
        self.visual_glyph_indices()
            .flat_map(|index| self.bidi_glyph_edges(index))
    }

    fn bidi_glyph_edges(&self, index: usize) -> [(usize, bool, f32); 2] {
        let leading = (index, true, self.bidi_x_offset(index, false));
        let trailing = (index + 1, false, self.bidi_x_offset(index + 1, true));
        if self.bidi.rtl[index] {
            [trailing, leading]
        } else {
            [leading, trailing]
        }
    }

    /// Visual spans occupied by the selection of a logical range.
    pub fn bidi_selection_spans(&self, logical: Range<usize>) -> Vec<Range<f32>> {
        let mut result: Vec<Range<f32>> = Vec::new();
        let mut previous_selected = false;
        for index in self.visual_glyph_indices() {
            let selected = logical.contains(&index);
            if selected {
                let glyph = &self.glyphs[index];
                if previous_selected {
                    result.last_mut().unwrap().end = glyph.max_x();
                } else {
                    result.push(glyph.pos.x..glyph.max_x());
                }
            }
            previous_selected = selected;
        }
        result
    }
}
