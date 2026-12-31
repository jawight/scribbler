use objc2::{
    class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_foundation::NSString;

use super::scrivener_linked_notes::{self, LinkedNotes};

mod inline_notes;
mod lists;
mod paragraph_keeps;
mod tables;
mod writing_direction;
use std::{ffi::c_void, io, ops::Range as ByteRange, ptr, slice};

use crate::{
    organization::ReferenceTarget,
    rich_text::{
        CharacterFormat, FontFormat, FormatSpan, ParagraphAlignment, ParagraphFormat,
        ParagraphStyle, ParagraphTabStop, RichText, TabAlignment, TextColor, WritingDirection,
        paragraph_breaks,
    },
};

#[repr(C)]
struct Range {
    location: isize,
    length: isize,
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSLinkAttributeName: *const AnyObject;
    static NSFontAttributeName: *const AnyObject;
    static NSForegroundColorAttributeName: *const AnyObject;
    static NSBackgroundColorAttributeName: *const AnyObject;
    static NSUnderlineStyleAttributeName: *const AnyObject;
    static NSStrikethroughStyleAttributeName: *const AnyObject;
    static NSParagraphStyleAttributeName: *const AnyObject;
    static NSWritingDirectionAttributeName: *const AnyObject;
    static NSTabColumnTerminatorsAttributeName: *const AnyObject;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFAttributedStringGetAttribute(
        string: *const AnyObject,
        position: isize,
        name: *const AnyObject,
        effective_range: &mut Range,
    ) -> *const AnyObject;

    fn CFAttributedStringGetAttributes(
        string: *const AnyObject,
        position: isize,
        effective_range: &mut Range,
    ) -> *const AnyObject;
}

pub(super) fn read(bytes: &[u8]) -> io::Result<(String, Option<RichText>)> {
    read_body(bytes, None)
}

pub(super) fn read_import_body(
    bytes: &[u8],
    resolve_link: &dyn Fn(String) -> Option<ReferenceTarget>,
    notes: &mut LinkedNotes,
    omitted_pdf: &mut bool,
) -> io::Result<(String, Option<RichText>)> {
    let mut read_with_pictures = || {
        let groups = rtf_groups(bytes)?;
        let pictures = expose_embedded_pictures(bytes, &groups, true)?;
        *omitted_pdf |= pictures.omitted_pdf;
        if pictures.anchors.is_empty() && !pictures.omitted_pdf {
            return read_body_with_notes(bytes, Some(resolve_link), Some(notes));
        }
        let result = (|| {
            let (mut text, rich) =
                read_raw_body(&pictures.source, Some(resolve_link), Some(notes), false)?;
            let mut rich = rich.unwrap_or_default();
            autoreleasepool(|_| {
                read_sync_metadata(
                    &pictures.source,
                    &[],
                    &mut text,
                    &mut rich,
                    pictures.anchors,
                    None,
                )
            })?;
            tables::restore(&pictures.source, &mut text, &mut rich);
            paragraph_keeps::remove_indicators(&mut text, &mut rich);
            Ok((text, Some(rich)))
        })();
        if result.is_err() && pictures.has_pdf {
            *omitted_pdf = true;
        }
        result
    };
    let (mut text, rich) = read_with_pictures()
        .or_else(|_: io::Error| read_body_with_notes(bytes, Some(resolve_link), Some(notes)))?;
    let mut rich = rich.unwrap_or_default();
    inline_notes::restore(&mut text, &mut rich);
    Ok((text, (rich != RichText::default()).then_some(rich)))
}

pub(super) fn read_body(
    bytes: &[u8],
    resolve_link: Option<&dyn Fn(String) -> Option<ReferenceTarget>>,
) -> io::Result<(String, Option<RichText>)> {
    read_body_with_notes(bytes, resolve_link, None)
}

fn read_body_with_notes(
    bytes: &[u8],
    resolve_link: Option<&dyn Fn(String) -> Option<ReferenceTarget>>,
    notes: Option<&mut LinkedNotes>,
) -> io::Result<(String, Option<RichText>)> {
    let restore_tables = notes.is_some();
    let (mut text, rich) = read_raw_body(bytes, resolve_link, notes, true)?;
    let mut rich = rich.unwrap_or_default();
    if restore_tables {
        tables::restore(bytes, &mut text, &mut rich);
    }
    paragraph_keeps::remove_indicators(&mut text, &mut rich);
    Ok((text, (rich != RichText::default()).then_some(rich)))
}

fn read_raw_body(
    bytes: &[u8],
    resolve_link: Option<&dyn Fn(String) -> Option<ReferenceTarget>>,
    notes: Option<&mut LinkedNotes>,
    allow_saved_range: bool,
) -> io::Result<(String, Option<RichText>)> {
    // NSAttributedString and the returned NSDictionary are toll-free bridged
    // to their Core Foundation counterparts. Returned attribute dictionaries
    // remain alive while the attributed string is retained.
    autoreleasepool(|_| unsafe {
        let (document, text) = decode(bytes)?;
        let space: Retained<AnyObject> = msg_send![class!(NSColorSpace), sRGBColorSpace];
        let mut spans = Vec::new();
        let mut fonts = Vec::new();
        let mut paragraphs = Vec::new();
        let mut lists = lists::ImportedLists::default();
        let directions = writing_direction::DirectionProbes::read(bytes, &text);
        let mut inline = directions.inline.into_iter().peekable();
        let mut inline_direction = WritingDirection::Natural;
        let mut paragraph_starts = std::iter::once(0)
            .chain(paragraph_breaks(&text).map(|line_break| line_break.end))
            .peekable();
        let mut offset = 0;
        let mut utf16_offset = 0;
        let mut characters = text.chars();
        while offset < text.len() {
            let start = offset;
            let mut range = Range {
                location: 0,
                length: 0,
            };
            let attributes = CFAttributedStringGetAttributes(&*document, utf16_offset, &mut range);
            let end = range.location + range.length;
            if attributes.is_null() || end <= utf16_offset {
                return Err(super::invalid("Could not read RTF attribute ranges."));
            }
            while utf16_offset < end {
                let character = characters.next().ok_or_else(|| {
                    super::invalid("The RTF attribute range exceeds the decoded text.")
                })?;
                offset += character.len_utf8();
                utf16_offset += character.len_utf16() as isize;
            }
            if utf16_offset != end {
                return Err(super::invalid(
                    "The RTF contains an invalid attribute boundary.",
                ));
            }
            let font = attribute(&*attributes, NSFontAttributeName);
            if let Some(format) = font.as_deref().and_then(font_format) {
                fonts.push(FormatSpan {
                    range: start..offset,
                    format,
                });
            }
            let format = character_format(&*attributes, &space, font.as_deref());
            let mut part = start;
            while let Some((at, direction)) = inline.next_if(|(at, _)| *at < offset) {
                push_directional_span(&mut spans, part..at, format, inline_direction);
                part = at;
                inline_direction = direction;
            }
            push_directional_span(&mut spans, part..offset, format, inline_direction);
            if paragraph_starts.peek().is_some_and(|start| *start < offset) {
                let style = attribute(&*attributes, NSParagraphStyleAttributeName);
                let native = style
                    .as_deref()
                    .map_or_else(ParagraphFormat::default, paragraph_format);
                while let Some(start) = paragraph_starts.next_if(|start| *start < offset) {
                    if let Some(style) = &style {
                        lists.read_paragraph(&text, start, style);
                    }
                    let mut format = native.clone();
                    if format.writing_direction == WritingDirection::Natural
                        && directions.explicit_ltr.binary_search(&start).is_ok()
                    {
                        format.writing_direction = WritingDirection::LeftToRight;
                    }
                    if format != ParagraphFormat::default() {
                        paragraphs.push(ParagraphStyle { start, format });
                    }
                }
            }
        }
        drop(paragraph_starts);
        let mut rich = RichText::from_spans(&text, spans);
        rich.set_fonts(&text, fonts);
        rich.set_paragraph_styles(paragraphs);
        lists.apply(&text, &mut rich);
        if let Some(resolve_link) = resolve_link {
            let mut note_anchors = Vec::new();
            for link in read_links(&document, &text) {
                if notes.is_some()
                    && scrivener_linked_notes::destination_id(&link.destination).is_some()
                {
                    note_anchors.push(link);
                } else if let Some(target) = resolve_link(link.destination) {
                    rich.set_link(&text, link.range, target);
                }
            }
            if let Some(notes) = notes {
                notes.attach(&text, &mut rich, note_anchors, allow_saved_range);
            }
        }
        paragraph_keeps::restore_standard(bytes, &text, &mut rich);
        let has_rich_text = rich != RichText::default();
        Ok((text, has_rich_text.then_some(rich)))
    })
}

pub(super) fn read_sync_body(
    bytes: &[u8],
    project: Option<&crate::project::Project>,
    omit_style_identities: bool,
) -> io::Result<(String, Option<RichText>)> {
    let groups = rtf_groups(bytes)?;
    let EmbeddedPictures {
        source: exposed,
        anchors: images,
        ..
    } = expose_embedded_pictures(bytes, &groups, false)?;
    let (bytes, groups) = if exposed.is_empty() {
        (bytes, groups)
    } else {
        (exposed.as_slice(), rtf_groups(&exposed)?)
    };
    let resolve = |url: String| {
        if let Some(address) = url.strip_prefix("scribbler-sync://") {
            let (project_id, item_id) = address.split_once('/')?;
            let project = project?;
            let item_id = uuid::Uuid::parse_str(item_id).ok()?;
            if uuid::Uuid::parse_str(project_id).ok()? == project.id
                && project.get(item_id).is_some()
            {
                return Some(ReferenceTarget::Item(item_id));
            }
            return None;
        }
        Some(ReferenceTarget::External(url))
    };
    let (mut text, rich) = read_raw_body(bytes, Some(&resolve), None, false)?;
    let mut rich = rich.unwrap_or_default();
    autoreleasepool(|_| {
        read_sync_metadata(
            bytes,
            &groups,
            &mut text,
            &mut rich,
            images,
            project.filter(|_| !omit_style_identities),
        )
    })?;
    paragraph_keeps::remove_indicators(&mut text, &mut rich);
    // Cocoa exposes RTF soft line breaks as Unicode line separators.
    let mut normalized = String::with_capacity(text.len());
    let mut soft_breaks = Vec::new();
    for character in text.chars() {
        if character == '\u{2028}' {
            soft_breaks.push(normalized.len());
            normalized.push('\n');
        } else {
            normalized.push(character);
        }
    }
    // Shift byte ranges one separator at a time so visible formatting and links
    // retain their original anchors.
    if !soft_breaks.is_empty() {
        let mut updated = text;
        for &offset in &soft_breaks {
            let end = offset + '\u{2028}'.len_utf8();
            rich.reconcile_edit(&updated, offset..end, "\n");
            updated.replace_range(offset..end, "\n");
        }
        for offset in soft_breaks {
            rich.mark_soft_break(&normalized, offset);
        }
    }
    Ok((normalized, (rich != RichText::default()).then_some(rich)))
}

// AppKit treats U+FFFC as an attachment, so use a temporary private-use
// character of equal UTF-8 length when asking it to locate a picture.
const PICTURE_PLACEHOLDER: &str = "\u{e000}";

enum SyncBoundary {
    CommentStart(u32),
    CommentEnd(u32),
    StyleStart(uuid::Uuid),
    StyleEnd(uuid::Uuid),
    Image(usize),
}

fn read_sync_metadata(
    bytes: &[u8],
    groups: &[ByteRange<usize>],
    text: &mut String,
    rich: &mut RichText,
    images: Vec<(usize, EmbeddedAttachment)>,
    style_project: Option<&crate::project::Project>,
) -> io::Result<()> {
    use crate::rich_text::{AnnotationKind, FormatChange};
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    let style_project = style_project.filter(|project| {
        groups.iter().any(|range| {
            destination(&bytes[range.clone()], br"{\*\scribblersync ").and_then(parse_uuid)
                == Some(project.id)
        })
    });
    let mut styles = HashMap::new();
    if let Some(project) = style_project {
        for range in groups {
            let Some(definition) = bytes[range.clone()].strip_prefix(br"{\*\cs") else {
                continue;
            };
            let Some((number, _)) = control_number(definition) else {
                continue;
            };
            let marker = br"{\*\scribblerstyle ";
            let Some(start) = definition
                .windows(marker.len())
                .position(|bytes| bytes == marker)
            else {
                continue;
            };
            let id = definition[start + marker.len()..]
                .split(|&byte| byte == b'}')
                .next()
                .and_then(parse_uuid);
            if let Some(id) = id.filter(|id| {
                project
                    .formatting
                    .styles
                    .iter()
                    .any(|style| style.id == *id)
            }) {
                styles.insert(number, id);
            }
        }
    }

    let mut boundaries: Vec<_> = images
        .iter()
        .enumerate()
        .map(|(index, (offset, _))| (*offset, SyncBoundary::Image(index)))
        .collect();
    let mut comment_bodies = BTreeMap::new();
    for range in groups {
        let group = &bytes[range.clone()];
        for (prefix, start) in [
            (&br"{\*\atrfstart "[..], true),
            (&br"{\*\atrfend "[..], false),
        ] {
            if let Some((id, _)) = destination(group, prefix).and_then(control_number) {
                let event = if start {
                    SyncBoundary::CommentStart(id)
                } else {
                    SyncBoundary::CommentEnd(id)
                };
                boundaries.push((range.end, event));
            }
        }
        if let Some(annotation) = group.strip_prefix(br"{\*\annotation")
            && let Some(reference) = annotation.trim_ascii_start().strip_prefix(br"{\*\atnref ")
            && let Some((index, digits)) = control_number(reference)
            && let Some(body) = reference[digits..].trim_ascii_start().strip_prefix(b"}")
        {
            let mut document = br"{\rtf1\ansi\uc1 ".to_vec();
            document.extend_from_slice(body);
            let (_, body) = decode(&document)?;
            comment_bodies.insert(index, body);
        }
        if let Some(control) = group.strip_prefix(br"{\cs")
            && let Some((number, digits)) = control_number(control)
            && let Some(&style) = styles.get(&number)
        {
            let mut start = range.start + br"{\cs".len() + digits;
            start += usize::from(bytes.get(start) == Some(&b' '));
            boundaries.push((start, SyncBoundary::StyleStart(style)));
            boundaries.push((range.end - 1, SyncBoundary::StyleEnd(style)));
        }
    }
    if boundaries.is_empty() {
        return Ok(());
    }

    // AppKit decodes text and formatting but drops annotation/style ranges.
    // Read a second copy with temporary text markers at RTF range boundaries,
    // then require the same decoded body before using the resulting offsets.
    boundaries.sort_by_key(|(offset, _)| *offset);
    let token = format!("[{}]", uuid::Uuid::new_v4());
    let mut marked = Vec::with_capacity(bytes.len());
    let mut start = 0;
    for (offset, _) in &boundaries {
        marked.extend_from_slice(&bytes[start..*offset]);
        marked.push(b'{');
        marked.extend_from_slice(token.as_bytes());
        marked.push(b'}');
        start = *offset;
    }
    marked.extend_from_slice(&bytes[start..]);
    let (_, marked) = decode(&marked)?;
    let (mut body, mut offsets) = (String::new(), Vec::new());
    let mut fragments = marked.split(&token);
    body.push_str(fragments.next().unwrap_or_default());
    for fragment in fragments {
        offsets.push(body.len());
        body.push_str(fragment);
    }
    if body != *text || offsets.len() != boundaries.len() {
        if images.is_empty() {
            return Ok(());
        }
        return Err(super::invalid("Could not locate embedded RTF pictures."));
    }

    let mut comment_ranges = BTreeMap::<u32, (Option<usize>, Option<usize>)>::new();
    let mut active_styles = Vec::new();
    let mut images: Vec<_> = images.into_iter().map(|(_, data)| Some(data)).collect();
    for ((_, boundary), offset) in boundaries.into_iter().zip(offsets) {
        match boundary {
            SyncBoundary::CommentStart(id) => {
                comment_ranges.entry(id).or_default().0 = Some(offset)
            }
            SyncBoundary::CommentEnd(id) => comment_ranges.entry(id).or_default().1 = Some(offset),
            SyncBoundary::Image(index) => {
                if let Some(anchor) = offset.checked_sub(PICTURE_PLACEHOLDER.len())
                    && text.get(anchor..offset) == Some(PICTURE_PLACEHOLDER)
                    && let Some(attachment) = images[index].take()
                {
                    let mut marker = [0; 4];
                    text.replace_range(
                        anchor..offset,
                        crate::rich_text::IMAGE_MARKER.encode_utf8(&mut marker),
                    );
                    match attachment {
                        EmbeddedAttachment::Raster(data) => {
                            rich.register_embedded_image(
                                text,
                                anchor,
                                "External Image".into(),
                                data,
                            );
                        }
                        EmbeddedAttachment::Pdf {
                            data,
                            name,
                            mut equation,
                        } => {
                            if let Some(equation) = &mut equation {
                                let before = text[..anchor].rsplit('\n').next().unwrap_or_default();
                                let after = text[offset..].split('\n').next().unwrap_or_default();
                                equation.display |=
                                    before.trim().is_empty() && after.trim().is_empty();
                            }
                            rich.register_imported_pdf(text, anchor, name, data, equation);
                        }
                    }
                }
            }
            SyncBoundary::StyleStart(id) => active_styles.push((id, offset)),
            SyncBoundary::StyleEnd(id) => {
                if let Some(index) = active_styles.iter().rposition(|(style, _)| *style == id) {
                    let (_, start) = active_styles.remove(index);
                    let endpoints: BTreeSet<_> = rich
                        .spans()
                        .iter()
                        .flat_map(|span| [span.range.start, span.range.end])
                        .filter(|&point| start < point && point < offset)
                        .collect();
                    let mut starts = std::iter::once(start).chain(endpoints).chain([offset]);
                    let mut start = starts.next().expect("range start exists");
                    for end in starts {
                        let mut format = rich.format_at(start);
                        format.named_style = Some(id);
                        rich.apply(text, start..end, FormatChange::Set(format));
                        start = end;
                    }
                }
            }
        }
    }
    if images.iter().any(Option::is_some) {
        return Err(super::invalid("Could not locate an embedded RTF picture."));
    }
    for (id, body) in comment_bodies {
        if let Some(&(Some(start), Some(end))) = comment_ranges.get(&id) {
            rich.add_annotation(text, start..end, AnnotationKind::Comment, body);
        }
    }
    Ok(())
}

fn destination<'a>(group: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    Some(group.strip_prefix(prefix)?.strip_suffix(b"}")?.trim_ascii())
}

