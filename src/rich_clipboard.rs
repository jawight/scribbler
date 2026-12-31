use eframe::egui;
use scribbler::rich_text::{InlineMark, NamedStyle, RichText};

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(super) struct ManuscriptSelection {
    pub text: String,
    #[serde(default)]
    pub word_selection: bool,
    pub rich: Option<RichText>,
    pub styles: Vec<NamedStyle>,
}

pub(super) fn assemble_selection<'a>(
    ranges: impl IntoIterator<Item = (&'a str, Option<&'a RichText>, std::ops::Range<usize>)>,
    styles: &[NamedStyle],
) -> Option<ManuscriptSelection> {
    let mut text = String::new();
    let mut formatting = RichText::default();
    for (source, rich, range) in ranges {
        let fragment = source.get(range.clone())?;
        if fragment.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        if let Some(rich) = rich.and_then(|rich| rich.clipboard_selection(source, range)) {
            formatting.append_at(text.len(), rich);
        }
        text.push_str(fragment);
    }
    if text.is_empty() {
        return None;
    }
    formatting.validate_ranges(&text);
    Some(ManuscriptSelection {
        word_selection: false,
        text,
        rich: (formatting != RichText::default()).then_some(formatting),
        styles: styles.to_vec(),
    })
}

pub(super) fn write_selection(
    ctx: &egui::Context,
    selection: &ManuscriptSelection,
    _project: &scribbler::project::Project,
) {
    #[cfg(test)]
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("ordinary copy test"), selection.clone()));
    #[cfg(all(not(test), target_os = "macos"))]
    if macos::copy_selection(selection, _project) {
        return;
    }
    ctx.copy_text(selection.text.clone());
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub(super) enum CutClipboardFailure {
    Prepare,
    Write,
}

pub(super) fn cut_selection<'a>(
    ctx: &egui::Context,
    ranges: impl IntoIterator<Item = (&'a str, Option<&'a RichText>, std::ops::Range<usize>)>,
    project: &scribbler::project::Project,
) -> bool {
    #[cfg(test)]
    let failure = ctx
        .data(|data| data.get_temp::<CutClipboardFailure>(egui::Id::new("cut clipboard failure")));
    #[cfg(test)]
    if matches!(failure, Some(CutClipboardFailure::Prepare)) {
        return false;
    }

    let Some(selection) = assemble_selection(ranges, &project.formatting.styles) else {
        return false;
    };
    #[cfg(test)]
    {
        if matches!(failure, Some(CutClipboardFailure::Write)) {
            return false;
        }
        write_selection(ctx, &selection, project);
        true
    }
    #[cfg(all(not(test), target_os = "macos"))]
    {
        let _ = ctx;
        macos::selection_item(&selection, project, true)
            .is_some_and(|item| macos::write_item(&item))
    }
    #[cfg(all(not(test), not(target_os = "macos")))]
    {
        // Egui's deferred clipboard output cannot confirm a write before deletion.
        let _ = (ctx, selection);
        false
    }
}

// Headless editor tests use egui's clipboard output without writing to the
// user's pasteboard. Native payloads are exercised with isolated items.
#[cfg(any(test, not(target_os = "macos")))]
pub(super) fn copy_manuscript(_selection: &ManuscriptSelection) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub(super) fn read_manuscript(_match_style: bool, fallback: &str) -> Option<ManuscriptSelection> {
    plain_selection(fallback)
}

#[cfg(target_os = "macos")]
impl ManuscriptSelection {
    fn normalize_line_breaks(mut self) -> Self {
        let breaks: Vec<_> = self
            .text
            .match_indices(['\r', '\u{2028}', '\u{2029}'])
            .map(|(start, marker)| {
                let soft = marker == "\u{2028}";
                let length = if self.text[start..].starts_with("\r\n") {
                    2
                } else {
                    marker.len()
                };
                (start..start + length, soft)
            })
            .collect();
        for (range, soft) in breaks.into_iter().rev() {
            if let Some(rich) = &mut self.rich {
                rich.reconcile_edit(&self.text, range.clone(), "\n");
            }
            let start = range.start;
            self.text.replace_range(range, "\n");
            if soft {
                self.rich
                    .get_or_insert_with(RichText::default)
                    .mark_soft_break(&self.text, start);
            }
        }
        self
    }
}

fn plain_selection(text: &str) -> Option<ManuscriptSelection> {
    (!text.is_empty()).then(|| ManuscriptSelection {
        word_selection: false,
        text: text
            .replace("\r\n", "\n")
            .replace(['\r', '\u{2028}', '\u{2029}'], "\n"),
        rich: None,
        styles: Vec::new(),
    })
}

