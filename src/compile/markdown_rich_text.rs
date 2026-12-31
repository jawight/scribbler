use crate::rich_text::{CharacterFormat, FormatSpan};
use std::{collections::BTreeSet, ops::Range};
use uuid::Uuid;

pub(super) fn spans(
    formats: &[FormatSpan],
    text: &str,
    raw_styles: &BTreeSet<Uuid>,
) -> Vec<FormatSpan> {
    let mut spans = Vec::<FormatSpan>::new();
    for span in formats {
        if span.range.is_empty()
            || text.get(span.range.clone()).is_none()
            || spans
                .last()
                .is_some_and(|last| last.range.end > span.range.start)
        {
            continue;
        }
        let raw = span
            .format
            .named_style
            .filter(|style| raw_styles.contains(style));
        let format = CharacterFormat {
            bold: raw.is_none() && span.format.bold,
            italic: raw.is_none() && span.format.italic,
            named_style: raw,
            ..CharacterFormat::default()
        };
        if format == CharacterFormat::default() {
            continue;
        }
        if let Some(last) = spans.last_mut()
            && last.range.end == span.range.start
            && last.format == format
        {
            last.range.end = span.range.end;
        } else {
            spans.push(FormatSpan {
                range: span.range.clone(),
                format,
            });
        }
    }
    spans
}

pub(crate) fn remap_spans<T: PartialEq>(
    formats: &mut Vec<FormatSpan<T>>,
    edit: &Range<usize>,
    new_len: usize,
) {
    formats.retain_mut(|span| {
        let range = &mut span.range;
        if range.end <= edit.start {
            return true;
        }
        if range.start >= edit.end {
            range.start = range.start - edit.len() + new_len;
            range.end = range.end - edit.len() + new_len;
        } else if range.start <= edit.start && range.end >= edit.end {
            // A replacement contained by one style inherits that style.
            range.end = range.end - edit.len() + new_len;
        } else if range.start < edit.start {
            range.end = edit.start;
        } else if range.end > edit.end {
            range.start = edit.start + new_len;
            range.end = range.end - edit.len() + new_len;
        } else {
            return false;
        }
        range.start < range.end
    });
    formats.dedup_by(|current, previous| {
        if current.format == previous.format && current.range.start == previous.range.end {
            previous.range.end = current.range.end;
            true
        } else {
            false
        }
    });
}

pub(super) struct Body<'a> {
    pub text: &'a str,
    pub formats: &'a [FormatSpan],
    pub escape: bool,
}