fn parse_uuid(bytes: &[u8]) -> Option<uuid::Uuid> {
    uuid::Uuid::parse_str(std::str::from_utf8(bytes).ok()?).ok()
}

fn control_number(bytes: &[u8]) -> Option<(u32, usize)> {
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let number = std::str::from_utf8(&bytes[..digits]).ok()?.parse().ok()?;
    Some((number, digits))
}

#[derive(Default)]
struct EmbeddedPictures {
    source: Vec<u8>,
    anchors: Vec<(usize, EmbeddedAttachment)>,
    omitted_pdf: bool,
    has_pdf: bool,
}

enum EmbeddedAttachment {
    Raster(String),
    Pdf {
        data: String,
        name: String,
        equation: Option<crate::rich_text::Equation>,
    },
}

const PDF_DESTINATION: &[u8] = br"{\*\scrivenerpdf ";
const PDF_FILENAME: &[u8] = br"{\*\pdffilename ";

fn read_inline_pdf(group: &[u8]) -> io::Result<EmbeddedAttachment> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let invalid = || super::invalid("Malformed inline PDF attachment.");
    let mut body = group
        .trim_ascii()
        .strip_prefix(b"{")
        .and_then(|inner| inner.strip_suffix(b"}"))
        .ok_or_else(invalid)?
        .trim_ascii_start();
    let mut name = "Inline PDF".to_owned();
    if let Some(filename) = body.strip_prefix(PDF_FILENAME) {
        let end = filename
            .iter()
            .position(|&byte| byte == b'}')
            .ok_or_else(invalid)?;
        if let Ok(label) = std::str::from_utf8(&filename[..end])
            && !label.is_empty()
            && label.len() <= 255
            && label
                .chars()
                .all(|ch| !ch.is_control() && !matches!(ch, '/' | '\\' | '{'))
        {
            name = label.to_owned();
        }
        body = &filename[end + 1..];
    }
    let data = read_picture_data(body.trim_ascii_start()).map_err(|_| invalid())?;
    if !data.starts_with(b"%PDF-") {
        return Err(invalid());
    }
    let pdf = crate::pdf_preview::Document::open(&data)?;
    if pdf.first_page_media_size().is_none() {
        return Err(invalid());
    }
    Ok(EmbeddedAttachment::Pdf {
        name,
        data: STANDARD.encode(data),
        equation: pdf.imported_equation(),
    })
}