#[cfg(all(not(test), target_os = "macos"))]
pub(super) use macos::copy_manuscript;
#[cfg(all(test, target_os = "macos"))]
pub(super) use macos::read_isolated;
#[cfg(target_os = "macos")]
pub(super) use macos::{has_plain_text, read_manuscript, read_text};

#[cfg(not(target_os = "macos"))]
pub(super) fn has_plain_text() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub(super) fn read_text() -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{InlineMark, ManuscriptSelection, plain_selection};
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSString;
    use scribbler::rich_text::AnnotationKind;
    use std::ops::Range;

    const TEXT_TYPE: &str = "public.utf8-plain-text";
    const MARKS_TYPE: &str = "local.scribbler.inline-marks";
    const LEGACY_TYPE: &str = "local.scribbler.inline-footnotes";
    const MANUSCRIPT_TYPE: &str = "local.scribbler.manuscript-selection";
    const RTF_TYPE: &str = "public.rtf";
    const MAX_RICH_BYTES: usize = 32 * 1024 * 1024;
    const MAX_MARK_BYTES: usize = 1024 * 1024;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetBytePtr(data: *const AnyObject) -> *const u8;
    }

    #[cfg(not(test))]
    pub(crate) fn copy_manuscript(selection: &ManuscriptSelection) -> bool {
        let Some(item) = make_manuscript_item(selection) else {
            return false;
        };
        write_item(&item)
    }

    #[cfg(not(test))]
    pub(super) fn copy_selection(
        selection: &ManuscriptSelection,
        project: &scribbler::project::Project,
    ) -> bool {
        selection_item(selection, project, false).is_some_and(|item| write_item(&item))
    }

    pub(super) fn selection_item(
        selection: &ManuscriptSelection,
        project: &scribbler::project::Project,
        require_complete: bool,
    ) -> Option<Retained<AnyObject>> {
        let item = prepare_manuscript_item(selection, require_complete)?;
        if let Some(rich) = selection.rich.as_ref() {
            match scribbler::compile::encode_sync_rtf(
                &selection.text,
                Some(rich),
                Some(project),
                true,
            ) {
                Ok(rtf) if rtf.len() <= MAX_RICH_BYTES => {
                    let kind = NSString::from_str(RTF_TYPE);
                    // SAFETY: NSData copies the buffer, and item accepts AppKit pasteboard types.
                    let ready: bool = unsafe {
                        let value: Retained<AnyObject> = msg_send![
                            class!(NSData), dataWithBytes: rtf.as_ptr().cast::<std::ffi::c_void>(), length: rtf.len()
                        ];
                        msg_send![&*item, setData: &*value, forType: &*kind]
                    };
                    if require_complete && !ready {
                        return None;
                    }
                }
                _ if require_complete => return None,
                _ => {}
            }
        }
        Some(item)
    }

    #[cfg(not(test))]
    pub(super) fn write_item(item: &AnyObject) -> bool {
        // SAFETY: AppKit is loaded in the editor. An array containing the
        // prepared NSPasteboardItem implements the pasteboard write contract.
        unsafe {
            let Some(pasteboard): Option<Retained<AnyObject>> =
                msg_send![class!(NSPasteboard), generalPasteboard]
            else {
                return false;
            };
            let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: item];
            let _: isize = msg_send![&*pasteboard, clearContents];
            msg_send![&*pasteboard, writeObjects: &*items]
        }
    }

    fn make_manuscript_item(selection: &ManuscriptSelection) -> Option<Retained<AnyObject>> {
        prepare_manuscript_item(selection, false)
    }

    fn prepare_manuscript_item(
        selection: &ManuscriptSelection,
        require_complete: bool,
    ) -> Option<Retained<AnyObject>> {
        let marks = selection
            .rich
            .as_ref()
            .map_or_else(Vec::new, |rich| rich.inline_marks(0..selection.text.len()));
        let item = if require_complete {
            make_item(&selection.text, &marks)?
        } else {
            make_item(&selection.text, &marks).or_else(|| make_item(&selection.text, &[]))?
        };
        match serde_json::to_string(selection) {
            Ok(encoded) if encoded.len() <= MAX_RICH_BYTES => {
                let value = NSString::from_str(&encoded);
                let kind = NSString::from_str(MANUSCRIPT_TYPE);
                // SAFETY: item is an NSPasteboardItem and both arguments are NSStrings.
                let ready: bool = unsafe { msg_send![&*item, setString: &*value, forType: &*kind] };
                if require_complete && !ready {
                    return None;
                }
            }
            _ if require_complete => return None,
            _ => {}
        }
        Some(item)
    }

    pub(crate) fn read_manuscript(
        match_style: bool,
        fallback: &str,
    ) -> Option<ManuscriptSelection> {
        first_item()
            .as_deref()
            .and_then(|item| read_manuscript_item(item, match_style, fallback))
            .or_else(|| plain_selection(fallback))
    }

    fn read_manuscript_item(
        item: &AnyObject,
        match_style: bool,
        fallback: &str,
    ) -> Option<ManuscriptSelection> {
        let string = |kind: &str| -> Option<Retained<NSString>> {
            let kind = NSString::from_str(kind);
            // SAFETY: item is an NSPasteboardItem and stringForType returns an NSString.
            unsafe { msg_send![item, stringForType: &*kind] }
        };
        let item_text = string(TEXT_TYPE).map(|text| text.to_string());
        if !fallback.is_empty()
            && let Some(text) = &item_text
            && text.replace("\r\n", "\n") != fallback
        {
            return plain_selection(fallback);
        }
        if match_style && let Some(plain) = item_text.as_deref().and_then(plain_selection) {
            return Some(plain);
        }
        if let Some(encoded) = string(MANUSCRIPT_TYPE)
            && encoded.len() <= MAX_RICH_BYTES
            && let Ok(mut selection) =
                serde_json::from_str::<ManuscriptSelection>(&encoded.to_string())
            && !selection.text.is_empty()
            && item_text
                .as_ref()
                .is_none_or(|text| *text == selection.text)
        {
            if match_style {
                return plain_selection(&selection.text);
            }
            if let Some(rich) = &mut selection.rich {
                rich.validate_ranges(&selection.text);
            }
            return Some(selection.normalize_line_breaks());
        }
        if let Some((text, rich)) = decode_rtf_item(item)
            && !text.is_empty()
        {
            return if match_style {
                plain_selection(&text)
            } else {
                Some(
                    ManuscriptSelection {
                        word_selection: false,
                        text,
                        rich,
                        styles: Vec::new(),
                    }
                    .normalize_line_breaks(),
                )
            };
        }
        if !match_style
            && let Some((text, marks)) = read_item(item)
            && !text.is_empty()
        {
            let mut rich = super::RichText::default();
            rich.apply_pasted_inline_marks(&text, 0..text.len(), &marks);
            return Some(
                ManuscriptSelection {
                    word_selection: false,
                    text,
                    rich: Some(rich),
                    styles: Vec::new(),
                }
                .normalize_line_breaks(),
            );
        }
        item_text
            .as_deref()
            .and_then(plain_selection)
            .or_else(|| plain_selection(fallback))
    }

    fn decode_rtf_item(item: &AnyObject) -> Option<(String, Option<super::RichText>)> {
        let kind = NSString::from_str(RTF_TYPE);
        // SAFETY: dataForType returns retained NSData. Its bytes stay valid through decoding.
        unsafe {
            let data: Option<Retained<AnyObject>> = msg_send![item, dataForType: &*kind];
            let data = data?;
            let length: usize = msg_send![&*data, length];
            if length == 0 || length > MAX_RICH_BYTES {
                return None;
            }
            let bytes = CFDataGetBytePtr(&*data);
            if bytes.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(bytes, length);
            if !bytes.starts_with(br"{\rtf") {
                return None;
            }
            scribbler::interchange::decode_clipboard_rtf(bytes).ok()
        }
    }

    fn make_item(text: &str, marks: &[InlineMark]) -> Option<Retained<AnyObject>> {
        if !valid_marks(text, marks) {
            return None;
        }
        let encoded = serde_json::to_string(marks).ok()?;
        if encoded.len() > MAX_MARK_BYTES {
            return None;
        }
        make_item_with_payload(text, &encoded, MARKS_TYPE)
    }

    fn make_item_with_payload(
        text: &str,
        encoded: &str,
        marks_type: &str,
    ) -> Option<Retained<AnyObject>> {
        let text = NSString::from_str(text);
        let text_type = NSString::from_str(TEXT_TYPE);
        let encoded = NSString::from_str(encoded);
        let marks_type = NSString::from_str(marks_type);

        // SAFETY: NSPasteboardItem accepts NSString values and type names.
        // Both values live in one item so readers can acquire them together.
        unsafe {
            let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
            let text_ready: bool = msg_send![&*item, setString: &*text, forType: &*text_type];
            let marks_ready: bool = msg_send![&*item, setString: &*encoded, forType: &*marks_type];
            (text_ready && marks_ready).then_some(item)
        }
    }

    fn first_item() -> Option<Retained<AnyObject>> {
        // SAFETY: AppKit returns an NSArray of NSPasteboardItems. Retaining
        // its first item keeps both values tied to a single clipboard item.
        unsafe {
            let pasteboard: Option<Retained<AnyObject>> =
                msg_send![class!(NSPasteboard), generalPasteboard];
            let items: Option<Retained<AnyObject>> = msg_send![&*pasteboard?, pasteboardItems];
            msg_send![&*items?, firstObject]
        }
    }

    fn read_item(item: &AnyObject) -> Option<(String, Vec<InlineMark>)> {
        let text_type = NSString::from_str(TEXT_TYPE);
        let marks_type = NSString::from_str(MARKS_TYPE);
        let legacy_type = NSString::from_str(LEGACY_TYPE);

        // SAFETY: The caller supplies an NSPasteboardItem obtained from AppKit.
        // Both selectors return retained NSStrings for the requested types.
        let (text, encoded, legacy) = unsafe {
            let encoded: Option<Retained<NSString>> = msg_send![item, stringForType: &*marks_type];
            let legacy = encoded.is_none();
            let encoded = encoded.or_else(|| msg_send![item, stringForType: &*legacy_type])?;
            if encoded.len() > MAX_MARK_BYTES {
                return None;
            }
            let text: Option<Retained<NSString>> = msg_send![item, stringForType: &*text_type];
            (text?.to_string(), encoded.to_string(), legacy)
        };
        let marks = decode(&text, &encoded, legacy)?;
        Some((text, marks))
    }

    pub(crate) fn has_plain_text() -> bool {
        let text_type = NSString::from_str(TEXT_TYPE);
        // SAFETY: NSPasteboard checks advertised types without reading their data.
        unsafe {
            let pasteboard: Option<Retained<AnyObject>> =
                msg_send![class!(NSPasteboard), generalPasteboard];
            let Some(pasteboard) = pasteboard else {
                return false;
            };
            let types: Retained<AnyObject> =
                msg_send![class!(NSArray), arrayWithObject: &*text_type];
            let available: Option<Retained<NSString>> =
                msg_send![&*pasteboard, availableTypeFromArray: &*types];
            available.is_some()
        }
    }

    pub(crate) fn read_text() -> Option<String> {
        let text_type = NSString::from_str(TEXT_TYPE);
        // SAFETY: AppKit's pasteboard returns an NSString for plain text.
        unsafe {
            let pasteboard: Option<Retained<AnyObject>> =
                msg_send![class!(NSPasteboard), generalPasteboard];
            let text: Option<Retained<NSString>> =
                msg_send![&*pasteboard?, stringForType: &*text_type];
            Some(text?.to_string())
        }
    }

    fn decode(text: &str, encoded: &str, legacy: bool) -> Option<Vec<InlineMark>> {
        if encoded.len() > MAX_MARK_BYTES {
            return None;
        }
        let marks: Vec<InlineMark> = if legacy {
            let ranges: Vec<Range<usize>> = serde_json::from_str(encoded).ok()?;
            ranges
                .into_iter()
                .map(|range| InlineMark {
                    range,
                    kind: AnnotationKind::InlineFootnote,
                    color: None,
                })
                .collect()
        } else {
            serde_json::from_str(encoded).ok()?
        };
        valid_marks(text, &marks).then_some(marks)
    }

    fn valid_marks(text: &str, marks: &[InlineMark]) -> bool {
        let mut prior_end = 0;
        marks.iter().all(|mark| {
            let range = &mark.range;
            let valid = mark.kind.is_inline()
                && range.start >= prior_end
                && range.start < range.end
                && text.get(range.clone()).is_some();
            prior_end = range.end;
            valid
        })
    }

    #[cfg(test)]
    pub(crate) fn read_isolated(
        text: Option<&str>,
        rtf: Option<&[u8]>,
        manuscript: Option<&ManuscriptSelection>,
        match_style: bool,
        fallback: &str,
    ) -> Option<ManuscriptSelection> {
        // SAFETY: The isolated item uses the same Foundation objects as the native pasteboard.
        let item = unsafe {
            let item = if let Some(selection) = manuscript {
                make_manuscript_item(selection)?
            } else {
                msg_send![class!(NSPasteboardItem), new]
            };
            if let Some(text) = text {
                let value = NSString::from_str(text);
                let kind = NSString::from_str(TEXT_TYPE);
                let ready: bool = msg_send![&*item, setString: &*value, forType: &*kind];
                assert!(ready);
            }
            if let Some(rtf) = rtf {
                let value: Retained<AnyObject> = msg_send![
                    class!(NSData), dataWithBytes: rtf.as_ptr().cast::<std::ffi::c_void>(), length: rtf.len()
                ];
                let kind = NSString::from_str(RTF_TYPE);
                let ready: bool = msg_send![&*item, setData: &*value, forType: &*kind];
                assert!(ready);
            }
            item
        };
        read_manuscript_item(&item, match_style, fallback)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use scribbler::rich_text::TextColor;

        fn footnote(range: Range<usize>) -> InlineMark {
            InlineMark {
                range,
                kind: AnnotationKind::InlineFootnote,
                color: None,
            }
        }

        #[test]
        fn e_cds_03_native_item_retains_rtf_and_project_aware_payload() {
            let project = scribbler::project::Project::new("Clipboard");
            let text = "Alpha\nBeta";
            let mut rich = super::super::RichText::default();
            rich.apply(text, 1..4, scribbler::rich_text::FormatChange::Bold(true));
            let selection = ManuscriptSelection {
                text: text.into(),
                word_selection: false,
                rich: Some(rich),
                styles: Vec::new(),
            };
            for require_complete in [false, true] {
                let item = selection_item(&selection, &project, require_complete).unwrap();
                let project_copy = read_manuscript_item(&item, false, text).unwrap();
                assert!(project_copy.rich.unwrap().format_at(1).bold);
                let (rtf_text, rtf_rich) = decode_rtf_item(&item).unwrap();
                assert_eq!(rtf_text.trim_end_matches('\n'), text);
                let rtf_rich = rtf_rich.unwrap();
                assert!(rtf_rich.format_at(1).bold);
                assert!(!rtf_rich.format_at(6).bold);
            }
        }

        #[test]
        fn cut_native_item_rejects_invalid_marks_before_writing() {
            let mut rich = super::super::RichText::default();
            rich.add_annotation("abcd", 1..2, AnnotationKind::InlineFootnote, "")
                .unwrap();
            let selection = ManuscriptSelection {
                text: "éé".into(),
                word_selection: false,
                rich: Some(rich),
                styles: Vec::new(),
            };
            assert!(prepare_manuscript_item(&selection, false).is_some());
            assert!(prepare_manuscript_item(&selection, true).is_none());
        }

        #[test]
        fn clipboard_native_item_retains_text_kinds_and_color() {
            let text = "Before é\r\nnote after";
            let marks = [
                footnote(7..15),
                InlineMark {
                    range: 16..21,
                    kind: AnnotationKind::InlineAnnotation,
                    color: Some(TextColor::rgb(30, 120, 180)),
                },
            ];
            let item = make_item(text, &marks).unwrap();
            assert_eq!(read_item(&item), Some((text.to_owned(), marks.to_vec())));
        }

        #[test]
        fn clipboard_reads_an_older_footnotes_item() {
            let text = "é!";
            let item = make_item_with_payload(
                text,
                r#"[{"start":0,"end":2},{"start":2,"end":3}]"#,
                LEGACY_TYPE,
            )
            .unwrap();
            assert_eq!(
                read_item(&item),
                Some((text.to_owned(), vec![footnote(0..2), footnote(2..3)]))
            );
        }

        #[test]
        fn clipboard_metadata_rejects_invalid_utf8_overlapping_ranges_and_linked_kinds() {
            for marks in [
                vec![footnote(1..2)],
                vec![footnote(0..4)],
                vec![footnote(0..3), footnote(2..3)],
                vec![footnote(2..3), footnote(0..2)],
                vec![footnote(2..2)],
                vec![InlineMark {
                    kind: AnnotationKind::Footnote,
                    ..footnote(0..2)
                }],
            ] {
                let encoded = serde_json::to_string(&marks).unwrap();
                assert_eq!(decode("é!", &encoded, false), None, "{encoded}");
                assert!(make_item("é!", &marks).is_none());
            }
            assert_eq!(decode("é!", "bad JSON", false), None);
            assert_eq!(decode("", &" ".repeat(MAX_MARK_BYTES + 1), false), None);
        }
    }
}
