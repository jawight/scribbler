use super::{CompileFormat, CompileRenderer, CustomSectionLayout, SectionLayout, WebPageCss};
use crate::rich_text::{FormatSpan, paragraph_breaks};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct OpeningWords {
    pub count: u8,
    pub small_caps: bool,
}

impl CompileRenderer<'_> {
    pub(super) fn opening_words(
        &self,
        layout: SectionLayout,
        after_break: Option<bool>,
    ) -> Option<OpeningWords> {
        let CustomSectionLayout {
            opening_word_count,
            opening_words_small_caps,
            opening_words_without_break,
            ..
        } = self.settings.layout_definition(layout)?;
        if *opening_word_count == 0 || !(after_break? || *opening_words_without_break) {
            return None;
        }
        let format = self.settings.format;
        Some(OpeningWords {
            count: *opening_word_count,
            small_caps: *opening_words_small_caps
                && (format.is_word_processing()
                    || matches!(format, CompileFormat::Ebook | CompileFormat::Epub2)
                    || (format == CompileFormat::WebPage
                        && self.settings.web_page.css != WebPageCss::None)),
        })
    }
}

pub(super) fn range(text: &str, count: u8) -> Range<usize> {
    let paragraph_end = paragraph_breaks(text)
        .next()
        .map_or(text.len(), |line| line.start);
    let paragraph = &text[..paragraph_end];
    if count == 0 || paragraph.trim().is_empty() {
        return 0..0;
    }
    #[cfg(target_os = "macos")]
    if let Some(end) = native_word_end(paragraph, count) {
        return 0..end;
    }
    0..portable_word_end(paragraph, count)
}

#[cfg(target_os = "macos")]
fn native_word_end(paragraph: &str, count: u8) -> Option<usize> {
    use crate::regex_search::Utf16Index;
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSString;

    let text = NSString::from_str(paragraph);
    // SAFETY: The attributed string owns its contents. Each cursor position is bounded
    // by the UTF-16 length, and advancing only while below that length keeps it in range.
    let attributed: Retained<AnyObject> =
        unsafe { msg_send![msg_send![class!(NSAttributedString), alloc], initWithString: &*text] };
    let limit = text.length();
    let mut end = 0_usize;
    for _ in 0..count {
        if end == limit {
            break;
        }
        let next: usize = unsafe { msg_send![&*attributed, nextWordFromIndex: end, forward: true] };
        if next <= end || next > limit {
            return None;
        }
        end = next;
    }
    Utf16Index::new(paragraph).byte(end)
}

fn portable_word_end(paragraph: &str, count: u8) -> usize {
    // A word movement can reach the paragraph boundary if there are too few words.
    paragraph
        .split_word_bound_indices()
        .filter(|(_, segment)| {
            segment.chars().any(|character| {
                character.is_alphanumeric()
                    || matches!(character, '\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}')
            })
        })
        .nth(usize::from(count) - 1)
        .map_or(paragraph.len(), |(start, segment)| start + segment.len())
}

pub(super) fn uppercase_edits(text: &str, range: Range<usize>) -> Vec<(Range<usize>, String)> {
    text[range.clone()]
        .char_indices()
        .rev()
        .filter_map(|(offset, character)| {
            let uppercase = character.to_uppercase();
            if uppercase.clone().next() == Some(character) && uppercase.len() == 1 {
                return None;
            }
            let start = range.start + offset;
            Some((start..start + character.len_utf8(), uppercase.collect()))
        })
        .collect()
}

pub(super) fn small_caps(formats: &mut Vec<FormatSpan>, range: Range<usize>) {
    let mut output = Vec::with_capacity(formats.len() + 2);
    let mut start = range.start;
    for span in std::mem::take(formats) {
        if span.range.end <= range.start {
            output.push(span);
            continue;
        }
        if start < span.range.start.min(range.end) {
            let end = span.range.start.min(range.end);
            output.push(small_caps_span(start..end, Default::default()));
            start = end;
        }
        if span.range.start >= range.end {
            output.push(span);
            continue;
        }
        if span.range.start < range.start {
            output.push(FormatSpan {
                range: span.range.start..range.start,
                format: span.format,
            });
        }
        start = span.range.end.min(range.end);
        output.push(small_caps_span(
            span.range.start.max(range.start)..start,
            span.format,
        ));
        if span.range.end > range.end {
            output.push(FormatSpan {
                range: range.end..span.range.end,
                format: span.format,
            });
        }
    }
    if start < range.end {
        output.push(small_caps_span(start..range.end, Default::default()));
    }
    *formats = output;
}

fn small_caps_span(
    range: Range<usize>,
    mut format: crate::rich_text::CharacterFormat,
) -> FormatSpan {
    format.small_caps = true;
    FormatSpan { range, format }
}