fn expose_embedded_pictures(
    bytes: &[u8],
    groups: &[ByteRange<usize>],
    include_pdf: bool,
) -> io::Result<EmbeddedPictures> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let mut pictures: Vec<_> = groups
        .iter()
        .filter(|range| {
            let group = &bytes[(*range).clone()];
            (include_pdf && group.starts_with(PDF_DESTINATION))
                || group
                    .strip_prefix(br"{\pict")
                    .is_some_and(|tail| !tail.first().is_some_and(u8::is_ascii_alphabetic))
        })
        .collect();
    pictures.sort_by_key(|range| range.start);
    if pictures.is_empty() {
        return Ok(EmbeddedPictures::default());
    }

    let mut exposed = Vec::with_capacity(bytes.len());
    let mut images = Vec::new();
    let mut omitted_pdf = false;
    let mut has_pdf = false;
    let mut start = 0;
    for range in pictures {
        if range.start < start {
            continue;
        }
        let group = &bytes[range.start..range.end - 1];
        let attachment = if let Some(pdf) = group.strip_prefix(PDF_DESTINATION) {
            has_pdf = true;
            match read_inline_pdf(pdf) {
                Ok(attachment) => attachment,
                Err(_) => {
                    omitted_pdf = true;
                    exposed.extend_from_slice(&bytes[start..range.start]);
                    start = range.end;
                    continue;
                }
            }
        } else {
            let data = read_picture_data(&group[br"{\pict".len()..]).and_then(|data| {
                crate::rich_text::validate_image_data(&data)?;
                Ok(data)
            });
            let data = match data {
                Ok(data) => data,
                Err(_) if include_pdf => {
                    exposed.extend_from_slice(&bytes[start..range.start]);
                    start = range.end;
                    continue;
                }
                Err(error) => return Err(error),
            };
            EmbeddedAttachment::Raster(STANDARD.encode(data))
        };
        exposed.extend_from_slice(&bytes[start..range.start]);
        exposed.extend_from_slice(br"{\uc1\u-8192?}");
        start = range.end;
        images.push((exposed.len(), attachment));
    }
    exposed.extend_from_slice(&bytes[start..]);
    Ok(EmbeddedPictures {
        source: exposed,
        anchors: images,
        omitted_pdf,
        has_pdf,
    })
}

