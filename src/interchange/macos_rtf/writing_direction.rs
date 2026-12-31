use super::{
    AnyObject, CFAttributedStringGetAttribute, NSParagraphStyleAttributeName, Range, RtfToken,
    RtfTokens, decode, msg_send,
};
use crate::rich_text::{WritingDirection, paragraph_breaks};

#[derive(Default)]
pub(super) struct DirectionProbes {
    // Only used for paragraphs that the original AppKit decode classified as LTR.
    pub(super) explicit_ltr: Vec<usize>,
    pub(super) inline: Vec<(usize, WritingDirection)>,
}

impl DirectionProbes {
    pub(super) fn read(bytes: &[u8], body: &str) -> Self {
        if !bytes
            .windows(5)
            .any(|word| matches!(word, b"ltrpa" | b"ltrch" | b"rtlch"))
        {
            return Self::default();
        }
        let Some((ltr, boundaries)) = directional_tokens(bytes) else {
            return Self::default();
        };
        Self {
            explicit_ltr: explicit_ltr_paragraphs(bytes, body, &ltr).unwrap_or_default(),
            inline: inline_directions(bytes, body, &boundaries).unwrap_or_default(),
        }
    }
}

type DirectionTokens = (Vec<usize>, Vec<(usize, WritingDirection)>);

fn directional_tokens(bytes: &[u8]) -> Option<DirectionTokens> {
    let mut tokens = RtfTokens::new(bytes)?;
    let mut ltr = Vec::new();
    let mut boundaries = Vec::new();
    let mut scope = Vec::new();
    let mut direction = WritingDirection::Natural;
    while let Some(token) = tokens.next_token().ok()? {
        let (end, next) = match token {
            RtfToken::GroupStart(_) => {
                scope.push(direction);
                continue;
            }
            RtfToken::GroupEnd(end) => {
                let previous = scope.pop()?;
                if scope.is_empty() {
                    return Some((ltr, boundaries));
                }
                (end, previous)
            }
            RtfToken::Word {
                name: b"ltrpar",
                start,
                ..
            } => {
                ltr.push(start);
                continue;
            }
            RtfToken::Word {
                name: b"ltrch",
                end,
                ..
            } => (end, WritingDirection::LeftToRight),
            RtfToken::Word {
                name: b"rtlch",
                end,
                ..
            } => (end, WritingDirection::RightToLeft),
            RtfToken::Word {
                name: b"plain",
                end,
                ..
            } => (end, WritingDirection::Natural),
            RtfToken::Word { .. } => continue,
        };
        if next != direction {
            boundaries.push((end, next));
            direction = next;
        }
    }
    None
}

fn explicit_ltr_paragraphs(bytes: &[u8], body: &str, controls: &[usize]) -> Option<Vec<usize>> {
    if controls.is_empty() {
        return None;
    }
    // AppKit normalizes implicit and explicit LTR to the same style. Substituting
    // the explicit control in a probe lets AppKit resolve its normal scoping.
    let mut probe = bytes.to_vec();
    for &at in controls {
        probe[at..at + b"ltrpar".len()].copy_from_slice(b"rtlpar");
    }
    let (document, decoded) = decode(&probe).ok()?;
    if decoded != body {
        return None;
    }
    let mut starts = Vec::new();
    let mut utf16 = 0;
    let mut previous = 0;
    for start in std::iter::once(0).chain(paragraph_breaks(body).map(|line| line.end)) {
        if start == body.len() {
            break;
        }
        utf16 += body[previous..start].encode_utf16().count() as isize;
        previous = start;
        let mut range = Range {
            location: 0,
            length: 0,
        };
        let rtl = unsafe {
            let style: *const AnyObject = CFAttributedStringGetAttribute(
                &*document,
                utf16,
                NSParagraphStyleAttributeName,
                &mut range,
            );
            style.as_ref().is_some_and(|style| {
                let base: isize = msg_send![style, baseWritingDirection];
                base == 1
            })
        };
        if rtl {
            starts.push(start);
        }
    }
    Some(starts)
}

fn inline_directions(
    bytes: &[u8],
    body: &str,
    controls: &[(usize, WritingDirection)],
) -> Option<Vec<(usize, WritingDirection)>> {
    if controls.is_empty() {
        return None;
    }
    // AppKit omits the character-direction controls from its attributed runs.
    // Probes in visible groups locate their boundaries in the decoded body;
    // markers inside ignored destinations are omitted by AppKit as well.
    let token = format!("[{}", uuid::Uuid::new_v4().simple());
    // A boundary consumes at least one source token. Each probe adds one fixed-size marker.
    let overhead = controls.len().checked_mul(token.len() + 4)?;
    let mut probe = Vec::new();
    probe
        .try_reserve_exact(bytes.len().checked_add(overhead)?)
        .ok()?;
    let mut previous = 0;
    for &(at, direction) in controls {
        probe.extend_from_slice(&bytes[previous..at]);
        probe.push(b'{');
        probe.extend_from_slice(token.as_bytes());
        probe.push(match direction {
            WritingDirection::Natural => b'N',
            WritingDirection::LeftToRight => b'L',
            WritingDirection::RightToLeft => b'R',
        });
        probe.extend_from_slice(b"]}");
        previous = at;
    }
    probe.extend_from_slice(&bytes[previous..]);
    let (_, marked) = decode(&probe).ok()?;
    let mut runs = Vec::new();
    let mut decoded = String::new();
    let mut fragments = marked.split(&token);
    decoded.push_str(fragments.next()?);
    for fragment in fragments {
        let (marker, tail) = fragment.split_at_checked(2)?;
        let direction = match marker {
            "N]" => WritingDirection::Natural,
            "L]" => WritingDirection::LeftToRight,
            "R]" => WritingDirection::RightToLeft,
            _ => return None,
        };
        runs.push((decoded.len(), direction));
        decoded.push_str(tail);
    }
    (decoded == body).then_some(runs)
}
