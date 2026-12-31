use objc2::{msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::NSString;
use std::collections::HashMap;
use uuid::Uuid;

use crate::rich_text::{ListDefinition, ListMarkerStyle, ListPrefix, RichText};

#[derive(Default)]
pub(super) struct ImportedLists {
    definitions: HashMap<*const AnyObject, Option<ListDefinition>>,
    prefixes: Vec<ListPrefix>,
}

impl ImportedLists {
    pub(super) fn read_paragraph(&mut self, text: &str, start: usize, style: &AnyObject) {
        // NSParagraphStyle owns an array of NSTextLists, ordered outermost first.
        // The attributed string keeps these objects alive for the entire read.
        let (active, depth) = unsafe {
            let lists: Retained<AnyObject> = msg_send![style, textLists];
            let count: usize = msg_send![&*lists, count];
            let Some(depth) = count.checked_sub(1) else {
                return;
            };
            let active: Retained<AnyObject> = msg_send![&*lists, objectAtIndex: depth];
            (active, depth)
        };
        let next_list_id = Uuid::from_u128((1_u128 << 127) | (self.definitions.len() as u128 + 1));
        let Some(list) = self
            .definitions
            .entry(Retained::as_ptr(&active))
            .or_insert_with(|| read_definition(&active, next_list_id))
        else {
            return;
        };
        let (length, marker) = framed_marker(&text[start..]).unwrap_or((0, ""));
        let ordinal = marker_ordinal(&list.style, marker).unwrap_or(list.start);
        self.prefixes.push(ListPrefix {
            range: start..start + length,
            depth,
            kind: list.style.kind(ordinal),
            list: Some(list.clone()),
        });
    }

    pub(super) fn apply(self, text: &str, rich: &mut RichText) {
        for prefix in self.prefixes {
            rich.set_list_prefix(text, prefix);
        }
    }
}

fn read_definition(list: &AnyObject, id: Uuid) -> Option<ListDefinition> {
    // AppKit supplies the marker template, independently of the current text.
    // The model currently supports one marker, without enclosing-level markers.
    unsafe {
        let options: usize = msg_send![list, listOptions];
        if options != 0 {
            return None;
        }
        let format: Retained<NSString> = msg_send![list, markerFormat];
        let format = format.to_string();
        let start: isize = msg_send![list, startingItemNumber];
        let start = start.max(1) as usize;
        let style = if let Some((prefix, marker, suffix)) = marker_template(&format) {
            let prefix = prefix.to_owned();
            let suffix = suffix.to_owned();
            match marker {
                "decimal" => ListMarkerStyle::Decimal { prefix, suffix },
                "lower-alpha" | "lower-latin" => {
                    ListMarkerStyle::LowerAlphaCyclic { prefix, suffix }
                }
                "upper-alpha" | "upper-latin" => {
                    ListMarkerStyle::UpperAlphaCyclic { prefix, suffix }
                }
                "disc" | "circle" | "diamond" | "box" | "check" | "hyphen" | "square" => {
                    let marker: Retained<NSString> = msg_send![list, markerForItemNumber: 1_isize];
                    ListMarkerStyle::Bullet(marker.to_string())
                }
                _ => return None,
            }
        } else {
            return None;
        };
        Some(ListDefinition { id, start, style })
    }
}

fn marker_template(format: &str) -> Option<(&str, &str, &str)> {
    let (prefix, rest) = format.split_once('{')?;
    let (marker, suffix) = rest.split_once('}')?;
    (!suffix.contains('{')).then_some((prefix, marker, suffix))
}

fn framed_marker(text: &str) -> Option<(usize, &str)> {
    let line = text.split(['\r', '\n', '\u{2028}']).next()?;
    let marker_and_body = line.trim_start_matches([' ', '\t']);
    let indent = &line[..line.len() - marker_and_body.len()];
    let (marker, _) = marker_and_body.split_once('\t')?;
    (!marker.is_empty() && indent.ends_with('\t'))
        .then_some((indent.len() + marker.len() + 1, marker))
}

fn marker_ordinal(style: &ListMarkerStyle, marker: &str) -> Option<usize> {
    let (prefix, suffix) = match style {
        ListMarkerStyle::Decimal { prefix, suffix }
        | ListMarkerStyle::LowerAlphaCyclic { prefix, suffix }
        | ListMarkerStyle::UpperAlphaCyclic { prefix, suffix } => (prefix, suffix),
        _ => return None,
    };
    let value = marker.strip_prefix(prefix)?.strip_suffix(suffix)?;
    match style {
        ListMarkerStyle::Decimal { .. } => value.parse().ok(),
        ListMarkerStyle::LowerAlphaCyclic { .. } => alpha_ordinal(value, b'a'),
        ListMarkerStyle::UpperAlphaCyclic { .. } => alpha_ordinal(value, b'A'),
        _ => None,
    }
}

fn alpha_ordinal(value: &str, base: u8) -> Option<usize> {
    let [letter] = value.as_bytes() else {
        return None;
    };
    (*letter >= base && *letter < base + 26).then(|| usize::from(*letter - base + 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich_text::ListKind;

    #[test]
    fn native_rtf_keeps_marker_ranges_start_values_depth_and_identical_adjacent_lists() {
        let (text, rich) =
            crate::interchange::decode_clipboard_rtf(include_bytes!("lists/fixture.rtf")).unwrap();
        assert_eq!(
            text,
            "\t5.\tOuter\n\t(c)\tInner\n\t9.\tOuter\n\t5.\tOther\n\t6.\t7. Literal\n7. Plain\n"
        );
        let (_, repeated) =
            crate::interchange::decode_clipboard_rtf(include_bytes!("lists/fixture.rtf")).unwrap();
        assert_eq!(rich, repeated);
        let rich = rich.unwrap();
        let prefixes = rich.list_prefixes();
        assert_eq!(prefixes.len(), 5);
        let definitions = prefixes
            .iter()
            .map(|p| p.list.as_ref().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(definitions[0], definitions[2]);
        assert_eq!(definitions[3], definitions[4]);
        assert_ne!(definitions[0].id, definitions[3].id);
        assert_eq!(definitions[0].style, definitions[3].style);
        assert_eq!((definitions[0].start, definitions[3].start), (5, 5));
        assert_eq!(definitions[1].start, 3);
        assert_eq!(definitions[1].style.marker(28), "(b)");
        assert_eq!(prefixes[1].depth, 1);
        assert_eq!(prefixes[2].kind, ListKind::Numbered(9));
        assert_eq!(&text[prefixes[1].range.clone()], "\t(c)\t");
    }

    #[test]
    fn range_recognition_stops_at_paragraph_boundary_and_keeps_unframed_text() {
        assert_eq!(framed_marker("8.\titem C\n\t9.\titem D"), None);
        assert_eq!(framed_marker("\t8. item C\n\t9.\titem D"), None);
        assert_eq!(framed_marker("\t9.\titem D"), Some((4, "9.")));
    }
}