fn read_picture_data(mut group: &[u8]) -> io::Result<Vec<u8>> {
    let invalid = || super::invalid("Malformed embedded RTF picture.");
    while let Some(control) = group.strip_prefix(b"\\") {
        let letters = control
            .iter()
            .take_while(|byte| byte.is_ascii_alphabetic())
            .count();
        let word = &control[..letters];
        let number = &control[letters..];
        let negative = usize::from(number.first() == Some(&b'-'));
        let digits = number[negative..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        group = &number[negative + digits..];
        if let Some(rest) = group.strip_prefix(b" ") {
            group = rest;
        }
        if word == b"bin" {
            let (length, _) = control_number(number).ok_or_else(invalid)?;
            return group
                .get(..length as usize)
                .filter(|data| data.len() <= crate::rich_text::MAX_IMAGE_BYTES)
                .map(<[u8]>::to_vec)
                .ok_or_else(invalid);
        }
        if word.is_empty() {
            return Err(invalid());
        }
        group = group.trim_ascii_start();
    }

    let mut data = Vec::new();
    let mut high = None;
    for byte in group
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
    {
        let nibble = char::from(byte).to_digit(16).ok_or_else(invalid)? as u8;
        if let Some(previous) = high.take() {
            if data.len() == crate::rich_text::MAX_IMAGE_BYTES {
                return Err(invalid());
            }
            data.push(previous << 4 | nibble);
        } else {
            high = Some(nibble);
        }
    }
    if high.is_some() || data.is_empty() {
        return Err(invalid());
    }
    Ok(data)
}

#[derive(Clone, Copy)]
enum RtfToken<'a> {
    GroupStart(usize),
    GroupEnd(usize),
    Word {
        name: &'a [u8],
        start: usize,
        end: usize,
    },
}