impl Body<'_> {
    fn first_span(&self, start: usize) -> usize {
        self.formats.partition_point(|span| span.range.end <= start)
    }

    pub fn has_format(&self, range: &Range<usize>) -> bool {
        self.formats
            .get(self.first_span(range.start))
            .is_some_and(|span| span.range.start < range.end)
    }

    pub fn overlaps_raw_markup(&self, range: &Range<usize>) -> bool {
        self.formats[self.first_span(range.start)..]
            .iter()
            .take_while(|span| span.range.start < range.end)
            .any(|span| span.format.named_style.is_some())
    }

    pub fn write(&self, output: &mut String, range: Range<usize>, in_link: bool) {
        let mut cursor = range.start;
        for (index, span) in self
            .formats
            .iter()
            .enumerate()
            .skip(self.first_span(range.start))
        {
            if span.range.start >= range.end {
                break;
            }
            let start = span.range.start.max(range.start);
            let end = span.range.end.min(range.end);
            self.write_literal(output, cursor..start, in_link);
            if span.format.named_style.is_some() {
                output.push_str(&self.text[start..end]);
            } else {
                // Two touching runs would join their asterisks into one delimiter.
                let neighbors = [
                    index
                        .checked_sub(1)
                        .and_then(|index| self.formats.get(index))
                        .filter(|before| before.range.end == start),
                    self.formats
                        .get(index + 1)
                        .filter(|after| after.range.start == end),
                ];
                let is_adjacent = neighbors.into_iter().flatten().any(|neighbor| {
                    neighbor.format.named_style.is_none()
                        && if neighbor.range.end == start {
                            touches_text(self.text, start)
                        } else {
                            touches_text(self.text, end)
                        }
                });
                self.write_emphasis(output, start..end, span.format, is_adjacent, in_link);
            }
            cursor = end;
        }
        self.write_literal(output, cursor..range.end, in_link);
    }

    fn write_emphasis(
        &self,
        output: &mut String,
        range: Range<usize>,
        format: CharacterFormat,
        adjacent: bool,
        in_link: bool,
    ) {
        let mut offset = range.start;
        for line in self.text[range].split_inclusive(['\r', '\n']) {
            let content = line.trim();
            let next = offset + line.len();
            if content.is_empty() {
                self.write_literal(output, offset..next, in_link);
            } else {
                let start = offset + line.len() - line.trim_start().len();
                let end = start + content.len();
                self.write_literal(output, offset..start, in_link);
                let before = self.text[..start].chars().next_back();
                let after = self.text[end..].chars().next();
                let intraword_punctuation = (before.is_some_and(char::is_alphanumeric)
                    && content.starts_with(markdown_punctuation))
                    || (after.is_some_and(char::is_alphanumeric)
                        && content.ends_with(markdown_punctuation));
                let (open, close) = emphasis_markers(format, adjacent || intraword_punctuation);
                output.push_str(open);
                self.write_literal(output, start..end, in_link);
                output.push_str(close);
                self.write_literal(output, end..next, in_link);
            }
            offset = next;
        }
    }

    fn write_literal(&self, output: &mut String, range: Range<usize>, in_link: bool) {
        let content = &self.text[range.clone()];
        if !self.escape && !in_link {
            output.push_str(content);
            return;
        }
        for (offset, ch) in content.char_indices() {
            let position = range.start + offset;
            if (in_link && matches!(ch, '\\' | '[' | ']'))
                || (self.escape
                    && (markdown_punctuation(ch) || self.block_punctuation(position, ch)))
            {
                output.push('\\');
            }
            output.push(ch);
        }
    }

    fn block_punctuation(&self, position: usize, ch: char) -> bool {
        if !matches!(ch, '-' | '+' | '=' | '.' | ')') {
            return false;
        }
        // A block marker can follow at most three spaces and nine list digits.
        let window = position.saturating_sub(13);
        let bytes = &self.text.as_bytes()[window..position];
        let prefix = match bytes.iter().rposition(|byte| matches!(byte, b'\r' | b'\n')) {
            Some(newline) => &bytes[newline + 1..],
            None if window == 0 => bytes,
            None => return false,
        };
        let indent = prefix.iter().take_while(|&&byte| byte == b' ').count();
        if indent > 3 {
            return false;
        }
        let prefix = &prefix[indent..];
        match ch {
            '-' | '+' | '=' => prefix.is_empty(),
            _ => (1..=9).contains(&prefix.len()) && prefix.iter().all(u8::is_ascii_digit),
        }
    }
}

fn touches_text(text: &str, position: usize) -> bool {
    text[..position]
        .chars()
        .next_back()
        .is_some_and(|ch| !ch.is_whitespace())
        && text[position..]
            .chars()
            .next()
            .is_some_and(|ch| !ch.is_whitespace())
}

pub(super) fn markdown_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '#' | '|' | '~'
    )
}

fn emphasis_markers(format: CharacterFormat, html: bool) -> (&'static str, &'static str) {
    match (format.bold, format.italic, html) {
        (true, true, true) => ("<strong><em>", "</em></strong>"),
        (true, false, true) => ("<strong>", "</strong>"),
        (false, true, true) => ("<em>", "</em>"),
        (true, true, false) => ("***", "***"),
        (true, false, false) => ("**", "**"),
        (false, true, false) => ("*", "*"),
        (false, false, _) => ("", ""),
    }
}
