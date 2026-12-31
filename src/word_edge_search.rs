//! Platform literal matching for editor and field word boundaries.

use std::ops::Range;

#[cfg(target_os = "macos")]
use {
    crate::regex_search::Utf16Index,
    objc2::{class, msg_send, rc::Retained, runtime::AnyObject},
    objc2_foundation::{NSRange, NSString, NSStringCompareOptions},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edge {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Surface {
    Editor,
    Field,
}

#[derive(Clone, Copy)]
pub struct Options {
    pub edge: Edge,
    pub surface: Surface,
    pub case_sensitive: bool,
    pub ignore_diacritics: bool,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy)]
enum Boundary {
    Edge(Edge, Surface),
    WholeWord,
    Any,
}

/// Finds nonoverlapping literal matches within scope, checking boundaries in
/// the full text. Returned offsets address the original UTF-8 string.
pub fn ranges(text: &str, query: &str, scope: Range<usize>, options: Options) -> Vec<Range<usize>> {
    find_edge_ranges(text, query, scope, options, false)
}

pub fn first_range(
    text: &str,
    query: &str,
    scope: Range<usize>,
    options: Options,
) -> Option<Range<usize>> {
    find_edge_ranges(text, query, scope, options, true)
        .into_iter()
        .next()
}

/// Finds accent-insensitive editor matches in the original text coordinates.
pub fn diacritic_insensitive_ranges(
    text: &str,
    query: &str,
    scope: Range<usize>,
    case_sensitive: bool,
    whole_word: bool,
) -> Vec<Range<usize>> {
    PreparedSearch::for_diacritics(text, query, case_sensitive, whole_word).ranges(scope)
}

fn find_edge_ranges(
    text: &str,
    query: &str,
    scope: Range<usize>,
    options: Options,
    first_only: bool,
) -> Vec<Range<usize>> {
    PreparedSearch::for_edge(text, query, options).find_ranges(scope, first_only)
}

/// Reuses the normalized input and word context for multiple scopes.
#[cfg(target_os = "macos")]
pub struct PreparedSearch<'a> {
    text: &'a str,
    query: &'a str,
    original: Retained<NSString>,
    source: Retained<NSString>,
    needle: Retained<NSString>,
    words: Option<Retained<AnyObject>>,
    offsets: Utf16Index,
    flags: NSStringCompareOptions,
    boundary: Boundary,
    ignore_diacritics: bool,
}

#[cfg(not(target_os = "macos"))]
pub struct PreparedSearch<'a>(std::marker::PhantomData<&'a str>);

impl<'a> PreparedSearch<'a> {
    pub fn for_edge(text: &'a str, query: &'a str, options: Options) -> Self {
        Self::new(
            text,
            query,
            Boundary::Edge(options.edge, options.surface),
            options.case_sensitive,
            options.ignore_diacritics,
        )
    }

    pub fn for_diacritics(
        text: &'a str,
        query: &'a str,
        case_sensitive: bool,
        whole_word: bool,
    ) -> Self {
        let boundary = if whole_word {
            Boundary::WholeWord
        } else {
            Boundary::Any
        };
        Self::new(text, query, boundary, case_sensitive, true)
    }

    pub fn ranges(&self, scope: Range<usize>) -> Vec<Range<usize>> {
        self.find_ranges(scope, false)
    }
}

#[cfg(target_os = "macos")]
impl<'a> PreparedSearch<'a> {
    fn new(
        text: &'a str,
        query: &'a str,
        boundary: Boundary,
        case_sensitive: bool,
        ignore_diacritics: bool,
    ) -> Self {
        let original = NSString::from_str(text);
        let normalized = normalize_quotes(text);
        let source = NSString::from_str(&normalized);
        let needle = NSString::from_str(&normalize_quotes(query));
        let mut flags = NSStringCompareOptions::empty();
        if !case_sensitive {
            flags |= NSStringCompareOptions::CaseInsensitiveSearch;
        }
        if ignore_diacritics {
            flags |= NSStringCompareOptions::DiacriticInsensitiveSearch;
        }

        // Quote folding preserves UTF-16 width. AppKit does not require an
        // initialized text view to compute the word selected by a double click.
        // SAFETY: NSAttributedString initWithString accepts this NSString.
        let words: Option<Retained<AnyObject>> =
            (!matches!(boundary, Boundary::Any)).then(|| unsafe {
                msg_send![msg_send![class!(NSAttributedString), alloc], initWithString: &*original]
            });
        Self {
            text,
            query,
            original,
            source,
            needle,
            words,
            offsets: Utf16Index::new(text),
            flags,
            boundary,
            ignore_diacritics,
        }
    }