struct RtfTokens<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> RtfTokens<'a> {
    fn new(bytes: &'a [u8]) -> Option<Self> {
        let at = bytes.iter().position(|byte| !byte.is_ascii_whitespace())?;
        bytes[at..]
            .starts_with(br"{\rtf1")
            .then_some(Self { bytes, at })
    }

    fn next_token(&mut self) -> io::Result<Option<RtfToken<'a>>> {
        let bytes = self.bytes;
        while let Some(byte) = bytes.get(self.at).copied() {
            let start = self.at;
            self.at += 1;
            match byte {
                b'{' => return Ok(Some(RtfToken::GroupStart(start))),
                b'}' => return Ok(Some(RtfToken::GroupEnd(self.at))),
                b'\\' => {
                    let name_start = self.at;
                    while bytes.get(self.at).is_some_and(u8::is_ascii_alphabetic) {
                        self.at += 1;
                    }
                    if self.at == name_start {
                        self.at = (self.at
                            + if bytes.get(self.at) == Some(&b'\'') {
                                3
                            } else {
                                1
                            })
                        .min(bytes.len());
                        continue;
                    }
                    let name = &bytes[name_start..self.at];
                    let argument = self.at;
                    if bytes.get(self.at) == Some(&b'-')
                        && bytes.get(self.at + 1).is_some_and(u8::is_ascii_digit)
                    {
                        self.at += 1;
                    }
                    while bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
                        self.at += 1;
                    }
                    let argument_end = self.at;
                    self.at += usize::from(bytes.get(self.at) == Some(&b' '));
                    if name == b"bin" {
                        let length = std::str::from_utf8(&bytes[argument..argument_end])
                            .ok()
                            .and_then(|value| value.parse::<usize>().ok())
                            .ok_or_else(invalid_rtf)?;
                        self.at = self
                            .at
                            .checked_add(length)
                            .filter(|end| *end <= bytes.len())
                            .ok_or_else(invalid_rtf)?;
                    }
                    return Ok(Some(RtfToken::Word {
                        name,
                        start: name_start,
                        end: self.at,
                    }));
                }
                _ => {}
            }
        }
        Ok(None)
    }
}

