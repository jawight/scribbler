use super::*;

#[derive(Clone)]
struct Paragraph {
    start: usize,
    separator: Range<usize>,
}

pub struct ParagraphMove {
    pub selection: Range<usize>,
    pub count: usize,
}

struct MovePlan {
    left: Range<usize>,
    separator: Range<usize>,
    right: Range<usize>,
    count: usize,
    up: bool,
}

impl MovePlan {
    // The separator between the two units stays between them. This also preserves
    // an unterminated body when the original final paragraph moves earlier.
    fn pieces(&self, len: usize) -> [Range<usize>; 5] {
        [
            0..self.left.start,
            self.right.clone(),
            self.separator.clone(),
            self.left.clone(),
            self.right.end..len,
        ]
    }

    fn selection(&self) -> Range<usize> {
        if self.up {
            self.left.start..self.left.start + self.right.len()
        } else {
            let start = self.left.start + self.right.len() + self.separator.len();
            start..start + self.left.len()
        }
    }
}

impl RichText {
    pub fn can_move_paragraphs(&self, text: &str, selection: Range<usize>, up: bool) -> bool {
        self.ordinary_move(text, selection, up).is_some()
    }

    pub fn move_paragraphs(
        &mut self,
        text: &mut String,
        selection: Range<usize>,
        up: bool,
    ) -> Option<ParagraphMove> {
        let plan = self.ordinary_move(text, selection, up)?;
        let selection = plan.selection();
        let pieces = plan.pieces(text.len());
        self.transpose_paragraph_metadata(text, &plan, &pieces);
        let mut reordered = String::with_capacity(text.len());
        for piece in pieces {
            reordered.push_str(&text[piece]);
        }
        self.validate_ranges(&reordered);
        *text = reordered;
        Some(ParagraphMove {
            selection,
            count: plan.count,
        })
    }

    pub fn can_move_paragraph_block_across_table(
        &self,
        text: &str,
        selection: Range<usize>,
        up: bool,
    ) -> bool {
        self.paragraph_block_table_move(text, selection, up)
            .is_some()
    }

    pub fn move_paragraph_block_across_table(
        &mut self,
        text: &str,
        selection: Range<usize>,
        up: bool,
    ) -> Option<ParagraphMove> {
        let (index, destination, moved) = self.paragraph_block_table_move(text, selection, up)?;
        self.move_table_between_paragraphs(text, index, destination, up);
        Some(moved)
    }

    fn paragraph_block_table_move(
        &self,
        text: &str,
        selection: Range<usize>,
        up: bool,
    ) -> Option<(usize, usize, ParagraphMove)> {
        if self.tables.is_empty() {
            return None;
        }
        let (paragraphs, first, last) = self.selected_paragraphs(text, selection)?;
        let start = paragraphs[first].start;
        let end = paragraphs[last].separator.end;
        if start == end {
            return None;
        }
        let (source, destination) = if up { (start, end) } else { (end, start) };
        let index = self.table_index_at_boundary(text, source, up)?;
        let moved = ParagraphMove {
            selection: start..paragraphs[last].separator.start,
            count: last - first + 1,
        };
        Some((index, destination, moved))
    }

    fn ordinary_move(&self, text: &str, selection: Range<usize>, up: bool) -> Option<MovePlan> {
        let (paragraphs, first, last) = self.selected_paragraphs(text, selection)?;
        let (left, middle, right) = if up {
            (first.checked_sub(1)?, first - 1, last)
        } else {
            (first, last, last + 1)
        };
        let separator = paragraphs[middle].separator.clone();
        let right_end = paragraphs.get(right)?.separator.start;
        Some(MovePlan {
            left: paragraphs[left].start..separator.start,
            right: separator.end..right_end,
            separator,
            count: last - first + 1,
            up,
        })
    }