    fn find_ranges(&self, scope: Range<usize>, first_only: bool) -> Vec<Range<usize>> {
        if self.query.is_empty() {
            return Vec::new();
        }
        let Some(range) = self.offsets.range(scope.clone()) else {
            return Vec::new();
        };
        let mut position = range.location;
        let limit = position + range.length;
        let mut result = Vec::new();
        while position < limit {
            let matched = self.source.rangeOfString_options_range(
                &self.needle,
                self.flags,
                NSRange::new(position, limit - position),
            );
            if matched.location > limit
                || matched.length == 0
                || matched.length > limit - matched.location
            {
                break;
            }
            let matched = if self.ignore_diacritics {
                self.original
                    .rangeOfComposedCharacterSequencesForRange(matched)
            } else {
                matched
            };
            let end = matched.location + matched.length;
            if let (Some(start_byte), Some(end_byte)) =
                (self.offsets.byte(matched.location), self.offsets.byte(end))
                && start_byte >= scope.start
                && end_byte <= scope.end
                && quotes_match(&self.text[start_byte..end_byte], self.query)
            {
                let range = start_byte..end_byte;
                let at_edge = |edge| {
                    let Some(words) = &self.words else {
                        return true;
                    };
                    let index = match edge {
                        Edge::Start => matched.location,
                        Edge::End => end - 1,
                    };
                    // SAFETY: The UTF-16 index is inside the original attributed string.
                    let word: NSRange = unsafe { msg_send![&**words, doubleClickAtIndex: index] };
                    match edge {
                        Edge::Start => word.location == matched.location,
                        Edge::End => word.location.checked_add(word.length) == Some(end),
                    }
                };
                let accepted = match self.boundary {
                    Boundary::Any => true,
                    Boundary::WholeWord => at_edge(Edge::Start) && at_edge(Edge::End),
                    Boundary::Edge(edge, surface) => {
                        at_edge(edge)
                            && (surface == Surface::Editor
                                || field_boundary(self.text, &range, edge))
                    }
                };
                if accepted {
                    result.push(range);
                    if first_only {
                        break;
                    }
                    position = end;
                    continue;
                }
            }
            // A rejected occurrence must not hide a later overlapping candidate.
            position = matched.location.max(position) + 1;
            while position < limit && self.offsets.byte(position).is_none() {
                position += 1;
            }
        }
        result
    }
}

#[cfg(not(target_os = "macos"))]
impl<'a> PreparedSearch<'a> {
    fn new(_: &'a str, _: &'a str, _: Boundary, _: bool, _: bool) -> Self {
        Self(std::marker::PhantomData)
    }

    fn find_ranges(&self, _: Range<usize>, _: bool) -> Vec<Range<usize>> {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
fn normalize_quotes(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '’' => '\'',
            '“' | '”' => '"',
            _ => character,
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn quotes_match(text: &str, query: &str) -> bool {
    let is_quote = |c: &char| matches!(c, '\'' | '’' | '"' | '“' | '”');
    text.chars()
        .filter(is_quote)
        .zip(query.chars().filter(is_quote))
        .all(|(actual, expected)| actual == expected || matches!(expected, '\'' | '"'))
}

/// A field match ending in a Han character or hyphen does not end a word
/// immediately before a letter or number. Starts use the editor boundary.
#[cfg(target_os = "macos")]
fn field_boundary(text: &str, range: &Range<usize>, edge: Edge) -> bool {
    if edge == Edge::Start {
        return true;
    }
    let offset = range.end;
    let (Some(left), Some(right)) = (
        text[..offset].chars().next_back(),
        text[offset..].chars().next(),
    ) else {
        return true;
    };
    let han = |c| matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}');
    !((han(left) || left == '-') && right.is_alphanumeric())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn accepted<'a>(
        text: &'a str,
        query: &str,
        edge: Edge,
        surface: Surface,
        case_sensitive: bool,
        ignore_diacritics: bool,
    ) -> Vec<&'a str> {
        ranges(
            text,
            query,
            0..text.len(),
            Options {
                edge,
                surface,
                case_sensitive,
                ignore_diacritics,
            },
        )
        .into_iter()
        .map(|range| &text[range])
        .collect()
    }

