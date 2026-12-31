use std::{io, ops::Range};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Category {
    #[default]
    None,
    Nouns,
    Pronouns,
    Verbs,
    Adjectives,
    Adverbs,
    Prepositions,
    Conjunctions,
    DirectSpeech,
}

impl Category {
    pub(crate) const ALL: [Self; 9] = [
        Self::None,
        Self::Nouns,
        Self::Pronouns,
        Self::Verbs,
        Self::Adjectives,
        Self::Adverbs,
        Self::Prepositions,
        Self::Conjunctions,
        Self::DirectSpeech,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Nouns => "Nouns",
            Self::Pronouns => "Pronouns",
            Self::Verbs => "Verbs",
            Self::Adjectives => "Adjectives",
            Self::Adverbs => "Adverbs",
            Self::Prepositions => "Prepositions",
            Self::Conjunctions => "Conjunctions",
            Self::DirectSpeech => "Direct Speech",
        }
    }
}

pub(crate) fn analyze(
    text: &str,
    category: Category,
    spanish_dialogue: bool,
) -> io::Result<Vec<Range<usize>>> {
    match category {
        Category::None => Ok(Vec::new()),
        Category::DirectSpeech => Ok(dialogue_ranges(text, &smart_quotes(), spanish_dialogue)),
        category => lexical_ranges(text, category),
    }
}

fn dialogue_ranges(
    text: &str,
    delimiters: &[(String, String)],
    spanish_dialogue: bool,
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let angle_quotes = [("«", "»"), ("‹", "›")];
    for (open, close) in delimiters
        .iter()
        .map(|(open, close)| (open.as_str(), close.as_str()))
        .chain(angle_quotes.into_iter().filter(|_| spanish_dialogue))
    {
        let mut position = 0;
        while let Some(index) = text[position..].find(open) {
            let start = position + index;
            position = start + open.len();
            // A single quote inside a word is an apostrophe.
            if matches!(open, "'" | "‘") && text[..start].ends_with(char::is_alphanumeric) {
                continue;
            }
            let Some((index, delimiter)) =
                text[position..].match_indices(close).find(|(index, _)| {
                    !matches!(close, "'" | "’")
                        || !text[position + index + close.len()..]
                            .starts_with(char::is_alphanumeric)
                })
            else {
                break;
            };
            position += index + delimiter.len();
            ranges.push(start..position);
        }
    }

    if spanish_dialogue {
        let mut offset = 0;
        for line in text.split_inclusive('\n') {
            let trimmed = line.trim();
            if trimmed.starts_with('—') {
                let start = offset + line.len() - line.trim_start().len();
                let mut dashes = trimmed.match_indices('—').map(|(index, _)| index);
                while let Some(open) = dashes.next() {
                    let close = dashes.next().unwrap_or(trimmed.len());
                    let speech = trimmed[open..close].trim_end();
                    ranges.push(start + open..start + open + speech.len());
                }
            }
            offset += line.len();
        }
    }

    ranges.sort_unstable_by_key(|range| range.start);
    let mut joined: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = joined.last_mut().filter(|last| last.end >= range.start) {
            last.end = last.end.max(range.end);
        } else {
            joined.push(range);
        }
    }
    joined
}

fn smart_quotes() -> Vec<(String, String)> {
    #[cfg(target_os = "macos")]
    {
        let configured = configured_smart_quotes();
        if !configured.is_empty() {
            return configured;
        }
    }
    vec![("“".into(), "”".into()), ("‘".into(), "’".into())]
}

#[cfg(target_os = "macos")]
pub(super) fn configured_smart_quotes() -> Vec<(String, String)> {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSString;

    // AppKit stores opening and closing double quotes, then single quotes.
    objc2::rc::autoreleasepool(|_| unsafe {
        let defaults: Retained<AnyObject> = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let array: Option<Retained<AnyObject>> =
            msg_send![&*defaults, objectForKey: &*NSString::from_str("NSUserQuotesArray")];
        let array = array?;
        let is_array: bool = msg_send![&*array, isKindOfClass: class!(NSArray)];
        if !is_array {
            return None;
        }
        let count: usize = msg_send![&*array, count];
        let quote = |index| {
            let object: Retained<AnyObject> = msg_send![&*array, objectAtIndex: index];
            let is_string: bool = msg_send![&*object, isKindOfClass: class!(NSString)];
            if !is_string {
                return None;
            }
            let quote = Retained::cast_unchecked::<NSString>(object).to_string();
            (!quote.is_empty()).then_some(quote)
        };
        Some(
            (0..count.min(4) / 2)
                .filter_map(|pair| Some((quote(pair * 2)?, quote(pair * 2 + 1)?)))
                .collect::<Vec<_>>(),
        )
    })
    .unwrap_or_default()
}

