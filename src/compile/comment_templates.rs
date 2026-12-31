use super::{
    OutputAnnotation, comment_date::today_short, markdown_lists::Edit, substitute_placeholders,
};
use crate::rich_text::AnnotationKind;
use std::{borrow::Cow, fmt::Write as _, ops::Range};

pub(super) const PANDOC_WORD_TEMPLATE: &str = r#"[<$cmt>]{.comment-start id="<$n>" author="<$author>" date="<$date>"}<$lnk>[]{.comment-end id="<$n>"}"#;

fn pandoc_literal(value: &str) -> Cow<'_, str> {
    if !value.contains(|ch: char| ch.is_ascii_punctuation() || ch == '\n' || ch == '\r') {
        return Cow::Borrowed(value);
    }
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_ascii_punctuation() || matches!(ch, '\n' | '\r') {
            write!(escaped, "&#{};", u32::from(ch)).expect("writing to a String succeeds");
        } else {
            escaped.push(ch);
        }
    }
    Cow::Owned(escaped)
}

#[derive(Default)]
pub(super) struct CommentOutput {
    pub(super) number: usize,
    date: Option<String>,
}

impl CommentOutput {
    pub(super) fn edits(
        &mut self,
        text: &str,
        annotations: &[OutputAnnotation<'_>],
        template: &str,
        author: &str,
        obstructed_until: impl Fn(&Range<usize>) -> usize,
    ) -> Vec<Edit> {
        let mut occupied = 0;
        annotations
            .iter()
            .filter(|note| note.kind == AnnotationKind::Comment)
            .filter_map(|note| {
                let anchor = note.anchor_start?..note.end;
                let source = text.get(anchor.clone())?;
                let obstruction = obstructed_until(&anchor);
                let (range, selected) = if anchor.start < occupied || obstruction > anchor.start {
                    let position = anchor.end.max(occupied).max(obstruction);
                    (position..position, "")
                } else {
                    (anchor, source)
                };
                occupied = range.end;
                self.number += 1;
                let number = self.number.to_string();
                let literal = |value| {
                    if template == PANDOC_WORD_TEMPLATE {
                        pandoc_literal(value)
                    } else {
                        Cow::Borrowed(value)
                    }
                };
                let replacement = substitute_placeholders(template, |tag, _, escaped| match tag {
                    "cmt" => Some(literal(note.body)),
                    "lnk" => Some(Cow::Borrowed(selected)),
                    "n" => Some(Cow::Borrowed(&number)),
                    "date" if escaped => Some(Cow::Borrowed("")),
                    "date" => Some(Cow::Owned(
                        self.date.get_or_insert_with(today_short).clone(),
                    )),
                    "author" => Some(literal(author)),
                    _ => None,
                })
                .unwrap_or_else(|| template.to_owned());
                Some(Edit { range, replacement })
            })
            .collect()
    }
}
