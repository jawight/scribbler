use std::borrow::Cow;

use crate::{progress::WritingProgress, rich_text::IMAGE_MARKER, writing};

#[derive(Clone, Copy, Default)]
pub(super) struct Totals {
    words: usize,
    characters: usize,
}

impl Totals {
    pub(super) fn add_text(&mut self, text: &str, omit_spaces: bool) {
        self.words += writing::word_count(text);
        self.characters += text
            .chars()
            .filter(|ch| *ch != IMAGE_MARKER && !(omit_spaces && *ch == ' '))
            .count();
    }

    pub(super) fn separate(&mut self) {
        self.characters += 1;
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.words += other.words;
        self.characters += other.characters;
    }
}

#[derive(Default)]
pub(super) struct Statistics {
    pub(super) documents: usize,
    pub(super) totals: Option<Totals>,
}

impl Statistics {
    pub(super) fn resolve(
        &self,
        tag: &str,
        progress: Option<&WritingProgress>,
    ) -> Option<Cow<'static, str>> {
        match tag {
            "doccount" => Some(Cow::Owned(self.documents.to_string())),
            "draftTarget" | "sessionTarget" => {
                let goal = progress.and_then(|progress| match tag {
                    "draftTarget" => progress.writing_goal,
                    _ => progress.effective_session_goal(),
                });
                Some(goal.map_or(Cow::Borrowed(""), |goal| {
                    Cow::Owned(goal.amount.to_string())
                }))
            }
            _ => {
                let (word_count, suffix) = if let Some(suffix) = tag.strip_prefix("wc") {
                    (true, suffix)
                } else {
                    (false, tag.strip_prefix("cc")?)
                };
                let multiple = match suffix {
                    "" => 1,
                    "50" => 50,
                    "100" => 100,
                    "500" => 500,
                    "1000" => 1000,
                    _ => return None,
                };
                Some(self.totals.map_or(Cow::Borrowed(""), |totals| {
                    let value = if word_count {
                        totals.words
                    } else {
                        totals.characters
                    };
                    let rounded = (value / multiple
                        + usize::from(value % multiple >= multiple.div_ceil(2)))
                        * multiple;
                    Cow::Owned(rounded.to_string())
                }))
            }
        }
    }
}
