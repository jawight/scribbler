use std::{borrow::Cow, collections::HashSet};

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use super::{SearchMatch, SearchOptions};

pub(super) struct WordQuery {
    positive: HashSet<String>,
    negative: HashSet<String>,
    mode: SearchMatch,
    case_sensitive: bool,
    ignore_diacritics: bool,
}

impl WordQuery {
    pub(super) fn parse(mut text: &str, options: &SearchOptions) -> Self {
        let mut query = Self {
            positive: HashSet::new(),
            negative: HashSet::new(),
            mode: options.mode,
            case_sensitive: options.case_sensitive,
            ignore_diacritics: options.ignore_diacritics,
        };
        let mut unquoted = String::new();
        while let Some((before, phrase, after)) = text.split_once('"').and_then(|(before, rest)| {
            let (phrase, after) = rest.split_once('"')?;
            Some((before, phrase, after))
        }) {
            let excluded = before.strip_suffix('-');
            unquoted.push_str(excluded.unwrap_or(before));
            query.insert(phrase, excluded.is_some());
            text = after;
        }
        unquoted.push_str(text);

        for token in unquoted.split(|ch: char| ch.is_whitespace() || ch == ',') {
            match token {
                "" | "-" => {}
                token => {
                    let excluded = token.strip_prefix('-');
                    query.insert(excluded.unwrap_or(token), excluded.is_some());
                }
            }
        }
        query
    }

    fn insert(&mut self, term: &str, excluded: bool) {
        let normalized = self.normalize(term).into_owned();
        let terms = if excluded {
            &mut self.negative
        } else {
            &mut self.positive
        };
        terms.insert(normalized);
    }

    pub(super) fn positive_terms(&self) -> impl Iterator<Item = &str> {
        self.positive.iter().map(String::as_str)
    }

    pub(super) fn matches_with_calendar<'a>(
        &self,
        fields: impl Iterator<Item = &'a str>,
        calendar_match: bool,
        calendar_only: bool,
    ) -> bool {
        let fields: Vec<_> = fields.map(|field| self.normalize(field)).collect();
        let contains = |term: &String| fields.iter().any(|field| field.contains(term.as_str()));
        let match_terms = |terms: &HashSet<String>| match self.mode {
            SearchMatch::AnyWord => terms.iter().any(contains),
            SearchMatch::AllWords => terms.iter().all(contains),
            _ => unreachable!("word queries require Any Word or All Words"),
        };

        if !self.negative.is_empty() && match_terms(&self.negative) {
            return false;
        }
        calendar_match
            || (!calendar_only
                && ((self.positive.is_empty() && !self.negative.is_empty())
                    || match_terms(&self.positive)))
    }

    fn normalize<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let text = if self.case_sensitive {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(text.to_lowercase())
        };
        if self.ignore_diacritics {
            Cow::Owned(text.nfd().filter(|&ch| !is_combining_mark(ch)).collect())
        } else {
            text
        }
    }
}

pub(super) fn fold_diacritics(text: &str, fold: bool) -> Cow<'_, str> {
    if fold {
        Cow::Owned(text.nfd().filter(|&ch| !is_combining_mark(ch)).collect())
    } else {
        Cow::Borrowed(text)
    }
}

#[cfg(test)]
mod tests;