fn invalid_rtf() -> io::Error {
    super::invalid("Malformed RTF document.")
}

pub(super) fn rtf_groups(bytes: &[u8]) -> io::Result<Vec<ByteRange<usize>>> {
    let mut tokens = RtfTokens::new(bytes).ok_or_else(invalid_rtf)?;
    let mut groups = Vec::new();
    let mut open = Vec::new();
    while let Some(token) = tokens.next_token()? {
        match token {
            RtfToken::GroupStart(start) => open.push(start),
            RtfToken::GroupEnd(end) => {
                groups.push(open.pop().ok_or_else(invalid_rtf)?..end);
                if open.is_empty() {
                    if bytes[end..].iter().any(|byte| !byte.is_ascii_whitespace()) {
                        return Err(invalid_rtf());
                    }
                    return Ok(groups);
                }
            }
            RtfToken::Word { .. } => {}
        }
    }
    Err(invalid_rtf())
}

fn decode(bytes: &[u8]) -> io::Result<(Retained<AnyObject>, String)> {
    // NSData copies the input bytes. The NSString byte pointer is borrowed
    // only until conversion to an owned Rust string.
    unsafe {
        let data: Retained<AnyObject> = msg_send![
            class!(NSData), dataWithBytes: bytes.as_ptr().cast::<c_void>(), length: bytes.len()
        ];
        let document: Option<Retained<AnyObject>> = msg_send![
            msg_send![class!(NSAttributedString), alloc], initWithRTF: &*data,
            documentAttributes: ptr::null_mut::<*mut AnyObject>()
        ];
        let document = document.ok_or_else(|| super::invalid("Could not read RTF."))?;
        let string: Retained<AnyObject> = msg_send![&*document, string];
        // NSString's UTF-8 encoding constant is 4. Use the explicit length to
        // preserve embedded NUL characters.
        let len: usize = msg_send![&*string, lengthOfBytesUsingEncoding: 4_usize];
        let utf8: *const u8 = msg_send![&*string, UTF8String];
        if utf8.is_null() {
            return Err(super::invalid("Could not decode the RTF as UTF-8."));
        }
        let text = std::str::from_utf8(slice::from_raw_parts(utf8, len))
            .map_err(|_| super::invalid("Could not decode the RTF as UTF-8."))?
            .to_owned();

        Ok((document, text))
    }
}

pub(super) struct AttributedLink {
    pub range: ByteRange<usize>,
    pub destination: String,
}

pub(super) fn read_note(bytes: &[u8]) -> io::Result<(String, Vec<AttributedLink>)> {
    autoreleasepool(|_| {
        let (document, text) = decode(bytes)?;
        let links = read_links(&document, &text);
        Ok((text, links))
    })
}