    fn selected_paragraphs(
        &self,
        text: &str,
        selection: Range<usize>,
    ) -> Option<(Vec<Paragraph>, usize, usize)> {
        text.get(selection.clone())?;
        if text.is_empty() {
            return None;
        }
        let mut paragraphs = Vec::new();
        let mut start = 0;
        for (offset, separator) in text.match_indices(['\r', '\n', '\u{2029}']) {
            if separator == "\n"
                && (self.soft_breaks.binary_search(&offset).is_ok() || offset < start)
            {
                continue;
            }
            let end = offset + separator.len() + usize::from(text[offset..].starts_with("\r\n"));
            paragraphs.push(Paragraph {
                start,
                separator: offset..end,
            });
            start = end;
        }
        paragraphs.push(Paragraph {
            start,
            separator: text.len()..text.len(),
        });
        let first = paragraphs.partition_point(|paragraph| paragraph.start <= selection.start) - 1;
        let last = if selection.is_empty() {
            first
        } else {
            paragraphs.partition_point(|paragraph| paragraph.start < selection.end) - 1
        };
        Some((paragraphs, first, last))
    }

    fn transpose_paragraph_metadata(
        &mut self,
        text: &str,
        plan: &MovePlan,
        pieces: &[Range<usize>],
    ) {
        let translate = |position| {
            let mut start = 0;
            for piece in pieces {
                if piece.contains(&position) {
                    return start + position - piece.start;
                }
                start += piece.len();
            }
            position
        };
        let remap = |range: &Range<usize>| {
            let mut remapped: Vec<Range<usize>> = Vec::new();
            for piece in pieces {
                let start = range.start.max(piece.start);
                let end = range.end.min(piece.end);
                if start < end {
                    let begin = translate(start);
                    if let Some(last) = remapped.last_mut()
                        && last.end == begin
                    {
                        last.end += end - start;
                    } else {
                        remapped.push(begin..begin + end - start);
                    }
                }
            }
            remapped
        };
        fn remap_spans<T: Clone>(
            spans: &mut Vec<FormatSpan<T>>,
            remap: &impl Fn(&Range<usize>) -> Vec<Range<usize>>,
        ) {
            *spans = spans
                .iter()
                .flat_map(|span| {
                    remap(&span.range).into_iter().map(|range| FormatSpan {
                        range,
                        format: span.format.clone(),
                    })
                })
                .collect();
        }
        remap_spans(&mut self.spans, &remap);
        remap_spans(&mut self.fonts, &remap);
        self.preserved = self.preserved.iter().flat_map(remap).collect();
        self.links = self
            .links
            .iter()
            .flat_map(|link| {
                remap(&link.range).into_iter().map(|range| TextLink {
                    range,
                    ..link.clone()
                })
            })
            .collect();
        self.annotations = self
            .annotations
            .iter()
            .flat_map(|annotation| {
                let original_start = translate(annotation.range.start);
                remap(&annotation.range)
                    .into_iter()
                    .map(move |range| Annotation {
                        id: if range.contains(&original_start) {
                            annotation.id
                        } else {
                            Uuid::new_v4()
                        },
                        range,
                        ..annotation.clone()
                    })
            })
            .collect();
        for prefix in &mut self.list_prefixes {
            let start = translate(prefix.range.start);
            prefix.range = start..start + prefix.range.len();
        }
        for image in &mut self.images {
            image.anchor = translate(image.anchor);
        }
        self.images.sort_by_key(|image| image.anchor);
        for offset in &mut self.soft_breaks {
            *offset = translate(*offset);
        }
        for style in &mut self.paragraph_styles {
            style.start = if style.start == plan.right.start {
                plan.left.start
            } else if style.start == plan.left.start {
                plan.left.start + plan.right.len() + plan.separator.len()
            } else {
                translate(style.start)
            };
        }
        let table_anchors: Vec<_> = self
            .tables
            .iter()
            .map(|table| {
                let anchor = table.anchor?;
                let boundary = self.table_visual_boundary(text, anchor);
                if boundary > plan.left.start && boundary < plan.right.end {
                    Some(translate(boundary))
                } else if boundary == plan.right.end && plan.right.end == text.len() {
                    Some(boundary)
                } else {
                    Some(anchor)
                }
            })
            .collect();
        for (table, anchor) in self.tables.iter_mut().zip(table_anchors) {
            table.anchor = anchor;
        }
    }
}