/// Keeps previous lexical matches aligned with unchanged text until refresh.
pub(crate) fn ranges_after_edit(
    source: &str,
    text: &str,
    matches: &[Range<usize>],
) -> Vec<Range<usize>> {
    let prefix = source
        .chars()
        .zip(text.chars())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum::<usize>();
    let suffix = source[prefix..]
        .chars()
        .rev()
        .zip(text[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum::<usize>();
    let before_end = source.len() - suffix;
    let after_end = text.len() - suffix;
    let mut ranges = Vec::new();
    for matching in matches {
        let end = matching.end.min(prefix);
        if matching.start < end {
            ranges.push(matching.start..end);
        }
    }
    if prefix < after_end {
        ranges.push(prefix..after_end);
    }
    for matching in matches {
        let start = matching.start.max(before_end);
        if start < matching.end {
            ranges.push(after_end + (start - before_end)..after_end + (matching.end - before_end));
        }
    }
    ranges
}

#[cfg(target_os = "macos")]
pub(crate) fn lexical_ranges(text: &str, category: Category) -> io::Result<Vec<Range<usize>>> {
    use objc2::{
        class, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::AnyObject,
    };
    use objc2_foundation::NSRange;

    #[link(name = "NaturalLanguage", kind = "framework")]
    unsafe extern "C" {
        static NLTagSchemeLexicalClass: *const AnyObject;
        static NLTagNoun: *const AnyObject;
        static NLTagPronoun: *const AnyObject;
        static NLTagVerb: *const AnyObject;
        static NLTagAdjective: *const AnyObject;
        static NLTagAdverb: *const AnyObject;
        static NLTagPreposition: *const AnyObject;
        static NLTagConjunction: *const AnyObject;
    }

    // NaturalLanguage offsets count UTF-16 units. Only scalar boundaries are
    // usable as byte ranges in the Rust document.
    let mut offsets = Vec::with_capacity(text.len() + 1);
    for (offset, ch) in text.char_indices() {
        offsets.push(Some(offset));
        if ch.len_utf16() > 1 {
            offsets.push(None);
        }
    }
    offsets.push(Some(text.len()));
    let units = offsets.len() - 1;
    if units == 0 {
        return Ok(Vec::new());
    }

    // The tagger and its NSString exist only within this pool. Each requested
    // index is within the assigned string, and NSRange uses Apple's encoding.
    autoreleasepool(|_| unsafe {
        let string: Option<Retained<AnyObject>> = msg_send![
            msg_send![class!(NSString), alloc],
            initWithBytes: text.as_ptr().cast::<std::ffi::c_void>(),
            length: text.len(), encoding: 4_usize
        ];
        let string =
            string.ok_or_else(|| io::Error::other("Could not encode proofreading text."))?;
        let scheme = &*NLTagSchemeLexicalClass;
        let schemes: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: scheme];
        let tagger: Retained<AnyObject> =
            msg_send![msg_send![class!(NLTagger), alloc], initWithTagSchemes: &*schemes];
        let () = msg_send![&*tagger, setString: &*string];
        let expected = match category {
            Category::Nouns => NLTagNoun,
            Category::Pronouns => NLTagPronoun,
            Category::Verbs => NLTagVerb,
            Category::Adjectives => NLTagAdjective,
            Category::Adverbs => NLTagAdverb,
            Category::Prepositions => NLTagPreposition,
            Category::Conjunctions => NLTagConjunction,
            Category::None | Category::DirectSpeech => return Ok(Vec::new()),
        };
        let mut index = 0;
        let mut matches = Vec::new();
        while index < units {
            let mut range = NSRange::new(index, 0);
            let tag: Option<Retained<AnyObject>> = msg_send![
                &*tagger, tagAtIndex: index, unit: 0_isize, scheme: scheme, tokenRange: &mut range as *mut NSRange
            ];
            let Some(end) = range
                .location
                .checked_add(range.length)
                .filter(|end| *end > index && *end <= units)
            else {
                return Err(io::Error::other("Could not identify a proofreading token."));
            };
            if tag
                .as_ref()
                .is_some_and(|tag| msg_send![&**tag, isEqual: &*expected])
                && let (Some(first), Some(last)) = (offsets[range.location], offsets[end])
            {
                matches.push(first..last);
            }
            index = end;
        }
        Ok(matches)
    })
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn lexical_ranges(_text: &str, _category: Category) -> io::Result<Vec<Range<usize>>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Linguistic Focus requires macOS.",
    ))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn apple_tag_ranges_map_back_to_utf8_after_emoji() {
        let text = "The tiny cat slept quietly. 😀 The dog walked slowly.";
        let ranges = lexical_ranges(text, Category::Nouns).unwrap();
        let nouns = ranges
            .into_iter()
            .map(|range| &text[range])
            .collect::<Vec<_>>();
        assert!(nouns.contains(&"cat"));
        assert!(nouns.contains(&"dog"));
        assert!(!nouns.contains(&"quietly"));
    }
}

#[cfg(test)]
mod dialogue_tests {
    use super::*;

    #[test]
    fn a04_configured_delimiters_and_spanish_dialogue_boundaries() {
        let text = "Narration ［One］ continued.\n  —Hola —dijo—. Adiós.\nDice «Dos» y ‹Tres›.";
        let quotes = vec![("［".into(), "］".into())];
        let snippets = |spanish| {
            dialogue_ranges(text, &quotes, spanish)
                .into_iter()
                .map(|range| &text[range])
                .collect::<Vec<_>>()
        };
        assert_eq!(snippets(false), ["［One］"]);
        assert_eq!(
            snippets(true),
            ["［One］", "—Hola", "—. Adiós.", "«Dos»", "‹Tres›"]
        );
        let empty = dialogue_ranges("", &quotes, true);
        assert!(empty.is_empty());
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a04_records_lexical_language_short_and_empty_results() {
        for (label, text) in [
            ("English", "The small cat sleeps on the sofa."),
            ("Spanish", "El gato pequeño duerme en el sofá."),
            ("Mixed", "The small cat sleeps. El gato pequeño duerme."),
            ("Short", "Run."),
            ("Empty", ""),
            ("No match", "…"),
        ] {
            for category in [Category::Nouns, Category::Verbs] {
                let found = analyze(text, category, false)
                    .unwrap()
                    .into_iter()
                    .map(|range| &text[range])
                    .collect::<Vec<_>>();
                if label == "Empty" || label == "No match" {
                    assert!(found.is_empty());
                }
                println!("{label} {category:?} {found:?}");
            }
        }
    }
}