    #[test]
    fn word_edge_selection_differs_between_editor_and_field_for_han_and_hyphen() {
        let text = "🐈 猫cat 猫中文\na-b -";
        for (query, edge, expected_editor, expected_field) in [
            ("猫", Edge::Start, 2, 2),
            ("猫", Edge::End, 2, 0),
            ("-", Edge::Start, 2, 2),
            ("-", Edge::End, 2, 1),
        ] {
            assert_eq!(
                accepted(text, query, edge, Surface::Editor, true, false).len(),
                expected_editor
            );
            assert_eq!(
                accepted(text, query, edge, Surface::Field, true, false).len(),
                expected_field
            );
        }
    }

    #[test]
    fn word_edge_field_start_accepts_latin_after_han_at_utf8_offsets() {
        let text = "🙂cat 😀scat 猫cat";
        let options = Options {
            edge: Edge::Start,
            surface: Surface::Field,
            case_sensitive: true,
            ignore_diacritics: false,
        };
        assert_eq!(ranges(text, "cat", 0..text.len(), options), [4..7, 20..23]);
    }

    #[test]
    fn word_edge_literal_case_and_accent_options_preserve_original_ranges() {
        let text = "cafe café café CAFÉ xCafé caféman";
        for surface in [Surface::Editor, Surface::Field] {
            for edge in [Edge::Start, Edge::End] {
                assert_eq!(accepted(text, "cafe", edge, surface, true, false), ["cafe"]);
                assert_eq!(
                    accepted(text, "cafe", edge, surface, false, false),
                    ["cafe"]
                );
                let mut expected = vec!["cafe", "café", "café"];
                if edge == Edge::Start {
                    expected.push("café");
                }
                assert_eq!(accepted(text, "cafe", edge, surface, true, true), expected);
                expected.insert(3, "CAFÉ");
                if edge == Edge::End {
                    expected.push("Café");
                }
                assert_eq!(accepted(text, "cafe", edge, surface, false, true), expected);
            }
        }
    }

    #[test]
    fn word_edge_punctuation_and_spaces_have_literal_ranges() {
        let text = "can't can’t foo_bar x.foo foo1 foo.bar \"cat\" “cat” ice cream spicyice cream";
        for surface in [Surface::Editor, Surface::Field] {
            for edge in [Edge::Start, Edge::End] {
                assert_eq!(
                    accepted(text, "can't", edge, surface, true, false),
                    ["can't", "can’t"]
                );
                assert_eq!(
                    accepted(text, "can’t", edge, surface, true, false),
                    ["can’t"]
                );
                assert_eq!(
                    accepted(text, "\"cat\"", edge, surface, true, false),
                    ["\"cat\"", "“cat”"]
                );
                assert!(accepted(text, ".", edge, surface, true, false).is_empty());
            }
            assert_eq!(
                accepted(text, "can", Edge::Start, surface, true, false),
                ["can", "can"]
            );
            assert_eq!(
                accepted(text, "t", Edge::End, surface, true, false),
                ["t", "t", "t", "t"]
            );
            assert_eq!(
                accepted(text, "foo", Edge::Start, surface, true, false),
                ["foo", "foo", "foo"]
            );
            assert_eq!(
                accepted(text, "foo", Edge::End, surface, true, false),
                ["foo"]
            );
            assert_eq!(
                accepted(text, "bar", Edge::End, surface, true, false),
                ["bar", "bar"]
            );
            assert_eq!(
                accepted(text, "ice cr", Edge::Start, surface, true, false),
                ["ice cr"]
            );
            assert!(accepted(text, "ice cr", Edge::End, surface, true, false).is_empty());
        }
    }
}
