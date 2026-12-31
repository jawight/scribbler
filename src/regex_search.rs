//! Matches document text with the native ICU-backed Foundation engine.

use std::ops::Range;

#[cfg(target_os = "macos")]
pub struct Pattern(objc2::rc::Retained<objc2::runtime::AnyObject>);

#[cfg(not(target_os = "macos"))]
pub struct Pattern;

/// Whether a searched range contributes synthetic anchors and limits lookaround.
#[derive(Clone, Copy)]
pub enum Bounds {
    /// Range limits determine eligible matches without affecting surrounding context.
    Context,
    /// The range acts as the input boundary, including its anchors.
    Scoped,
}

pub struct Match {
    pub range: Range<usize>,
    pub replacement: String,
}

#[cfg(target_os = "macos")]
pub(crate) struct Utf16Index(Vec<usize>);

#[cfg(target_os = "macos")]
impl Utf16Index {
    pub(crate) fn new(text: &str) -> Self {
        let mut offsets = Vec::with_capacity(text.len() + 1);
        for (byte, character) in text.char_indices() {
            offsets.extend(std::iter::repeat_n(byte, character.len_utf16()));
        }
        offsets.push(text.len());
        Self(offsets)
    }

    pub(crate) fn byte(&self, index: usize) -> Option<usize> {
        let byte = *self.0.get(index)?;
        // A low surrogate shares the scalar's byte offset with its high surrogate.
        (index == 0 || self.0[index - 1] != byte).then_some(byte)
    }

    pub(crate) fn range(&self, range: Range<usize>) -> Option<objc2_foundation::NSRange> {
        let index = |byte| {
            let index = self.0.partition_point(|&offset| offset < byte);
            (self.0.get(index) == Some(&byte)).then_some(index)
        };
        let start = index(range.start)?;
        let end = index(range.end)?;
        Some(objc2_foundation::NSRange::new(
            start,
            end.checked_sub(start)?,
        ))
    }
}

/// Reuses the native input and coordinate index for multiple scopes.
pub struct PreparedSearch<'a> {
    #[cfg(target_os = "macos")]
    pattern: &'a Pattern,
    #[cfg(target_os = "macos")]
    input: objc2::rc::Retained<objc2_foundation::NSString>,
    #[cfg(target_os = "macos")]
    template: objc2::rc::Retained<objc2_foundation::NSString>,
    #[cfg(target_os = "macos")]
    offsets: Utf16Index,
    #[cfg(not(target_os = "macos"))]
    _pattern: &'a Pattern,
}

#[cfg(target_os = "macos")]
impl Pattern {
    pub fn new(pattern: &str, case_sensitive: bool) -> Option<Self> {
        use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
        use objc2_foundation::NSString;

        if pattern.is_empty() {
            return None;
        }
        let pattern = NSString::from_str(pattern);
        // NSRegularExpressionOptions: line anchors, Unicode word boundaries,
        // and optionally case-insensitive matching.
        let options: usize = (1 << 4) | (1 << 6) | usize::from(!case_sensitive);
        // SAFETY: Foundation accepts an NSString, NS_OPTIONS, and null NSError**.
        let compiled: Option<Retained<AnyObject>> = unsafe {
            msg_send![
                class!(NSRegularExpression),
                regularExpressionWithPattern: &*pattern,
                options: options,
                error: std::ptr::null_mut::<*mut AnyObject>()
            ]
        };
        compiled.map(Self)
    }

    pub fn prepare(&self, text: &str, template: &str) -> PreparedSearch<'_> {
        use objc2_foundation::NSString;

        PreparedSearch {
            pattern: self,
            input: NSString::from_str(text),
            template: NSString::from_str(template),
            offsets: Utf16Index::new(text),
        }
    }
}

impl Pattern {
    pub fn matches(
        &self,
        text: &str,
        scope: Range<usize>,
        bounds: Bounds,
        template: &str,
    ) -> Vec<Match> {
        self.prepare(text, template).matches(scope, bounds)
    }
}

#[cfg(target_os = "macos")]
impl PreparedSearch<'_> {
    pub fn matches(&self, scope: Range<usize>, bounds: Bounds) -> Vec<Match> {
        use objc2::{msg_send, rc::Retained, runtime::AnyObject};
        use objc2_foundation::{NSRange, NSString};

        let Some(range) = self.offsets.range(scope) else {
            return Vec::new();
        };
        // Transparent bounds for lookaround without synthetic range anchors.
        let options: usize = if matches!(bounds, Bounds::Context) {
            (1 << 3) | (1 << 4)
        } else {
            0
        };
        // SAFETY: The receiver is an NSRegularExpression. The search range
        // consists of UTF-16 offsets into input.
        let results: Retained<AnyObject> = unsafe {
            msg_send![&*self.pattern.0, matchesInString: &*self.input, options: options, range: range]
        };
        // SAFETY: matchesInString returns an NSArray of NSTextCheckingResult.
        let count: usize = unsafe { msg_send![&*results, count] };
        (0..count)
            .filter_map(|index| {
                // SAFETY: The array index is below its count, and each
                // element remains alive through the retained array.
                let result: &AnyObject = unsafe { msg_send![&*results, objectAtIndex: index] };
                // SAFETY: Each result is an NSTextCheckingResult with a range.
                let range: NSRange = unsafe { msg_send![result, range] };
                let start = self.offsets.byte(range.location)?;
                let end = self
                    .offsets
                    .byte(range.location.checked_add(range.length)?)?;
                // SAFETY: The result was produced by this expression on
                // exactly this string, and the replacement offset is zero.
                let replacement: Retained<NSString> = unsafe {
                    msg_send![
                        &*self.pattern.0,
                        replacementStringForResult: result,
                        inString: &*self.input,
                        offset: 0_isize,
                        template: &*self.template
                    ]
                };
                Some(Match {
                    range: start..end,
                    replacement: replacement.to_string(),
                })
            })
            .collect()
    }
}

#[cfg(not(target_os = "macos"))]
impl Pattern {
    pub fn new(_pattern: &str, _case_sensitive: bool) -> Option<Self> {
        None
    }

    pub fn prepare(&self, _: &str, _: &str) -> PreparedSearch<'_> {
        PreparedSearch { _pattern: self }
    }
}

#[cfg(not(target_os = "macos"))]
impl PreparedSearch<'_> {
    pub fn matches(&self, _: Range<usize>, _: Bounds) -> Vec<Match> {
        Vec::new()
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn prepared_scopes_preserve_zero_width_anchors_captures_and_byte_offsets() {
        let text = "🌿first\u{fffc}café";
        let cell = text.find("café").unwrap()..text.len();
        let pattern = Pattern::new(r"\A(?=(café))", true).unwrap();
        let search = pattern.prepare(text, "$1");
        assert!(search.matches(cell.clone(), Bounds::Context).is_empty());
        let matches = search.matches(cell.clone(), Bounds::Scoped);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].range, cell.start..cell.start);
        assert_eq!(matches[0].replacement, "café");
        assert!(search.matches(1..text.len(), Bounds::Scoped).is_empty());
    }
}
