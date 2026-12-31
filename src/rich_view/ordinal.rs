use std::ops::Range;

use scribbler::{
    project::Item,
    rich_text::{FontFormat, FormatChange},
};

pub(super) const ACTION: &str = "Superscript";

#[derive(Default)]
pub(crate) struct Insertions {
    suffixes: Vec<Range<usize>>,
}

impl Insertions {
    pub(crate) fn changed(&mut self, text: &str, replaced: Range<usize>, inserted_bytes: usize) {
        self.suffixes.retain_mut(|suffix| {
            if suffix.end <= replaced.start {
                true
            } else if suffix.start >= replaced.end {
                let removed_bytes = replaced.len();
                suffix.start = suffix.start - removed_bytes + inserted_bytes;
                suffix.end = suffix.end - removed_bytes + inserted_bytes;
                true
            } else {
                false
            }
        });
        if inserted_bytes != 0
            && let Some(suffix) = suffix_at(text, replaced.start, inserted_bytes, editor_locale)
        {
            self.suffixes.push(suffix);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.suffixes.clear();
    }

    pub(super) fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.suffixes.iter().cloned()
    }
}

fn suffix_at(
    text: &str,
    delimiter_at: usize,
    inserted_bytes: usize,
    locale: impl FnOnce() -> String,
) -> Option<Range<usize>> {
    let inserted = text.get(delimiter_at..delimiter_at + inserted_bytes)?;
    if inserted.encode_utf16().count() != 1 || !inserted.chars().next().is_some_and(delimiter) {
        return None;
    }
    let preceding = text.get(..delimiter_at)?;
    let start = preceding
        .char_indices()
        .rev()
        .find(|&(_, c)| delimiter(c))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let candidate = &preceding[start..];
    let digits = candidate
        .char_indices()
        .find(|&(_, c)| !decimal_digit(c))?
        .0;
    if digits == 0 {
        return None;
    }
    let locale = locale();
    let language = locale.split(['-', '_']).next()?;
    if !language.eq_ignore_ascii_case("en") && !language.eq_ignore_ascii_case("fr") {
        return None;
    }
    let expected = localized_ordinal(&candidate[..digits], &locale)?;
    (expected == candidate).then_some(start + digits..delimiter_at)
}

pub(super) fn apply(
    item: &mut Item,
    suffix: Range<usize>,
    approve: impl FnOnce(&Range<usize>) -> bool,
) -> bool {
    if item.text.get(suffix.clone()).is_none_or(str::is_empty)
        || item
            .rich_text
            .as_ref()
            .is_some_and(|rich| rich.format_at(suffix.start).superscript > 0)
        || !approve(&suffix)
    {
        return false;
    }
    let rich = item.rich_text.get_or_insert_with(Default::default);
    for (offset, character) in item.text[suffix.clone()].char_indices() {
        let start = suffix.start + offset;
        let mut font = rich
            .fonts()
            .iter()
            .find(|font| font.range.contains(&start))
            .map_or_else(
                || FontFormat {
                    family: super::USER_FONT.into(),
                    half_points: (super::DEFAULT_BODY_SIZE * 1.5) as u16,
                },
                |font| font.format.clone(),
            );
        // Half-points become points, then scale by two-thirds. Round before converting back.
        font.half_points = 2 * (f32::from(font.half_points) / 3.0).round() as u16;
        rich.apply_font(&item.text, start..start + character.len_utf8(), font);
    }
    rich.apply(&item.text, suffix, FormatChange::Superscript(1))
}

#[cfg(target_os = "macos")]
fn delimiter(c: char) -> bool {
    use objc2_foundation::NSCharacterSet;
    NSCharacterSet::whitespaceAndNewlineCharacterSet().longCharacterIsMember(c.into())
        || NSCharacterSet::punctuationCharacterSet().longCharacterIsMember(c.into())
}

#[cfg(target_os = "macos")]
fn decimal_digit(c: char) -> bool {
    objc2_foundation::NSCharacterSet::decimalDigitCharacterSet().longCharacterIsMember(c.into())
}

#[cfg(not(target_os = "macos"))]
fn delimiter(c: char) -> bool {
    use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
    c.is_whitespace() || c.general_category_group() == GeneralCategoryGroup::Punctuation
}

#[cfg(not(target_os = "macos"))]
fn decimal_digit(c: char) -> bool {
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
    c.general_category() == GeneralCategory::DecimalNumber
}

fn editor_locale() -> String {
    #[cfg(test)]
    if let Some(locale) = tests::LOCALE.with(std::cell::Cell::get) {
        return locale.into();
    }
    system_locale()
}

fn preferred_or_current(preferred: Option<String>, current: impl FnOnce() -> String) -> String {
    preferred.unwrap_or_else(current)
}

#[cfg(target_os = "macos")]
fn system_locale() -> String {
    use objc2_foundation::NSLocale;
    preferred_or_current(
        NSLocale::preferredLanguages()
            .firstObject()
            .map(|language| language.to_string()),
        || {
            NSLocale::autoupdatingCurrentLocale()
                .localeIdentifier()
                .to_string()
        },
    )
}

#[cfg(not(target_os = "macos"))]
fn system_locale() -> String {
    preferred_or_current(
        std::env::var("LANGUAGE").ok().and_then(|languages| {
            languages
                .split(':')
                .next()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        }),
        || {
            ["LC_ALL", "LC_MESSAGES", "LANG"]
                .into_iter()
                .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
                .unwrap_or_else(|| "en".into())
                .split('.')
                .next()
                .unwrap_or("en")
                .to_owned()
        },
    )
}

#[cfg(target_os = "macos")]
fn localized_ordinal(digits: &str, identifier: &str) -> Option<String> {
    use objc2_foundation::{NSLocale, NSNumberFormatter, NSNumberFormatterStyle, NSString};

    let locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str(identifier));
    let formatter = NSNumberFormatter::new();
    formatter.setLocale(Some(&locale));
    formatter.setNumberStyle(NSNumberFormatterStyle::DecimalStyle);
    let number = formatter.numberFromString(&NSString::from_str(digits))?;
    formatter.setNumberStyle(NSNumberFormatterStyle::OrdinalStyle);
    formatter
        .stringFromNumber(&number)
        .map(|value| value.to_string())
}

#[cfg(not(target_os = "macos"))]
fn localized_ordinal(digits: &str, locale: &str) -> Option<String> {
    let number: u64 = digits.parse().ok()?;
    let suffix = if locale[..2].eq_ignore_ascii_case("fr") {
        if number == 1 { "er" } else { "e" }
    } else if (11..=13).contains(&(number % 100)) {
        "th"
    } else {
        match number % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    Some(format!("{number}{suffix}"))
}

#[cfg(test)]
mod tests;