fn read_links(document: &AnyObject, text: &str) -> Vec<AttributedLink> {
    let mut boundaries = Vec::new();
    for (offset, character) in text.char_indices() {
        boundaries.push(Some(offset));
        if character.len_utf16() == 2 {
            boundaries.push(None);
        }
    }
    boundaries.push(Some(text.len()));

    let mut links: Vec<AttributedLink> = Vec::new();
    let mut position = 0;
    while position < boundaries.len() - 1 {
        let mut range = Range {
            location: 0,
            length: 0,
        };
        // The returned link attribute is borrowed from the retained document.
        let attribute = unsafe {
            CFAttributedStringGetAttribute(
                document,
                position as isize,
                NSLinkAttributeName,
                &mut range,
            )
        };
        let Some(end) = range
            .location
            .checked_add(range.length)
            .and_then(|end| usize::try_from(end).ok())
            .filter(|end| *end > position && *end < boundaries.len())
        else {
            break;
        };
        if let (Some(start), Some(end_offset), Some(destination)) = (
            boundaries[position],
            boundaries[end],
            link_destination(attribute),
        ) {
            if let Some(previous) = links.last_mut().filter(|previous| {
                previous.range.end == start && previous.destination == destination
            }) {
                previous.range.end = end_offset;
            } else {
                links.push(AttributedLink {
                    range: start..end_offset,
                    destination,
                });
            }
        }
        position = end;
    }
    links
}

fn link_destination(value: *const AnyObject) -> Option<String> {
    // AppKit can represent a decoded RTF link as either NSURL or NSString.
    let value = unsafe { value.as_ref()? };
    unsafe {
        if msg_send![value, isKindOfClass: class!(NSURL)] {
            let url: Option<Retained<NSString>> = msg_send![value, absoluteString];
            Some(url?.to_string())
        } else if msg_send![value, isKindOfClass: class!(NSString)] {
            let string: Retained<NSString> = msg_send![value, copy];
            Some(string.to_string())
        } else {
            None
        }
    }
}

pub(super) fn font_format(font: &AnyObject) -> Option<FontFormat> {
    unsafe {
        let family: Option<Retained<NSString>> = msg_send![font, familyName];
        let point_size: f64 = msg_send![font, pointSize];
        Some(FontFormat {
            family: family?.to_string(),
            half_points: (point_size * 2.0).round() as u16,
        })
    }
}

pub(super) fn font_traits(font: &AnyObject) -> (bool, bool) {
    let traits: u32 = unsafe {
        let descriptor: Retained<AnyObject> = msg_send![font, fontDescriptor];
        msg_send![&*descriptor, symbolicTraits]
    };
    (traits & (1 << 1) != 0, traits & 1 != 0)
}

fn character_format(
    attributes: &AnyObject,
    space: &AnyObject,
    font: Option<&AnyObject>,
) -> CharacterFormat {
    unsafe {
        let (bold, italic) = font.map_or((false, false), font_traits);
        CharacterFormat {
            bold,
            italic,
            underline: number_attribute(attributes, NSUnderlineStyleAttributeName),
            strikethrough: number_attribute(attributes, NSStrikethroughStyleAttributeName),
            small_caps: false,
            foreground: color_attribute(attributes, NSForegroundColorAttributeName, space),
            highlight: color_attribute(attributes, NSBackgroundColorAttributeName, space),
            writing_direction: inline_writing_direction(attributes),
            ..CharacterFormat::default()
        }
    }
}

fn push_directional_span(
    spans: &mut Vec<FormatSpan>,
    range: ByteRange<usize>,
    mut format: CharacterFormat,
    direction: WritingDirection,
) {
    if direction != WritingDirection::Natural {
        format.writing_direction = direction;
    }
    if !range.is_empty() && format != CharacterFormat::default() {
        spans.push(FormatSpan { range, format });
    }
}

fn inline_writing_direction(attributes: &AnyObject) -> WritingDirection {
    unsafe {
        let Some(directions) = attribute(attributes, NSWritingDirectionAttributeName) else {
            return WritingDirection::Natural;
        };
        let direction: Option<Retained<AnyObject>> = msg_send![&*directions, lastObject];
        direction.map_or(WritingDirection::Natural, |number| {
            let direction: isize = msg_send![&*number, integerValue];
            match direction {
                0 | 2 => WritingDirection::LeftToRight,
                1 | 3 => WritingDirection::RightToLeft,
                _ => WritingDirection::Natural,
            }
        })
    }
}

fn attribute(attributes: &AnyObject, key: *const AnyObject) -> Option<Retained<AnyObject>> {
    // Keys are AppKit's constant NSString objects.
    unsafe { msg_send![attributes, objectForKey: &*key] }
}

