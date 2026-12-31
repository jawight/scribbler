use super::{Command, permits_removing_text, touched_paragraphs};
use scribbler::project::Item;
use std::ops::Range;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

#[derive(Clone, Copy)]
enum Delimiter {
    Period,
    Parenthesis,
}

fn prefix(paragraph: &str) -> Option<(usize, Delimiter)> {
    let at = paragraph.find(['.', ')'])?;
    if at == 0
        || !paragraph[..at]
            .chars()
            .all(|ch| ch.general_category() == GeneralCategory::DecimalNumber)
    {
        return None;
    }
    let delimiter = if paragraph.as_bytes()[at] == b'.' {
        Delimiter::Period
    } else {
        Delimiter::Parenthesis
    };
    Some((at, delimiter))
}

#[derive(Default)]
pub(super) struct Numbering {
    periods: usize,
    parentheses: usize,
}

impl Numbering {
    fn assign(&mut self, delimiter: Delimiter) -> usize {
        let counter = match delimiter {
            Delimiter::Period => &mut self.periods,
            Delimiter::Parenthesis => &mut self.parentheses,
        };
        *counter += 1;
        *counter
    }

    pub(super) fn skip_title(&mut self, title: &str) {
        if let Some((_, delimiter)) = prefix(title) {
            self.assign(delimiter);
        }
    }

    pub(super) fn rewrite(
        &mut self,
        item: &mut Item,
        scope: Range<usize>,
        permits_change: impl Fn(&Range<usize>) -> bool,
    ) -> bool {
        let candidates: Vec<_> = touched_paragraphs(item, scope)
            .filter_map(|paragraph| {
                let start = paragraph.start;
                let (length, delimiter) = prefix(&item.text[paragraph])?;
                Some((start, length, delimiter))
            })
            .collect();
        let mut removed = 0;
        let mut inserted = 0;
        for (start, length, delimiter) in candidates {
            let replacement = self.assign(delimiter).to_string();
            let start = start - removed + inserted;
            let range = start..start + length;
            if !permits_change(&range)
                || !permits_removing_text(item, Command::Renumber, &range)
                || item.text[range.clone()] == replacement
            {
                continue;
            }
            if let Some(rich) = &mut item.rich_text {
                rich.reconcile_edit(&item.text, range.clone(), &replacement);
            }
            item.text.replace_range(range, &replacement);
            removed += length;
            inserted += replacement.len();
        }
        if inserted != 0
            && let Some(rich) = &mut item.rich_text
        {
            rich.validate_ranges(&item.text);
        }
        inserted != 0
    }
}
