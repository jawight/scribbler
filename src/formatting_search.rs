use crate::{
    organization::ReferenceTarget,
    project::{Item, Kind, Project},
    rich_text::{
        AnnotationKind, CharacterFormat, DEFAULT_INLINE_ANNOTATION_COLOR, IMAGE_MARKER,
        ImageSource, NamedStyle, RevisionLevel, RevisionSettings, TextColor,
    },
    writing::FindDirection,
};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use uuid::Uuid;

mod same_style;

pub use same_style::{all_same_style, next_same_style, paragraph_boundary};

macro_rules! choices {
    ($name:ident, $first:ident => $first_label:literal $(, $value:ident => $label:literal)+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            #[default]
            $first,
            $($value),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[Self::$first, $(Self::$value),+];

            pub fn label(self) -> &'static str {
                match self {
                    Self::$first => $first_label,
                    $(Self::$value => $label),+
                }
            }
        }
    };
}

choices!(Criterion,
    Highlight => "Highlighted Text",
    Foreground => "Colored Text",
    LinkedNote => "Comments & Footnotes",
    InlineAnnotation => "Inline Annotations",
    InlineFootnote => "Inline Footnotes",
    Revision => "Revision Color",
    Style => "Style",
    Character => "Character Format",
    Link => "Links",
    Image => "Images",
    Table => "Tables",
    Preserved => "Preserved Formatting Text",
);
choices!(Scope, All => "All Documents", Current => "Current Editor");
choices!(Note, All => "All", Comment => "Comment", Footnote => "Footnote");
choices!(Link, All => "All", External => "Web/File Link", Document => "Document Link");
choices!(ColorRule,
    Any => "Any Color",
    Include => "Limit Search to Color",
    Exclude => "Exclude Color from Search",
);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ColorFilter {
    pub limited: bool,
    pub color: TextColor,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Traits {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub keep: bool,
}

impl Traits {
    fn allows(self, format: CharacterFormat) -> bool {
        (!self.bold || format.bold)
            && (!self.italic || format.italic)
            && (!self.underline || format.underline)
            && (!self.strikethrough || format.strikethrough)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub criterion: Criterion,
    pub scope: Scope,
    pub highlight: ColorFilter,
    pub foreground: ColorFilter,
    pub note: Note,
    pub link: Link,
    pub annotation_rule: ColorRule,
    pub annotation_color: TextColor,
    pub revision: RevisionLevel,
    pub traits: Traits,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            criterion: Criterion::default(),
            scope: Scope::default(),
            highlight: ColorFilter {
                limited: false,
                color: TextColor::rgb(255, 255, 0),
            },
            foreground: ColorFilter {
                limited: false,
                color: TextColor::rgb(255, 0, 0),
            },
            note: Note::default(),
            link: Link::default(),
            annotation_rule: ColorRule::default(),
            annotation_color: DEFAULT_INLINE_ANNOTATION_COLOR,
            revision: RevisionLevel::First,
            traits: Traits::default(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hit {
    pub range: Range<usize>,
    pub table: Option<Uuid>,
}

struct ColorMatch {
    chosen: TextColor,
    calibrated_to_srgb: Option<TextColor>,
    srgb_to_calibrated: Option<TextColor>,
}

impl ColorMatch {
    fn new(chosen: TextColor) -> Self {
        let (calibrated_to_srgb, srgb_to_calibrated) = rtf_colors(chosen);
        Self {
            chosen,
            calibrated_to_srgb,
            srgb_to_calibrated,
        }
    }

    fn matches(&self, actual: TextColor) -> bool {
        std::iter::once(self.chosen)
            .chain(self.calibrated_to_srgb)
            .chain(self.srgb_to_calibrated)
            .any(|color| {
                color.red.abs_diff(actual.red) <= 2
                    && color.green.abs_diff(actual.green) <= 2
                    && color.blue.abs_diff(actual.blue) <= 2
                    && color.alpha.abs_diff(actual.alpha) <= 2
            })
    }
}

#[cfg(target_os = "macos")]
fn rtf_colors(color: TextColor) -> (Option<TextColor>, Option<TextColor>) {
    use objc2::{
        class, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::AnyObject,
    };

    autoreleasepool(|_| {
        let convert = |to_srgb| {
            let [r, g, b, a] = [color.red, color.green, color.blue, color.alpha]
                .map(|channel| f64::from(channel) / 255.0);
            // AppKit reads legacy RTF color table entries as calibrated RGB.
            // Read components only after conversion to a component RGB space.
            unsafe {
                let (source, space): (Retained<AnyObject>, Retained<AnyObject>) = if to_srgb {
                    (
                        msg_send![class!(NSColor), colorWithCalibratedRed: r, green: g, blue: b, alpha: a],
                        msg_send![class!(NSColorSpace), sRGBColorSpace],
                    )
                } else {
                    (
                        msg_send![class!(NSColor), colorWithSRGBRed: r, green: g, blue: b, alpha: a],
                        msg_send![class!(NSColorSpace), genericRGBColorSpace],
                    )
                };
                let converted: Option<Retained<AnyObject>> =
                    msg_send![&*source, colorUsingColorSpace: &*space];
                let converted = converted?;
                let channel = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                Some(TextColor {
                    red: channel(msg_send![&*converted, redComponent]),
                    green: channel(msg_send![&*converted, greenComponent]),
                    blue: channel(msg_send![&*converted, blueComponent]),
                    alpha: channel(msg_send![&*converted, alphaComponent]),
                })
            }
        };
        (convert(true), convert(false))
    })
}

#[cfg(not(target_os = "macos"))]
fn rtf_colors(_: TextColor) -> (Option<TextColor>, Option<TextColor>) {
    (None, None)
}

pub fn binder_text(project: &Project) -> Vec<Uuid> {
    fn collect(items: &[Item], ids: &mut Vec<Uuid>) {
        for item in items {
            if item.kind == Kind::Trash {
                continue;
            }
            if item.kind == Kind::Text
                && !item.has_linked_media()
                && (item.attachments.is_empty() || !item.text.is_empty())
            {
                ids.push(item.id);
            }
            collect(&item.children, ids);
        }
    }

    let mut ids = Vec::new();
    collect(&project.items, &mut ids);
    ids
}

pub fn nearest(
    hits: &[Hit],
    selection: &Range<usize>,
    direction: FindDirection,
    previous_table: Option<Uuid>,
) -> Option<Hit> {
    let previous_index =
        previous_table.and_then(|table| hits.iter().position(|hit| hit.table == Some(table)));
    match direction {
        FindDirection::Forward => hits[previous_index.map_or(0, |index| index + 1)..]
            .iter()
            .find(|hit| hit.range.start >= selection.end),
        FindDirection::Backward => hits[..previous_index.unwrap_or(hits.len())]
            .iter()
            .rev()
            .find(|hit| hit.range.end <= selection.start),
    }
    .cloned()
}

pub fn ranges(
    item: &Item,
    settings: &Settings,
    phrase: &str,
    style: Option<&NamedStyle>,
    palette: RevisionSettings,
) -> Vec<Hit> {
    ranges_in_project(None, item, settings, phrase, style, palette)
}

pub fn ranges_in_project(
    project: Option<&Project>,
    item: &Item,
    settings: &Settings,
    phrase: &str,
    style: Option<&NamedStyle>,
    palette: RevisionSettings,
) -> Vec<Hit> {
    let Some(rich) = &item.rich_text else {
        return Vec::new();
    };
    let text = &item.text;
    let phrase = phrase.to_lowercase();
    let contains = |value: &str| phrase.is_empty() || value.to_lowercase().contains(&phrase);
    let matches_text = |range: &Range<usize>| text.get(range.clone()).is_some_and(contains);
    let color = match settings.criterion {
        Criterion::Highlight if settings.highlight.limited => Some(settings.highlight.color),
        Criterion::Foreground if settings.foreground.limited => Some(settings.foreground.color),
        Criterion::InlineAnnotation if settings.annotation_rule != ColorRule::Any => {
            Some(settings.annotation_color)
        }
        Criterion::Revision => Some(palette.color(settings.revision)),
        _ => None,
    }
    .map(ColorMatch::new);
    let color_matches = |actual: Option<TextColor>| {
        actual.is_some_and(|actual| {
            color
                .as_ref()
                .is_none_or(|selected| selected.matches(actual))
        })
    };
    let mut hits = Vec::new();

    if settings.criterion == Criterion::Table {
        for table in rich.tables() {
            let anchor = table.anchor().unwrap_or(text.len());
            if text.is_char_boundary(anchor)
                && (phrase.is_empty()
                    || contains(
                        &table
                            .rows()
                            .iter()
                            .map(|row| row.join("\t"))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ))
            {
                hits.push(Hit {
                    range: anchor..anchor,
                    table: Some(table.id),
                });
            }
        }
    } else {
        let mut ranges = Vec::new();
        let mut push = |range: Range<usize>| {
            if !range.is_empty() && text.get(range.clone()).is_some() {
                ranges.push(range);
            }
        };
        match settings.criterion {
            Criterion::LinkedNote | Criterion::InlineAnnotation | Criterion::InlineFootnote => {
                for note in rich.annotations() {
                    let eligible = match (settings.criterion, note.kind) {
                        (Criterion::LinkedNote, AnnotationKind::Comment) => {
                            settings.note != Note::Footnote
                        }
                        (Criterion::LinkedNote, AnnotationKind::Footnote) => {
                            settings.note != Note::Comment
                        }
                        (Criterion::InlineFootnote, AnnotationKind::InlineFootnote) => true,
                        (Criterion::InlineAnnotation, AnnotationKind::InlineAnnotation) => {
                            let same = color_matches(Some(
                                note.color.unwrap_or(DEFAULT_INLINE_ANNOTATION_COLOR),
                            ));
                            match settings.annotation_rule {
                                ColorRule::Any => true,
                                ColorRule::Include => same,
                                ColorRule::Exclude => !same,
                            }
                        }
                        _ => false,
                    };
                    if eligible
                        && if note.kind.is_inline() {
                            matches_text(&note.range)
                        } else {
                            contains(&note.body)
                        }
                    {
                        push(note.range.clone());
                    }
                }
            }
            Criterion::Link => {
                for link in rich.links() {
                    let (eligible, destination) = match &link.target {
                        ReferenceTarget::Item(id) => {
                            (settings.link != Link::External, id.to_string())
                        }
                        ReferenceTarget::External(address) => {
                            (settings.link != Link::Document, address.clone())
                        }
                    };
                    if eligible && (matches_text(&link.range) || contains(&destination)) {
                        push(link.range.clone());
                    }
                }
            }
            Criterion::Image => {
                let mut available = std::collections::HashMap::new();
                for image in rich.images() {
                    let path_name = match &image.source {
                        ImageSource::Linked(path) => {
                            path.file_name().and_then(|name| name.to_str())
                        }
                        ImageSource::Embedded(_) => None,
                        ImageSource::BinderUnavailable(_) => continue,
                        ImageSource::Binder(source) => {
                            if !*available.entry(source.item_id).or_insert_with(|| {
                                project.is_some_and(|project| {
                                    project.binder_image_bytes(source.item_id).is_ok()
                                })
                            }) {
                                continue;
                            }
                            Some(source.original_filename.as_str())
                        }
                    };
                    if image.equation.is_none()
                        && image.is_anchored_in(text)
                        && (contains(&image.name) || path_name.is_some_and(contains))
                    {
                        push(image.anchor..image.anchor + IMAGE_MARKER.len_utf8());
                    }
                }
            }
            Criterion::Preserved => {
                for range in rich.preserved_ranges() {
                    if matches_text(range) {
                        push(range.clone());
                    }
                }
            }
            Criterion::Character if settings.traits == Traits::default() => {}
            Criterion::Character if settings.traits.keep => {
                let traits = settings.traits;
                for paragraph in rich
                    .paragraph_styles()
                    .iter()
                    .filter(|p| !p.format.keep_with_next.is_off())
                {
                    let Some(tail) = text.get(paragraph.start..) else {
                        continue;
                    };
                    let end = tail
                        .find('\n')
                        .map_or(text.len(), |i| paragraph.start + i + 1);
                    if !(traits.bold || traits.italic || traits.underline || traits.strikethrough) {
                        let range = paragraph.start..end;
                        if matches_text(&range) {
                            push(range);
                        }
                    } else {
                        for span in rich
                            .spans()
                            .iter()
                            .filter(|span| traits.allows(span.format))
                        {
                            let range =
                                span.range.start.max(paragraph.start)..span.range.end.min(end);
                            if matches_text(&range) {
                                push(range);
                            }
                        }
                    }
                }
            }
            _ => {
                let mut merged: Vec<Range<usize>> = Vec::new();
                for span in rich.spans() {
                    let format = span.format;
                    let eligible = match settings.criterion {
                        Criterion::Highlight => color_matches(format.highlight),
                        Criterion::Foreground | Criterion::Revision => {
                            color_matches(format.foreground)
                        }
                        Criterion::Style => {
                            style.is_some_and(|style| format.named_style == Some(style.id))
                        }
                        Criterion::Character => settings.traits.allows(format),
                        _ => false,
                    };
                    if eligible && text.get(span.range.clone()).is_some() {
                        if let Some(last) = merged
                            .last_mut()
                            .filter(|last| last.end == span.range.start)
                        {
                            last.end = span.range.end;
                        } else {
                            merged.push(span.range.clone());
                        }
                    }
                }
                for range in merged {
                    if matches_text(&range) {
                        push(range);
                    }
                }
            }
        }
        hits.extend(ranges.into_iter().map(|range| Hit { range, table: None }));
    }
    hits.sort_by_key(|hit| (hit.range.start, hit.range.end));
    hits
}

pub fn document_link(item: &Item, selection: &Range<usize>) -> Option<Uuid> {
    item.rich_text
        .as_ref()?
        .links()
        .iter()
        .find_map(|link| match &link.target {
            ReferenceTarget::Item(id) if &link.range == selection && !selection.is_empty() => {
                Some(*id)
            }
            _ => None,
        })
}

pub fn update_title(
    item: &mut Item,
    selection: Range<usize>,
    target: Uuid,
    title: &str,
) -> Option<Range<usize>> {
    if title.is_empty()
        || !item.text.is_char_boundary(selection.start)
        || !item.text.is_char_boundary(selection.end)
        || document_link(item, &selection) != Some(target)
    {
        return None;
    }
    let range = selection.start..selection.start.checked_add(title.len())?;
    let mut text = item.text.clone();
    let mut rich = item.rich_text.clone()?;
    if &text[selection.clone()] != title {
        let format = rich.format_at(selection.start);
        let proof_reference = rich
            .links()
            .iter()
            .any(|link| link.range == selection && link.proof_reference);
        if !rich.remove_link(&selection) || !rich.reconcile_edit(&text, selection.clone(), title) {
            return None;
        }
        text.replace_range(selection, title);
        rich.apply(
            &text,
            range.clone(),
            crate::rich_text::FormatChange::Set(format),
        );
        let linked = if proof_reference {
            rich.set_proof_reference(&text, range.clone(), target)
        } else {
            rich.set_link(&text, range.clone(), ReferenceTarget::Item(target))
        };
        if !linked {
            return None;
        }
        if let Some(script) = &mut item.script {
            script.reconcile_text(&item.text, &text);
        }
        item.text = text;
        item.rich_text = Some(rich);
    }
    Some(range)
}