fn paragraph_format(style: &AnyObject) -> ParagraphFormat {
    unsafe {
        let alignment: isize = msg_send![style, alignment];
        let left: f64 = msg_send![style, headIndent];
        let first: f64 = msg_send![style, firstLineHeadIndent];
        let before: f64 = msg_send![style, paragraphSpacingBefore];
        let after: f64 = msg_send![style, paragraphSpacing];
        let tail: f64 = msg_send![style, tailIndent];
        let line_spacing: f64 = msg_send![style, lineSpacing];
        let tab_interval: f64 = msg_send![style, defaultTabInterval];
        let min_height: f64 = msg_send![style, minimumLineHeight];
        let max_height: f64 = msg_send![style, maximumLineHeight];
        let direction: isize = msg_send![style, baseWritingDirection];
        let twips = |points: f64| (points * 20.0).round() as i32;
        let tabs: Retained<AnyObject> = msg_send![style, tabStops];
        let count: usize = msg_send![&*tabs, count];
        let tab_stops: Vec<_> = (0..count)
            .map(|index| {
                let tab: Retained<AnyObject> = msg_send![&*tabs, objectAtIndex: index];
                let kind: usize = msg_send![&*tab, tabStopType];
                ParagraphTabStop {
                    position_twips: twips(msg_send![&*tab, location]),
                    alignment: match kind {
                        1 => TabAlignment::Right,
                        2 => TabAlignment::Center,
                        3 => TabAlignment::Decimal,
                        _ => TabAlignment::Left,
                    },
                    column_terminators: tab_column_terminators(&tab),
                }
            })
            .collect();
        let left_tab_stop_twips = tab_stops
            .iter()
            .find(|stop| stop.alignment == TabAlignment::Left)
            .map(|stop| stop.position_twips);
        ParagraphFormat {
            alignment: match alignment {
                1 => ParagraphAlignment::Center,
                2 => ParagraphAlignment::Right,
                3 => ParagraphAlignment::Justified,
                _ => ParagraphAlignment::Left,
            },
            left_inset_twips: twips(left),
            first_line_offset_twips: twips(first - left),
            space_before_twips: twips(before),
            space_after_twips: twips(after),
            tail_indent_twips: twips(tail),
            line_spacing_twips: twips(line_spacing),
            // The RTF reader supplies its 36-point default even without a tab rule.
            repeated_tab_stop_twips: (tab_interval > 0.0 && twips(tab_interval) != 720)
                .then(|| twips(tab_interval)),
            fixed_line_height_twips: (min_height > 0.0 && twips(min_height) == twips(max_height))
                .then(|| twips(min_height)),
            minimum_line_height_twips: None,
            maximum_line_height_twips: None,
            writing_direction: match direction {
                1 => WritingDirection::RightToLeft,
                _ => WritingDirection::Natural,
            },
            left_tab_stop_twips,
            tab_stops,
            keep_with_next: Default::default(),
        }
    }
}

fn tab_column_terminators(tab: &AnyObject) -> String {
    unsafe {
        let options: Retained<AnyObject> = msg_send![tab, options];
        let Some(terminators) = attribute(&options, NSTabColumnTerminatorsAttributeName) else {
            return String::new();
        };
        let bitmap: Retained<AnyObject> = msg_send![&*terminators, bitmapRepresentation];
        let length: usize = msg_send![&*bitmap, length];
        let bytes: *const c_void = msg_send![&*bitmap, bytes];
        if length == 0 || bytes.is_null() {
            return String::new();
        }
        let bytes = slice::from_raw_parts(bytes.cast::<u8>(), length);
        const PLANE_BYTES: usize = 8192;
        let mut columns = String::new();
        let mut read_plane = |plane: u8, bits: &[u8]| {
            for (index, &byte) in bits.iter().enumerate().filter(|(_, byte)| **byte != 0) {
                for bit in 0..8 {
                    if byte & (1 << bit) != 0
                        && let Some(character) =
                            char::from_u32((u32::from(plane) << 16) | (index as u32 * 8 + bit))
                    {
                        columns.push(character);
                    }
                }
            }
        };
        // NSCharacterSet encodes the BMP first, then supplementary planes
        // as one plane-number byte followed by that plane's bitmap.
        let bmp_length = length.min(PLANE_BYTES);
        read_plane(0, &bytes[..bmp_length]);
        for plane in bytes[bmp_length..].chunks_exact(PLANE_BYTES + 1) {
            read_plane(plane[0], &plane[1..]);
        }
        let mut columns: Vec<_> = columns.chars().collect();
        columns.sort_unstable();
        columns.into_iter().collect()
    }
}

fn number_attribute(attributes: &AnyObject, key: *const AnyObject) -> bool {
    attribute(attributes, key).is_some_and(|value| {
        let style: isize = unsafe { msg_send![&*value, integerValue] };
        style != 0
    })
}

fn color_attribute(
    attributes: &AnyObject,
    key: *const AnyObject,
    space: &AnyObject,
) -> Option<TextColor> {
    let color = attribute(attributes, key)?;
    // Colors converted to sRGB support these component accessors.
    unsafe {
        let rgb: Option<Retained<AnyObject>> = msg_send![&*color, colorUsingColorSpace: space];
        let rgb = rgb?;
        let channel = |component: f64| (component.clamp(0.0, 1.0) * 255.0).round() as u8;
        Some(TextColor {
            red: channel(msg_send![&*rgb, redComponent]),
            green: channel(msg_send![&*rgb, greenComponent]),
            blue: channel(msg_send![&*rgb, blueComponent]),
            alpha: channel(msg_send![&*rgb, alphaComponent]),
        })
    }
}
