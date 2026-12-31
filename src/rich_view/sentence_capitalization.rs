use std::ops::Range;

use eframe::egui::{Id, Ui, text_edit::TextEditOutput};
use scribbler::project::Item;

use super::{AutomaticEdits, TextSnapshot};

pub(super) const ACTION: &str = "Auto-Capitalize";

#[derive(Default)]
pub(crate) struct Insertions(Vec<Range<usize>>);

impl Insertions {
    pub(crate) fn changed(&mut self, text: &str, replaced: Range<usize>, inserted_bytes: usize) {
        self.remap(&replaced, inserted_bytes);
        let inserted = replaced.start..replaced.start + inserted_bytes;
        if text.get(inserted.clone()).is_some_and(single_delimiter) {
            self.0.push(inserted);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    fn remap(&mut self, replaced: &Range<usize>, inserted_bytes: usize) {
        self.0.retain_mut(|delimiter| {
            if delimiter.end <= replaced.start {
                return true;
            }
            if delimiter.start >= replaced.end {
                delimiter.start = delimiter.start - replaced.len() + inserted_bytes;
                delimiter.end = delimiter.end - replaced.len() + inserted_bytes;
                return true;
            }
            false
        });
    }

    pub(super) fn apply(
        mut self,
        ui: &Ui,
        id: Id,
        item: &mut Item,
        output: &mut TextEditOutput,
        edits: &mut AutomaticEdits,
    ) -> bool {
        if self.0.is_empty() || !ui.is_enabled() {
            return false;
        }
        if let Some(before) = &edits.before_spelling {
            // One automatic spelling replacement may have moved a typed delimiter.
            let prefix = matching_bytes(before.text.chars(), item.text.chars());
            let suffix = matching_bytes(
                before.text[prefix..].chars().rev(),
                item.text[prefix..].chars().rev(),
            );
            self.remap(
                &(prefix..before.text.len() - suffix),
                item.text.len() - prefix - suffix,
            );
        }

        // Work backwards so expansions cannot move a still-unprocessed delimiter.
        self.0.sort_unstable_by_key(|range| range.start);
        let mut cursor = output.cursor_range;
        for delimiter in self.0.into_iter().rev() {
            let Some((range, replacement)) = correction(&item.text, delimiter) else {
                continue;
            };
            let start = item.text[..range.start].chars().count();
            let added_chars = replacement.chars().count() - 1;
            edits
                .before_capitalization
                .get_or_insert_with(|| TextSnapshot::capture(ui.ctx(), id, item));
            replace(item, range, &replacement);
            if let Some(cursor) = &mut cursor {
                for endpoint in [&mut cursor.primary, &mut cursor.secondary] {
                    if endpoint.index > start {
                        endpoint.index += added_chars;
                    }
                }
            }
        }
        if edits.before_capitalization.is_none() {
            return false;
        }
        output.state.cursor.set_char_range(cursor);
        output.state.clone().store(ui.ctx(), id);
        output.cursor_range = cursor;
        ui.ctx().request_repaint();
        true
    }
}

fn matching_bytes(left: impl Iterator<Item = char>, right: impl Iterator<Item = char>) -> usize {
    left.zip(right)
        .take_while(|(left, right)| left == right)
        .map(|(character, _)| character.len_utf8())
        .sum()
}

fn replace(item: &mut Item, range: Range<usize>, replacement: &str) {
    if let Some(rich) = item.rich_text.as_mut() {
        rich.reconcile_edit(&item.text, range.clone(), replacement);
    }
    item.text.replace_range(range, replacement);
}

pub(crate) fn is_sentence_case_proposal(
    text: &str,
    word: &Range<usize>,
    replacement: &str,
) -> bool {
    let Some(delimiter) = text
        .get(word.end..)
        .and_then(|suffix| suffix.chars().next())
    else {
        return false;
    };
    let Some((_, range, letter)) = candidate(text, word.end..word.end + delimiter.len_utf8())
    else {
        return false;
    };
    let uppercase: String = letter.to_uppercase().collect();
    range.start == word.start
        && range.end <= word.end
        && replacement.strip_prefix(&uppercase) == Some(&text[range.end..word.end])
}

fn correction(text: &str, delimiter_at: Range<usize>) -> Option<(Range<usize>, String)> {
    let (sentence, range, letter) = candidate(text, delimiter_at.clone())?;
    let first_word = &text[range.start..delimiter_at.end];
    let before = &text[..range.start];
    if ["e.", "http:", "https:", "ftp:"]
        .into_iter()
        .any(|exception| {
            first_word
                .get(..exception.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(exception))
        })
        || before.ends_with("i.e. ")
        || before.ends_with("e.g. ")
        || before.trim_end().ends_with('…')
        || after_quoted_dash(&before[sentence..])
    {
        return None;
    }
    Some((range, letter.to_uppercase().collect()))
}

fn candidate(text: &str, delimiter_at: Range<usize>) -> Option<(usize, Range<usize>, char)> {
    if !single_delimiter(text.get(delimiter_at.clone())?) {
        return None;
    }
    let prefix = text.get(..delimiter_at.start)?;
    let last = prefix
        .char_indices()
        .rfind(|&(_, c)| c.is_alphanumeric())?
        .0;
    let boundary = prefix[..last]
        .char_indices()
        .rfind(|&(_, c)| matches!(c, '.' | '!' | '?' | '\n' | '\r' | '\x0c'));
    let sentence = if let Some((at, stop)) = boundary {
        let tail = &prefix[at + stop.len_utf8()..];
        if stop != '\n'
            && !tail.starts_with(char::is_whitespace)
            && !(stop == '.' && starts_with_closing_quote(tail))
        {
            return None;
        }
        at + stop.len_utf8()
    } else {
        0
    };
    let (offset, letter) = prefix[sentence..]
        .char_indices()
        .find(|&(_, c)| c.is_alphanumeric())?;
    let start = sentence + offset;
    let end = start + letter.len_utf8();
    (letter.is_lowercase() && !prefix[end..].contains(delimiter)).then_some((
        sentence,
        start..end,
        letter,
    ))
}

fn after_quoted_dash(leading: &str) -> bool {
    let leading = leading.trim();
    if !leading.ends_with(['-', '–', '—']) {
        return false;
    }
    let after_quote = leading.strip_prefix(['"', '\'', '“', '‘']).or_else(|| {
        crate::smart_typography::system_quotes()
            .iter()
            .find_map(|(open, _)| leading.strip_prefix(open))
    });
    after_quote.is_some_and(|tail| tail.starts_with(['-', '–', '—']))
}

fn starts_with_closing_quote(text: &str) -> bool {
    text.starts_with(['"', '\'', '”', '’'])
        || crate::smart_typography::system_quotes()
            .iter()
            .any(|(_, close)| text.starts_with(close))
}

fn single_delimiter(text: &str) -> bool {
    let mut characters = text.chars();
    characters
        .next()
        .is_some_and(|c| c.len_utf16() == 1 && characters.next().is_none() && delimiter(c))
}

fn delimiter(c: char) -> bool {
    use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
    c.is_whitespace() || c.general_category_group() == GeneralCategoryGroup::Punctuation
}

#[cfg(test)]
mod tests;
