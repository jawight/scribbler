use super::{
    AnyObject, CFAttributedStringGetAttribute, NSParagraphStyleAttributeName, Range, RtfToken,
    RtfTokens, decode, msg_send,
};
use crate::rich_text::{ParagraphKeep, RichText, paragraph_breaks};

pub(super) fn restore_standard(bytes: &[u8], text: &str, rich: &mut RichText) {
    for (start, keep) in standard_rtf_keeps(bytes, text).into_iter().flatten() {
        set(rich, start, keep);
    }
}

pub(super) fn remove_indicators(text: &mut String, rich: &mut RichText) {
    const ATOMIC: &str = "<$ScrKeepWithNext>";
    const SPLITTABLE: &str = "<$ScrKeepWithNextSplittable>";
    let markers: Vec<_> = text
        .match_indices('<')
        .filter_map(|(at, _)| {
            let suffix = &text[at..];
            if suffix.starts_with(ATOMIC) {
                Some((at, ATOMIC.len(), ParagraphKeep::Atomic))
            } else if suffix.starts_with(SPLITTABLE) {
                Some((at, SPLITTABLE.len(), ParagraphKeep::Splittable))
            } else {
                None
            }
        })
        .collect();
    // Right to left keeps source offsets stable while removing the indicators.
    for (at, length, keep) in markers.into_iter().rev() {
        let start = paragraph_breaks(&text[..at])
            .next_back()
            .map_or(0, |line| line.end)
            .max(text[..at].rfind('\u{c}').map_or(0, |at| at + 1));
        rich.reconcile_edit(text, at..at + length, "");
        text.replace_range(at..at + length, "");
        set(rich, start, keep);
    }
}

fn set(rich: &mut RichText, start: usize, keep: ParagraphKeep) {
    let mut style = rich.paragraph_style_at(start).unwrap_or_default();
    style.keep_with_next = keep;
    rich.apply_paragraph_style(start, style);
}

fn standard_rtf_keeps(bytes: &[u8], body: &str) -> Option<Vec<(usize, ParagraphKeep)>> {
    if !bytes
        .windows(b"\\keepn".len())
        .any(|part| part == b"\\keepn")
    {
        return None;
    }

    // Probe paragraph controls in a separate decode so AppKit resolves the
    // source's groups, resets and inherited paragraph formatting. The probe
    // dimensions never enter the imported geometry.
    const PROBE: f64 = 7654.3;
    let mut tokens = RtfTokens::new(bytes)?;
    let mut probe = Vec::new();
    let mut previous = 0;
    while let Some(token) = tokens.next_token().ok()? {
        let RtfToken::Word { name, start, end } = token else {
            continue;
        };
        let replacement = match name {
            b"sb" | b"sa" => &b""[..],
            b"keepn" if bytes[start + name.len()..end].trim_ascii() == b"0" => b"\\sb0 ",
            b"keep" if bytes[start + name.len()..end].trim_ascii() == b"0" => b"\\sa0 ",
            b"keepn" => b"\\sb153086 ",
            b"keep" => b"\\sa153086 ",
            _ => continue,
        };
        probe.extend_from_slice(&bytes[previous..start - 1]);
        probe.extend_from_slice(replacement);
        previous = end;
    }
    probe.extend_from_slice(&bytes[previous..]);
    let (document, decoded) = decode(&probe).ok()?;
    if decoded != body {
        return None;
    }

    let mut starts = Vec::new();
    let mut utf16 = 0;
    let mut prior = 0;
    for start in std::iter::once(0).chain(paragraph_breaks(body).map(|line| line.end)) {
        if start == body.len() {
            break;
        }
        utf16 += body[prior..start].encode_utf16().count() as isize;
        prior = start;
        let mut range = Range {
            location: 0,
            length: 0,
        };
        // The paragraph style is owned by the live probe attributed string.
        let keep = unsafe {
            let style: *const AnyObject = CFAttributedStringGetAttribute(
                &*document,
                utf16,
                NSParagraphStyleAttributeName,
                &mut range,
            );
            style.as_ref().and_then(|style| {
                let before: f64 = msg_send![style, paragraphSpacingBefore];
                let after: f64 = msg_send![style, paragraphSpacing];
                ((before - PROBE).abs() < 0.01).then_some(if (after - PROBE).abs() < 0.01 {
                    ParagraphKeep::Atomic
                } else {
                    ParagraphKeep::Splittable
                })
            })
        };
        if let Some(keep) = keep {
            starts.push((start, keep));
        }
    }
    Some(starts)
}
