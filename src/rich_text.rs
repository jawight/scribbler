mod paragraph_movement;
pub use paragraph_movement::ParagraphMove;

use crate::organization::ReferenceTarget;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{io, ops::Range, path::PathBuf, sync::Arc};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TextColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl TextColor {
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha: 255,
        }
    }
}

pub const DEFAULT_INLINE_ANNOTATION_COLOR: TextColor = TextColor::rgb(214, 42, 52);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionLevel {
    First,
    Second,
    Third,
    Fourth,
    Fifth,
}

impl RevisionLevel {
    pub const ALL: [Self; 5] = [
        Self::First,
        Self::Second,
        Self::Third,
        Self::Fourth,
        Self::Fifth,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::First => "First Revision",
            Self::Second => "Second Revision",
            Self::Third => "Third Revision",
            Self::Fourth => "Fourth Revision",
            Self::Fifth => "Fifth Revision",
        }
    }

    pub const fn color(self) -> TextColor {
        match self {
            Self::First => TextColor::rgb(179, 54, 51),
            Self::Second => TextColor::rgb(35, 101, 166),
            Self::Third => TextColor::rgb(33, 125, 70),
            Self::Fourth => TextColor::rgb(120, 65, 155),
            Self::Fifth => TextColor::rgb(161, 91, 0),
        }
    }

    pub fn recognizes(color: TextColor) -> bool {
        Self::ALL.iter().any(|level| level.color() == color)
    }

    pub fn toggle(active: &mut Option<Self>, level: Self) {
        *active = (*active != Some(level)).then_some(level);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RevisionSettings {
    pub colors: [TextColor; 5],
    pub inspector_notes: bool,
}

impl Default for RevisionSettings {
    fn default() -> Self {
        Self {
            colors: RevisionLevel::ALL.map(RevisionLevel::color),
            inspector_notes: true,
        }
    }
}

impl RevisionSettings {
    pub fn color(self, level: RevisionLevel) -> TextColor {
        self.colors[level as usize]
    }

    pub fn can_remove_current(
        self,
        active: Option<RevisionLevel>,
        selection: Option<&Range<usize>>,
        spans: &[FormatSpan],
    ) -> bool {
        active.is_some_and(|level| {
            selection.is_none_or(|range| {
                let mut cursor = range.start;
                for span in spans {
                    if span.range.contains(&cursor)
                        && span.format.foreground == Some(self.color(level))
                    {
                        cursor = span.range.end;
                    }
                }
                cursor >= range.end
            })
        })
    }

    pub fn removal(self, level: Option<RevisionLevel>) -> FormatChange {
        FormatChange::RemoveRevision(level, self)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CharacterFormat {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    #[serde(skip_serializing_if = "is_baseline")]
    pub superscript: i8,
    #[serde(skip)]
    pub small_caps: bool,
    pub foreground: Option<TextColor>,
    pub highlight: Option<TextColor>,
    #[serde(skip_serializing_if = "WritingDirection::is_natural")]
    pub writing_direction: WritingDirection,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub named_style: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph_named_style: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading_level: Option<u32>,
}

fn is_baseline(level: &i8) -> bool {
    *level == 0
}

impl CharacterFormat {
    pub fn paragraph_style_identity(self) -> Option<Uuid> {
        self.paragraph_named_style.or(self.named_style)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FormatChange {
    Bold(bool),
    Italic(bool),
    Underline(bool),
    Strikethrough(bool),
    Superscript(i8),
    Foreground(Option<TextColor>),
    RemoveRevision(Option<RevisionLevel>, RevisionSettings),
    Highlight(Option<TextColor>),
    NamedCharacter(Uuid),
    NamedParagraph(Uuid),
    HeadingLevel(u32),
    ApplyNamedStyle {
        id: Uuid,
        format: CharacterFormat,
        paragraph: bool,
    },
    Set(CharacterFormat),
    Clear,
}

impl FormatChange {
    fn apply(self, format: &mut CharacterFormat) {
        match self {
            Self::Bold(value) => format.bold = value,
            Self::Italic(value) => format.italic = value,
            Self::Underline(value) => format.underline = value,
            Self::Strikethrough(value) => format.strikethrough = value,
            Self::Superscript(level) => format.superscript = level,
            Self::Foreground(value) => format.foreground = value,
            Self::RemoveRevision(level, settings) => {
                if format.foreground.is_some_and(|color| {
                    level.map_or_else(
                        || settings.colors.contains(&color),
                        |level| color == settings.color(level),
                    )
                }) {
                    format.foreground = None;
                }
            }
            Self::Highlight(value) => format.highlight = value,
            Self::NamedCharacter(id) => format.named_style = Some(id),
            Self::NamedParagraph(id) => format.paragraph_named_style = Some(id),
            Self::HeadingLevel(level) => format.heading_level = Some(level),
            Self::ApplyNamedStyle {
                id,
                format: mut style,
                paragraph,
            } => {
                style.heading_level = format.heading_level;
                if paragraph && format.named_style.is_some() {
                    format.paragraph_named_style = Some(id);
                    return;
                }
                if paragraph {
                    style.paragraph_named_style = Some(id);
                } else {
                    style.paragraph_named_style = format.paragraph_named_style;
                    style.named_style = Some(id);
                }
                *format = style;
            }
            Self::Set(value) => *format = value,
            Self::Clear => {
                *format = CharacterFormat {
                    heading_level: format.heading_level,
                    ..CharacterFormat::default()
                };
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FormatSpan<T = CharacterFormat> {
    pub range: Range<usize>,
    pub format: T,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct FontFormat {
    pub family: String,
    pub half_points: u16,
}

pub type FontSpan = FormatSpan<FontFormat>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Comment,
    Footnote,
    InlineFootnote,
    InlineAnnotation,
}

impl AnnotationKind {
    pub fn is_inline(self) -> bool {
        matches!(self, Self::InlineFootnote | Self::InlineAnnotation)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommentDetails {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub emphasis: Vec<FormatSpan>,
}

/// A linked note whose anchor has been resolved within one manuscript.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LinkedNote {
    pub range: Range<usize>,
    pub kind: AnnotationKind,
    pub body: String,
    pub color: Option<TextColor>,
    pub author: Option<String>,
    pub emphasis: Vec<FormatSpan>,
    pub body_links: Vec<TextLink>,
    pub footnote_number: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredAnnotation")]
pub struct Annotation {
    pub id: Uuid,
    pub range: Range<usize>,
    pub kind: AnnotationKind,
    pub body: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    body_links: Vec<TextLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<TextColor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_details: Option<CommentDetails>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footnote_number: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub body_missing: bool,
}

impl Annotation {
    fn is_linked_note(&self) -> bool {
        matches!(
            self.kind,
            AnnotationKind::Comment | AnnotationKind::Footnote
        )
    }

    fn same_imported_value(&self, other: &Self) -> bool {
        self.range == other.range
            && self.kind == other.kind
            && self.body == other.body
            && self.body_links == other.body_links
            && self.color == other.color
            && self.comment_details == other.comment_details
            && self.footnote_number == other.footnote_number
            && self.body_missing == other.body_missing
    }
}

#[derive(Deserialize)]
struct StoredAnnotation {
    id: Uuid,
    range: Range<usize>,
    kind: AnnotationKind,
    body: Option<String>,
    #[serde(default)]
    body_links: Vec<TextLink>,
    color: Option<TextColor>,
    comment_details: Option<CommentDetails>,
    footnote_number: Option<u32>,
    #[serde(default)]
    body_missing: bool,
}

impl From<StoredAnnotation> for Annotation {
    fn from(note: StoredAnnotation) -> Self {
        let mut annotation = Self {
            id: note.id,
            range: note.range,
            kind: note.kind,
            body_missing: note.body_missing || note.body.is_none(),
            body: note.body.unwrap_or_default(),
            body_links: note.body_links,
            color: note.color,
            comment_details: note.comment_details,
            footnote_number: note.footnote_number,
        };
        annotation.validate_body_links();
        annotation
    }
}

impl Annotation {
    pub fn body_links(&self) -> &[TextLink] {
        &self.body_links
    }

    pub fn body_link_address<'a>(&self, link: &'a TextLink) -> Option<&'a str> {
        let ReferenceTarget::External(address) = &link.target else {
            return None;
        };
        Self::valid_body_link(self.kind, &self.body, link).then_some(address.as_str())
    }

    fn valid_body_link(kind: AnnotationKind, body: &str, link: &TextLink) -> bool {
        !kind.is_inline()
            && !link.proof_reference
            && valid_range(body, &link.range)
            && matches!(link.target, ReferenceTarget::External(_))
            && link.target.validate().is_ok()
    }

    fn validate_body_links(&mut self) {
        self.body_links
            .retain(|link| Self::valid_body_link(self.kind, &self.body, link));
        TextLink::validate_ranges(&mut self.body_links, &self.body);
    }

    pub fn set_body_link(
        &mut self,
        range: Range<usize>,
        address: String,
    ) -> Result<bool, crate::organization::OrganizationError> {
        let target = ReferenceTarget::External(address);
        target.validate()?;
        Ok(
            !self.kind.is_inline()
                && TextLink::set(&mut self.body_links, &self.body, range, target),
        )
    }

    pub fn remove_body_link(&mut self, range: &Range<usize>) -> bool {
        TextLink::remove(&mut self.body_links, range)
    }

    pub fn set_body(&mut self, body: String) {
        self.update_body(body, None, None);
    }

    pub fn update_body(
        &mut self,
        body: String,
        selection: Option<Range<usize>>,
        caret: Option<usize>,
    ) {
        let mut rich = RichText {
            spans: self
                .comment_details
                .as_mut()
                .map(|details| std::mem::take(&mut details.emphasis))
                .unwrap_or_default(),
            links: std::mem::take(&mut self.body_links),
            ..RichText::default()
        };
        rich.reconcile_cell_input(&self.body, &body, selection, caret);
        if let Some(details) = &mut self.comment_details {
            details.emphasis = rich.spans;
        }
        self.body_links = rich.links;
        self.body = body;
        self.body_missing = false;
        self.validate_body_links();
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct InlineMark {
    pub range: Range<usize>,
    pub kind: AnnotationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<TextColor>,
}

pub const MAX_IMAGE_BYTES: usize = 25 * 1024 * 1024;
pub const IMAGE_MARKER: char = '\u{fffc}';
const IMAGE_SIZE_ERROR: &str = "Image exceeds the 25 MB limit.";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct InlineImage {
    pub id: Uuid,
    pub anchor: usize,
    pub name: String,
    pub source: ImageSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equation: Option<Equation>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Equation {
    /// Editable payload returned by the equation editor.
    pub source: Arc<str>,
    pub mathml: Option<Arc<str>>,
    pub display: bool,
}

impl Equation {
    /// Imported PDFs can retain opaque source inside the PDF without a text editor round trip.
    pub fn has_editable_source(&self) -> bool {
        !self.source.trim().is_empty()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageSource {
    Embedded(Arc<str>),
    Linked(PathBuf),
    Binder(BinderImageSource),
    BinderUnavailable(BinderImageSource),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BinderImageSource {
    pub item_id: Uuid,
    pub original_filename: String,
    pub width: u32,
    pub height: u32,
}

impl InlineImage {
    pub fn read_bytes(&self) -> std::io::Result<Vec<u8>> {
        let bytes = match &self.source {
            ImageSource::Embedded(data) if data.len() <= MAX_IMAGE_BYTES.div_ceil(3) * 4 => {
                STANDARD
                    .decode(data.as_bytes())
                    .map_err(std::io::Error::other)?
            }
            ImageSource::Embedded(_) => return Err(image_too_large()),
            ImageSource::Linked(path) => return read_image_file(path),
            ImageSource::Binder(_) | ImageSource::BinderUnavailable(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "Binder image needs its project.",
                ));
            }
        };
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(image_too_large());
        }
        Ok(bytes)
    }

    /// Returns raster bytes for display or image-only output, preserving the stored PDF.
    pub fn read_display_bytes(&self) -> io::Result<Vec<u8>> {
        let bytes = self.read_bytes()?;
        if bytes.starts_with(b"%PDF-") {
            crate::project::raster_pdf(&bytes)
        } else {
            Ok(bytes)
        }
    }

    pub fn is_anchored_in(&self, text: &str) -> bool {
        text.get(self.anchor..)
            .is_some_and(|suffix| suffix.starts_with(IMAGE_MARKER))
    }
}

pub fn read_image_file(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    if !path.is_file() {
        return Err(std::io::Error::other("Image file is unavailable."));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(image_too_large());
    }
    Ok(bytes)
}

pub fn validate_image_data(bytes: &[u8]) -> io::Result<(image::ImageFormat, u32, u32)> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            IMAGE_SIZE_ERROR,
        ));
    }
    let mut reader = image::ImageReader::new(io::Cursor::new(bytes)).with_guessed_format()?;
    let Some(format @ (image::ImageFormat::Png | image::ImageFormat::Jpeg)) = reader.format()
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Images must be PNG or JPEG.",
        ));
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok((format, image.width(), image.height()))
}

fn image_too_large() -> std::io::Error {
    io::Error::other(IMAGE_SIZE_ERROR)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TextLink {
    pub range: Range<usize>,
    pub target: ReferenceTarget,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub proof_reference: bool,
}

impl TextLink {
    pub(crate) fn remap_imported_items(
        links: &mut Vec<Self>,
        ids: &std::collections::BTreeMap<Uuid, Uuid>,
    ) {
        links.retain_mut(|link| {
            let ReferenceTarget::Item(target) = &mut link.target else {
                return true;
            };
            let Some(&copied) = ids.get(target) else {
                return false;
            };
            *target = copied;
            true
        });
    }

    pub fn validate_target(
        text: &str,
        range: &Range<usize>,
        target: &ReferenceTarget,
    ) -> Result<(), crate::organization::OrganizationError> {
        if let ReferenceTarget::External(address) = target
            && text
                .get(range.clone())
                .is_some_and(|label| crate::compile::allows_file_include_link(label, address))
        {
            return Ok(());
        }
        target.validate()
    }

    pub(crate) fn set(
        links: &mut Vec<Self>,
        text: &str,
        range: Range<usize>,
        target: ReferenceTarget,
    ) -> bool {
        Self::set_link(
            links,
            text,
            Self {
                range,
                target,
                proof_reference: false,
            },
        )
    }

    fn set_link(links: &mut Vec<Self>, text: &str, link: Self) -> bool {
        if !valid_range(text, &link.range)
            || Self::validate_target(text, &link.range, &link.target).is_err()
            || links.contains(&link)
        {
            return false;
        }
        links.retain(|existing| !ranges_overlap(&existing.range, &link.range));
        links.push(link);
        links.sort_by_key(|link| link.range.start);
        true
    }

    pub(crate) fn remove(links: &mut Vec<Self>, range: &Range<usize>) -> bool {
        let before = links.len();
        links.retain(|link| &link.range != range);
        links.len() != before
    }

    pub(crate) fn validate_ranges(links: &mut Vec<Self>, text: &str) {
        links.sort_by_key(|link| link.range.start);
        let mut previous_end = 0;
        links.retain(|link| {
            if link.range.start < previous_end
                || !valid_range(text, &link.range)
                || Self::validate_target(text, &link.range, &link.target).is_err()
            {
                return false;
            }
            previous_end = link.range.end;
            true
        });
    }

    pub(crate) fn reconcile(
        links: &mut Vec<Self>,
        old_text: &str,
        new_text: &str,
        selection: Option<Range<usize>>,
    ) {
        if links.is_empty() || old_text == new_text {
            return;
        }
        Self::validate_ranges(links, old_text);
        let (start, removed_end, inserted_end) = exact_replacement(old_text, new_text, selection)
            .map_or_else(
                || inferred_replacement(old_text, new_text),
                |(removed, inserted, _)| (removed.start, removed.end, inserted.end),
            );
        links.retain_mut(|link| {
            // A fully removed label cannot transfer its link to replacement text.
            (link.range.start < start || link.range.end > removed_end)
                && adjust_range(&mut link.range, start, removed_end, inserted_end)
        });
        Self::validate_ranges(links, new_text);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Bullet,
    Numbered(usize),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ListDefinition {
    pub id: Uuid,
    pub start: usize,
    pub style: ListMarkerStyle,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListMarkerStyle {
    Bullet(String),
    Decimal { prefix: String, suffix: String },
    LowerAlpha { prefix: String, suffix: String },
    UpperAlpha { prefix: String, suffix: String },
    LowerAlphaCyclic { prefix: String, suffix: String },
    UpperAlphaCyclic { prefix: String, suffix: String },
}

impl ListMarkerStyle {
    pub fn marker(&self, number: usize) -> String {
        match self {
            Self::Bullet(bullet) => bullet.clone(),
            Self::Decimal { prefix, suffix } => format!("{prefix}{number}{suffix}"),
            Self::LowerAlphaCyclic { prefix, suffix }
            | Self::UpperAlphaCyclic { prefix, suffix } => {
                let base = if matches!(self, Self::UpperAlphaCyclic { .. }) {
                    b'A'
                } else {
                    b'a'
                };
                let letter = char::from(base + (number.saturating_sub(1) % 26) as u8);
                format!("{prefix}{letter}{suffix}")
            }
            Self::LowerAlpha { prefix, suffix } | Self::UpperAlpha { prefix, suffix } => {
                let base = if matches!(self, Self::UpperAlpha { .. }) {
                    b'A'
                } else {
                    b'a'
                };
                let mut number = number;
                let mut letters = Vec::new();
                while number > 0 {
                    number -= 1;
                    letters.push(char::from(base + (number % 26) as u8));
                    number /= 26;
                }
                let letters: String = letters.into_iter().rev().collect();
                format!("{prefix}{letters}{suffix}")
            }
        }
    }

    pub fn kind(&self, number: usize) -> ListKind {
        match self {
            Self::Bullet(_) => ListKind::Bullet,
            _ => ListKind::Numbered(number),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ListPrefix {
    pub range: Range<usize>,
    pub depth: usize,
    pub kind: ListKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<ListDefinition>,
}

impl ListPrefix {
    /// Returns the bytes before the leading tab of a framed marker.
    pub fn tab_delimited_indent(&self, prefix: &str) -> Option<usize> {
        let prefix = prefix.strip_suffix('\t')?;
        let (indent, marker) = prefix.rsplit_once('\t')?;
        (!marker.is_empty() && indent.bytes().all(|ch| matches!(ch, b' ' | b'\t')))
            .then_some(indent.len())
    }

    pub fn is_valid(&self, text: &str) -> bool {
        if self.range.start != 0 && text.as_bytes().get(self.range.start - 1) != Some(&b'\n') {
            return false;
        }
        let Some(prefix) = text.get(self.range.clone()) else {
            return false;
        };
        if self.list.is_some() {
            return !prefix.contains('\n')
                && (prefix.is_empty()
                    || self.tab_delimited_indent(prefix).is_some()
                    || prefix.ends_with(' '));
        }
        let marker = prefix.trim_start_matches([' ', '\t']);
        let indent = &prefix[..prefix.len() - marker.len()];
        let columns = indent
            .bytes()
            .map(|ch| if ch == b'\t' { 4 } else { 1 })
            .sum::<usize>();
        if self.depth != columns / 4 {
            return false;
        }
        match self.kind {
            ListKind::Bullet => matches!(marker, "• " | "* " | "- "),
            ListKind::Numbered(number) => marker.strip_suffix(". ").is_some_and(|value| {
                (!value.is_empty()
                    && value.bytes().all(|ch| ch.is_ascii_digit())
                    && value.parse::<usize>() == Ok(number))
                    || alphabetic_list_ordinal(value) == Some(number)
            }),
        }
    }
}

pub fn alphabetic_list_ordinal(marker: &str) -> Option<usize> {
    if marker.is_empty() || !marker.bytes().all(|ch| ch.is_ascii_lowercase()) {
        return None;
    }
    marker.bytes().try_fold(0_usize, |number, ch| {
        number
            .checked_mul(26)?
            .checked_add(usize::from(ch - b'a' + 1))
    })
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParagraphAlignment {
    #[default]
    Left,
    Center,
    Right,
    Justified,
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WritingDirection {
    #[default]
    Natural,
    LeftToRight,
    RightToLeft,
}

impl WritingDirection {
    fn is_natural(&self) -> bool {
        *self == Self::Natural
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabAlignment {
    Left,
    Center,
    Right,
    Decimal,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct ParagraphTabStop {
    pub position_twips: i32,
    pub alignment: TabAlignment,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub column_terminators: String,
}

impl ParagraphTabStop {
    pub fn left(position_twips: i32) -> Self {
        Self {
            position_twips,
            alignment: TabAlignment::Left,
            column_terminators: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParagraphKeep {
    Atomic,
    Splittable,
    #[default]
    #[serde(other)]
    Off,
}

impl ParagraphKeep {
    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParagraphFormat {
    pub alignment: ParagraphAlignment,
    pub left_inset_twips: i32,
    pub first_line_offset_twips: i32,
    pub space_before_twips: i32,
    pub space_after_twips: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_tab_stop_twips: Option<i32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tab_stops: Vec<ParagraphTabStop>,
    #[serde(skip_serializing_if = "is_zero_twips")]
    pub tail_indent_twips: i32,
    #[serde(skip_serializing_if = "is_zero_twips")]
    pub line_spacing_twips: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeated_tab_stop_twips: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_line_height_twips: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_line_height_twips: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maximum_line_height_twips: Option<i32>,
    #[serde(skip_serializing_if = "WritingDirection::is_natural")]
    pub writing_direction: WritingDirection,
    #[serde(skip_serializing_if = "ParagraphKeep::is_off")]
    pub keep_with_next: ParagraphKeep,
}

fn is_zero_twips(value: &i32) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ParagraphStyle {
    pub start: usize,
    pub format: ParagraphFormat,
}

pub fn paragraph_breaks(text: &str) -> impl DoubleEndedIterator<Item = Range<usize>> + '_ {
    text.match_indices(['\r', '\n'])
        .filter_map(|(start, marker)| {
            if marker == "\n" && start > 0 && text.as_bytes()[start - 1] == b'\r' {
                return None;
            }
            let end = start
                + if marker == "\r" && text.as_bytes().get(start + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
            Some(start..end)
        })
}

pub(crate) fn remap_paragraph_styles(
    styles: &mut Vec<ParagraphStyle>,
    edit: &Range<usize>,
    new_len: usize,
) {
    styles.retain_mut(|style| {
        if style.start <= edit.start {
            return true;
        }
        if style.start < edit.end {
            return false;
        }
        style.start = style.start - edit.len() + new_len;
        true
    });
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichText {
    spans: Vec<FormatSpan>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    preserved: Vec<Range<usize>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fonts: Vec<FontSpan>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    paragraph_styles: Vec<ParagraphStyle>,
    annotations: Vec<Annotation>,
    tables: Vec<Table>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    images: Vec<InlineImage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    links: Vec<TextLink>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    list_prefixes: Vec<ListPrefix>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    soft_breaks: Vec<usize>,
}

impl RichText {
    pub(crate) fn has_linked_notes(&self) -> bool {
        self.annotations.iter().any(Annotation::is_linked_note)
            || self.tables.iter().any(|table| {
                table
                    .cell_formatting
                    .iter()
                    .any(|cell| cell.rich.has_linked_notes())
            })
    }

    pub(crate) fn same_imported_formatting(left: Option<&Self>, right: Option<&Self>) -> bool {
        if left == right {
            return true;
        }
        let canonical = |rich: Option<&Self>| {
            let mut rich = rich.cloned().unwrap_or_default();
            rich.clear_import_generated_ids();
            rich
        };
        canonical(left) == canonical(right)
    }

    fn clear_import_generated_ids(&mut self) {
        for note in &mut self.annotations {
            note.id = Uuid::nil();
        }
        for image in &mut self.images {
            image.id = Uuid::nil();
        }
        for table in &mut self.tables {
            table.id = Uuid::nil();
            for cell in &mut table.cell_formatting {
                cell.rich.clear_import_generated_ids();
            }
        }
    }

    pub(crate) fn contains_imported_linked_notes(
        &self,
        text: &str,
        other: &Self,
        other_text: &str,
    ) -> bool {
        other
            .annotations
            .iter()
            .filter(|note| note.is_linked_note())
            .all(|note| {
                self.annotations.iter().any(|candidate| {
                    candidate.same_imported_value(note)
                        && text.get(candidate.range.clone()) == other_text.get(note.range.clone())
                })
            })
            && other.tables.iter().enumerate().all(|(index, table)| {
                table
                    .formatted_cells()
                    .all(|(row, column, cell_text, rich)| {
                        !rich.has_linked_notes()
                            || self.tables.get(index).is_some_and(|candidate| {
                                candidate.anchor == table.anchor
                                    && candidate.cell_formatting(row, column).is_some_and(|cell| {
                                        cell.contains_imported_linked_notes(
                                            &candidate.rows[row][column],
                                            rich,
                                            cell_text,
                                        )
                                    })
                            })
                    })
            })
    }

    pub(crate) fn from_spans(text: &str, spans: Vec<FormatSpan>) -> Self {
        let mut rich = Self {
            spans,
            ..Self::default()
        };
        rich.validate_ranges(text);
        rich
    }

    pub fn preserved_ranges(&self) -> &[Range<usize>] {
        &self.preserved
    }

    pub fn preserves_formatting_at(&self, offset: usize) -> bool {
        self.preserved.iter().any(|range| range.contains(&offset))
    }

    pub fn toggle_preserved_formatting(&mut self, text: &str, selections: &[Range<usize>]) -> bool {
        let mut changed = false;
        for range in selections {
            let preserve = !self.preserves_formatting_at(range.start);
            changed |= self.set_preserved_formatting(text, range.clone(), preserve);
        }
        changed
    }

    pub fn set_preserved_formatting(
        &mut self,
        text: &str,
        range: Range<usize>,
        preserve: bool,
    ) -> bool {
        if !valid_range(text, &range) {
            return false;
        }
        let mut updated = Vec::with_capacity(self.preserved.len() + 1);
        if preserve {
            updated.clone_from(&self.preserved);
            updated.push(range);
            normalize_preserved_ranges(&mut updated);
        } else {
            for marked in &self.preserved {
                if ranges_overlap(marked, &range) {
                    if marked.start < range.start {
                        updated.push(marked.start..range.start);
                    }
                    if marked.end > range.end {
                        updated.push(range.end..marked.end);
                    }
                } else {
                    updated.push(marked.clone());
                }
            }
        }
        let changed = updated != self.preserved;
        self.preserved = updated;
        changed
    }

    pub fn set_preserved_typing(&mut self, text: &str, mut inserted: Range<usize>, preserve: bool) {
        if preserve
            && !inserted.is_empty()
            && let Some(left) = self
                .preserved
                .iter()
                .find(|range| range.end == inserted.start)
        {
            inserted.start = left.start;
        }
        self.set_preserved_formatting(text, inserted, preserve);
    }

    pub fn convert_to_default_formatting(&mut self, text: &str) -> bool {
        self.validate_ranges(text);
        let before = self.clone();
        let mut start = 0;
        for range in before
            .preserved_ranges()
            .iter()
            .cloned()
            .chain(std::iter::once(text.len()..text.len()))
        {
            self.apply(text, start..range.start, FormatChange::Clear);
            start = range.end;
        }
        self.fonts.clear();
        for font in &before.fonts {
            for range in before.preserved_ranges() {
                let kept = range.start.max(font.range.start)..range.end.min(font.range.end);
                push_span(&mut self.fonts, kept, font.format.clone());
            }
        }
        self.paragraph_styles.retain(|style| {
            let end = text[style.start..]
                .find('\n')
                .map_or(text.len(), |offset| style.start + offset + 1);
            self.preserved
                .iter()
                .any(|mark| ranges_overlap(mark, &(style.start..end)))
        });
        *self != before
    }

    pub fn links(&self) -> &[TextLink] {
        &self.links
    }

    pub fn list_prefixes(&self) -> &[ListPrefix] {
        &self.list_prefixes
    }

    pub fn set_list_prefix(&mut self, text: &str, prefix: ListPrefix) -> bool {
        if !prefix.is_valid(text) {
            return false;
        }
        match self
            .list_prefixes
            .binary_search_by_key(&prefix.range.start, |mark| mark.range.start)
        {
            Ok(index) if self.list_prefixes[index] == prefix => return false,
            Ok(index) => self.list_prefixes[index] = prefix,
            Err(index) => self.list_prefixes.insert(index, prefix),
        }
        true
    }

    pub fn remove_list_prefix(&mut self, start: usize) -> bool {
        if let Ok(index) = self
            .list_prefixes
            .binary_search_by_key(&start, |mark| mark.range.start)
        {
            self.list_prefixes.remove(index);
            true
        } else {
            false
        }
    }

    pub fn soft_breaks(&self) -> &[usize] {
        &self.soft_breaks
    }

    pub fn paragraph_styles(&self) -> &[ParagraphStyle] {
        &self.paragraph_styles
    }

    pub fn paragraph_style_at(&self, start: usize) -> Option<ParagraphFormat> {
        self.paragraph_styles
            .binary_search_by_key(&start, |style| style.start)
            .ok()
            .map(|index| self.paragraph_styles[index].format.clone())
    }

    pub fn apply_paragraph_style(&mut self, start: usize, format: ParagraphFormat) {
        let style = ParagraphStyle { start, format };
        match self
            .paragraph_styles
            .binary_search_by_key(&start, |style| style.start)
        {
            Ok(index) => self.paragraph_styles[index] = style,
            Err(index) => self.paragraph_styles.insert(index, style),
        }
    }

    pub fn clear_paragraph_style(&mut self, start: usize) {
        if let Ok(index) = self
            .paragraph_styles
            .binary_search_by_key(&start, |style| style.start)
        {
            self.paragraph_styles.remove(index);
        }
    }

    pub fn fonts(&self) -> &[FontSpan] {
        &self.fonts
    }

    pub fn apply_font(&mut self, text: &str, range: Range<usize>, format: FontFormat) {
        if !format.family.trim().is_empty() && format.half_points != 0 {
            self.set_font(text, range, Some(format));
        }
    }

    pub fn set_font(&mut self, text: &str, range: Range<usize>, format: Option<FontFormat>) {
        if !valid_range(text, &range) {
            return;
        }
        let mut fonts = Vec::new();
        for span in self
            .fonts
            .iter()
            .take_while(|span| span.range.start < range.start)
        {
            push_span(
                &mut fonts,
                span.range.start..span.range.end.min(range.start),
                span.format.clone(),
            );
        }
        if let Some(format) = format {
            push_span(&mut fonts, range.clone(), format);
        }
        for span in self.fonts.iter().filter(|span| span.range.end > range.end) {
            push_span(
                &mut fonts,
                span.range.start.max(range.end)..span.range.end,
                span.format.clone(),
            );
        }
        self.fonts = fonts;
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn set_fonts(&mut self, text: &str, fonts: Vec<FontSpan>) {
        self.fonts = fonts;
        self.validate_fonts(text);
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn set_paragraph_styles(&mut self, styles: Vec<ParagraphStyle>) {
        self.paragraph_styles = styles;
    }

    pub fn mark_soft_break(&mut self, text: &str, offset: usize) -> bool {
        if text.as_bytes().get(offset) != Some(&b'\n') {
            return false;
        }
        let Err(index) = self.soft_breaks.binary_search(&offset) else {
            return false;
        };
        self.soft_breaks.insert(index, offset);
        self.validate_table_anchors(text);
        true
    }

    pub(crate) fn remap_item_links(
        &mut self,
        ids: &std::collections::BTreeMap<uuid::Uuid, uuid::Uuid>,
    ) {
        for link in &mut self.links {
            if let ReferenceTarget::Item(target) = &mut link.target
                && let Some(new_target) = ids.get(target)
            {
                *target = *new_target;
            }
        }
        for cell in self
            .tables
            .iter_mut()
            .flat_map(|table| &mut table.cell_formatting)
        {
            cell.rich.remap_item_links(ids);
        }
    }

    pub(crate) fn remap_imported_item_links(
        &mut self,
        ids: &std::collections::BTreeMap<Uuid, Uuid>,
    ) {
        TextLink::remap_imported_items(&mut self.links, ids);
        for cell in self
            .tables
            .iter_mut()
            .flat_map(|table| &mut table.cell_formatting)
        {
            cell.rich.remap_imported_item_links(ids);
        }
    }

    pub(crate) fn remap_named_styles(&mut self, styles: &std::collections::BTreeMap<Uuid, Uuid>) {
        let mut normalized = Vec::with_capacity(self.spans.len());
        for mut span in self.spans.drain(..) {
            span.format.named_style = span
                .format
                .named_style
                .and_then(|id| styles.get(&id).copied());
            span.format.paragraph_named_style = span
                .format
                .paragraph_named_style
                .and_then(|id| styles.get(&id).copied());
            push_span(&mut normalized, span.range, span.format);
        }
        self.spans = normalized;
    }

    pub fn set_link(&mut self, text: &str, range: Range<usize>, target: ReferenceTarget) -> bool {
        TextLink::set(&mut self.links, text, range, target)
    }

    pub(crate) fn set_proof_reference(
        &mut self,
        text: &str,
        range: Range<usize>,
        id: Uuid,
    ) -> bool {
        TextLink::set_link(
            &mut self.links,
            text,
            TextLink {
                range,
                target: ReferenceTarget::Item(id),
                proof_reference: true,
            },
        )
    }

    pub fn remove_link(&mut self, range: &Range<usize>) -> bool {
        TextLink::remove(&mut self.links, range)
    }

    pub fn spans(&self) -> &[FormatSpan] {
        &self.spans
    }

    /// Repairs malformed persisted ranges before they are used to slice plain text.
    pub fn validate_ranges(&mut self, text: &str) {
        self.validate_fonts(text);
        self.preserved.retain(|range| valid_range(text, range));
        normalize_preserved_ranges(&mut self.preserved);
        self.spans.retain(|span| valid_range(text, &span.range));
        self.spans.sort_by_key(|span| span.range.start);
        let mut normalized = Vec::with_capacity(self.spans.len());
        for span in self.spans.drain(..) {
            push_span(&mut normalized, span.range, span.format);
        }
        self.spans = normalized;
        let mut inline = Vec::new();
        self.annotations.retain_mut(|annotation| {
            if !valid_range(text, &annotation.range) {
                return false;
            }
            if annotation.kind.is_inline() {
                if inline
                    .iter()
                    .any(|other| ranges_overlap(other, &annotation.range))
                {
                    return false;
                }
                annotation.body.clear();
                inline.push(annotation.range.clone());
            }
            annotation.validate_body_links();
            true
        });
        self.images.retain(|image| image.is_anchored_in(text));
        TextLink::validate_ranges(&mut self.links, text);
        self.list_prefixes.sort_by_key(|mark| mark.range.start);
        self.list_prefixes.dedup_by_key(|mark| mark.range.start);
        self.soft_breaks.sort_unstable();
        self.soft_breaks.dedup();
        self.validate_list_ranges(text);
        self.paragraph_styles
            .retain(|style| text.is_char_boundary(style.start));
        self.paragraph_styles.sort_by_key(|style| style.start);
        self.paragraph_styles.dedup_by_key(|style| style.start);
        self.validate_table_anchors(text);
        self.validate_table_payloads();
    }

    pub(crate) fn validate_table_payloads(&mut self) {
        for table in &mut self.tables {
            table.normalize_payload();
        }
    }

    fn validate_fonts(&mut self, text: &str) {
        self.fonts.retain(|span| {
            valid_range(text, &span.range)
                && !span.format.family.trim().is_empty()
                && span.format.half_points > 0
        });
        self.fonts.sort_by_key(|span| span.range.start);
        let mut fonts = Vec::with_capacity(self.fonts.len());
        for span in self.fonts.drain(..) {
            push_span(&mut fonts, span.range, span.format);
        }
        self.fonts = fonts;
    }

    fn validate_list_ranges(&mut self, text: &str) {
        self.list_prefixes.retain(|mark| mark.is_valid(text));
        self.soft_breaks
            .retain(|&offset| text.as_bytes().get(offset) == Some(&b'\n'));
    }

    pub fn format_at(&self, byte: usize) -> CharacterFormat {
        self.spans
            .iter()
            .find(|span| span.range.contains(&byte))
            .map_or_else(CharacterFormat::default, |span| span.format)
    }

    pub fn foreground_ranges(&self, color: TextColor) -> Vec<Range<usize>> {
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for span in self
            .spans
            .iter()
            .filter(|span| span.format.foreground == Some(color))
        {
            if let Some(last) = ranges
                .last_mut()
                .filter(|last| last.end == span.range.start)
            {
                last.end = span.range.end;
            } else {
                ranges.push(span.range.clone());
            }
        }
        ranges
    }

    /// Applies one attribute to a nonempty UTF-8 byte range.
    pub fn apply(&mut self, text: &str, range: Range<usize>, change: FormatChange) -> bool {
        if !valid_range(text, &range) {
            return false;
        }
        self.validate_ranges(text);
        let mut updated = Vec::new();
        let mut cursor = range.start;
        let changed_default = {
            let mut format = CharacterFormat::default();
            change.apply(&mut format);
            format
        };

        for span in &self.spans {
            let start = span.range.start;
            let end = span.range.end;
            if end <= range.start {
                push_span(&mut updated, span.range.clone(), span.format);
                continue;
            }
            if start >= range.end {
                push_span(&mut updated, cursor..range.end, changed_default);
                cursor = range.end;
                push_span(&mut updated, span.range.clone(), span.format);
                continue;
            }
            push_span(&mut updated, start..range.start, span.format);
            push_span(&mut updated, cursor..start, changed_default);
            let mut format = span.format;
            change.apply(&mut format);
            cursor = end.min(range.end);
            push_span(&mut updated, start.max(range.start)..cursor, format);
            push_span(&mut updated, range.end..end, span.format);
        }
        push_span(&mut updated, cursor..range.end, changed_default);
        let changed = self.spans != updated;
        self.spans = updated;
        changed
    }

    pub(crate) fn rebase_style(
        &mut self,
        id: Uuid,
        previous: CharacterFormat,
        updated: CharacterFormat,
    ) -> bool {
        let mut modified = false;
        let mut normalized = Vec::with_capacity(self.spans.len());
        for mut span in self.spans.drain(..) {
            if span.format.named_style == Some(id)
                || (span.format.named_style.is_none()
                    && span.format.paragraph_named_style == Some(id))
            {
                let format = &mut span.format;
                let original = *format;
                if format.bold == previous.bold {
                    format.bold = updated.bold;
                }
                if format.italic == previous.italic {
                    format.italic = updated.italic;
                }
                if format.underline == previous.underline {
                    format.underline = updated.underline;
                }
                if format.strikethrough == previous.strikethrough {
                    format.strikethrough = updated.strikethrough;
                }
                if format.foreground == previous.foreground {
                    format.foreground = updated.foreground;
                }
                if format.highlight == previous.highlight {
                    format.highlight = updated.highlight;
                }
                modified |= original != *format;
            }
            push_span(&mut normalized, span.range, span.format);
        }
        self.spans = normalized;
        modified
    }

    /// Moves metadata across one contiguous edit inferred from unchanged prefix and suffix.
    pub fn reconcile(&mut self, old_text: &str, new_text: &str) {
        self.reconcile_inferred(old_text, new_text);
    }

    /// Moves formatting and anchors using the editor's selection and resulting caret.
    pub fn reconcile_cell_input(
        &mut self,
        old: &str,
        new: &str,
        selection: Option<Range<usize>>,
        caret: Option<usize>,
    ) {
        if old == new {
            return;
        }
        let deletion = caret.and_then(|start| {
            let removed = old.len().checked_sub(new.len())?;
            Some(start..start.checked_add(removed)?)
        });
        let range = exact_replacement(old, new, selection)
            .or_else(|| exact_replacement(old, new, deletion))
            .map(|(range, inserted, _)| (range.start, range.end, inserted.end))
            .unwrap_or_else(|| inferred_replacement(old, new));
        let (start, end, inserted_end) = range;
        self.clear_replaced_cell_anchors(&(start..end));
        self.reconcile_edit(old, start..end, &new[start..inserted_end]);
    }

    pub fn clear_replaced_cell_anchors(&mut self, range: &Range<usize>) {
        let covered =
            |anchor: &Range<usize>| range.start <= anchor.start && anchor.end <= range.end;
        self.links.retain(|link| !covered(&link.range));
        self.annotations
            .retain(|note| note.kind.is_inline() || !covered(&note.range));
    }

    /// Reconciles an editor keystroke and applies the active revision only to inserted text.
    pub fn reconcile_typing(
        &mut self,
        old_text: &str,
        new_text: &str,
        level: Option<RevisionLevel>,
        settings: RevisionSettings,
        cursor: Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        let exact_edit = exact_replacement(old_text, new_text, cursor);
        let inserted = if let Some((range, inserted, replacement)) = exact_edit {
            self.reconcile_edit(old_text, range, replacement);
            inserted
        } else {
            self.reconcile_inferred(old_text, new_text)?
        };
        if !inserted.is_empty() {
            let change = level.map_or(settings.removal(None), |level| {
                FormatChange::Foreground(Some(settings.color(level)))
            });
            self.apply(new_text, inserted.clone(), change);
        }
        Some(inserted)
    }

    fn reconcile_inferred(&mut self, old_text: &str, new_text: &str) -> Option<Range<usize>> {
        self.validate_ranges(old_text);
        if old_text == new_text {
            return None;
        }
        let (start, removed_end, inserted_end) = inferred_replacement(old_text, new_text);
        self.reconcile_bytes(
            start,
            removed_end,
            inserted_end,
            !old_text[start..removed_end].contains('\n')
                && !new_text[start..inserted_end].contains('\n'),
        );
        self.validate_list_ranges(new_text);
        self.validate_table_anchors(new_text);
        Some(start..inserted_end)
    }

    /// Moves metadata across an edit whose exact range is known, including caret insertions.
    pub fn reconcile_edit(
        &mut self,
        old_text: &str,
        range: Range<usize>,
        replacement: &str,
    ) -> bool {
        let Some(prior) = old_text.get(range.clone()) else {
            return false;
        };
        let Some(inserted_end) = range.start.checked_add(replacement.len()) else {
            return false;
        };
        self.validate_ranges(old_text);
        if prior != replacement {
            self.reconcile_bytes(
                range.start,
                range.end,
                inserted_end,
                !prior.contains('\n') && !replacement.contains('\n'),
            );
            if self.tables.iter().any(|table| table.anchor.is_some()) {
                let mut updated = old_text.to_owned();
                updated.replace_range(range.clone(), replacement);
                self.validate_table_anchors(&updated);
            }
            if inserted_end != 0
                && replacement
                    .as_bytes()
                    .last()
                    .or_else(|| old_text.as_bytes()[..range.start].last())
                    != Some(&b'\n')
            {
                // A preserved prefix at the edit boundary can become part of the preceding line.
                self.list_prefixes
                    .retain(|mark| mark.range.start != inserted_end);
            }
        }
        true
    }

    /// Reconciles removal of line breaks, keeping the next paragraph's style when the
    /// preceding empty paragraph is removed in full.
    pub fn reconcile_blank_line_deletion(&mut self, text: &str, range: Range<usize>) {
        let Some(removed) = text
            .get(range.clone())
            .filter(|removed| !removed.is_empty())
        else {
            return;
        };
        let starts_paragraph = range.start == 0
            || (text[..range.start].ends_with(['\n', '\r', '\u{2028}', '\u{2029}'])
                && !self.soft_breaks.contains(&(range.start - 1))
                && !(removed.starts_with('\n') && text[..range.start].ends_with('\r')));
        let ends_at_boundary = removed.ends_with(['\n', '\r', '\u{2028}', '\u{2029}'])
            && !(removed.ends_with('\r') && text[range.end..].starts_with('\n'));
        if starts_paragraph && ends_at_boundary {
            self.paragraph_styles
                .retain(|style| style.start != range.start);
        }
        self.reconcile_edit(text, range, "");
    }

    fn reconcile_bytes(
        &mut self,
        start: usize,
        removed_end: usize,
        inserted_end: usize,
        same_paragraph: bool,
    ) {
        remap_paragraph_styles(
            &mut self.paragraph_styles,
            &(start..removed_end),
            inserted_end - start,
        );
        self.spans = reconcile_spans(&self.spans, start, removed_end, inserted_end);
        self.fonts = reconcile_spans(&self.fonts, start, removed_end, inserted_end);
        remap_preserved_ranges(
            &mut self.preserved,
            &(start..removed_end),
            inserted_end - start,
        );
        let shifted = |position: usize| inserted_end + (position - removed_end);

        self.images.retain_mut(|image| {
            if image.anchor >= removed_end {
                image.anchor = shifted(image.anchor);
                true
            } else {
                image.anchor < start
            }
        });

        self.annotations.retain_mut(|anchor| {
            if anchor.kind.is_inline()
                && start < anchor.range.start
                && anchor.range.start < removed_end
            {
                // Only the inline note at the edit start can inherit replacement text.
                if anchor.range.end <= removed_end {
                    return false;
                }
                anchor.range.start = removed_end;
            }
            adjust_range(&mut anchor.range, start, removed_end, inserted_end)
        });
        self.links
            .retain_mut(|link| adjust_range(&mut link.range, start, removed_end, inserted_end));
        self.list_prefixes.retain_mut(|mark| {
            if mark.range.end <= start && (mark.range.start < start || same_paragraph) {
                true
            } else if mark.range.start >= removed_end {
                mark.range = shifted(mark.range.start)..shifted(mark.range.end);
                true
            } else {
                false
            }
        });
        self.soft_breaks.retain_mut(|offset| {
            if *offset >= removed_end {
                *offset = shifted(*offset);
                true
            } else {
                *offset < start
            }
        });
        for table in &mut self.tables {
            if let Some(anchor) = &mut table.anchor {
                if *anchor >= removed_end {
                    *anchor = shifted(*anchor);
                } else if *anchor >= start {
                    *anchor = start;
                }
            }
        }
    }

    pub(crate) fn remap_binder_image_sources(
        &mut self,
        ids: &std::collections::BTreeMap<Uuid, Uuid>,
        mut read_source: impl FnMut(Uuid) -> io::Result<Vec<u8>>,
    ) {
        for image in &mut self.images {
            let ImageSource::Binder(source) = &mut image.source else {
                continue;
            };
            if let Some(id) = ids.get(&source.item_id) {
                source.item_id = *id;
            } else {
                image.source = match read_source(source.item_id) {
                    Ok(bytes) => ImageSource::Embedded(STANDARD.encode(bytes).into()),
                    Err(_) => ImageSource::BinderUnavailable(source.clone()),
                };
            }
        }
    }

    pub fn images(&self) -> &[InlineImage] {
        &self.images
    }

    pub(crate) fn register_embedded_image(
        &mut self,
        text: &str,
        anchor: usize,
        name: String,
        encoded_image: String,
    ) {
        self.register_image(
            text,
            anchor,
            name,
            ImageSource::Embedded(encoded_image.into()),
        );
    }

    pub(crate) fn register_imported_pdf(
        &mut self,
        text: &str,
        anchor: usize,
        name: String,
        encoded_pdf: String,
        equation: Option<Equation>,
    ) {
        self.register_embedded_image(text, anchor, name, encoded_pdf);
        if let Some(image) = self.images.iter_mut().find(|image| image.anchor == anchor) {
            image.equation = equation;
        }
    }

    pub fn register_binder_image(
        &mut self,
        text: &str,
        anchor: usize,
        name: String,
        source: BinderImageSource,
    ) {
        self.register_image(text, anchor, name, ImageSource::Binder(source));
    }

    fn register_image(&mut self, text: &str, anchor: usize, name: String, source: ImageSource) {
        if text
            .get(anchor..)
            .is_some_and(|suffix| suffix.starts_with(IMAGE_MARKER))
            && !self.images.iter().any(|image| image.anchor == anchor)
        {
            self.images.push(InlineImage {
                id: Uuid::new_v4(),
                anchor,
                name,
                source,
                equation: None,
            });
            self.images.sort_by_key(|image| image.anchor);
        }
    }

    pub fn insert_image(
        &mut self,
        text: &mut String,
        anchor: usize,
        name: String,
        source: ImageSource,
    ) -> Option<Uuid> {
        self.insert_attachment(text, anchor, name, source, None)
    }

    pub fn insert_inline_image(
        &mut self,
        text: &mut String,
        range: Range<usize>,
        name: String,
        source: ImageSource,
    ) -> Option<Uuid> {
        let mut buffer = [0; 4];
        let marker = IMAGE_MARKER.encode_utf8(&mut buffer);
        if !self.reconcile_edit(text, range.clone(), marker) {
            return None;
        }
        if text.get(range.clone()) == Some(marker) {
            self.images.retain(|image| image.anchor != range.start);
        }
        let anchor = range.start;
        text.replace_range(range, marker);
        self.register_image(text, anchor, name, source);
        self.images
            .iter()
            .find(|image| image.anchor == anchor)
            .map(|image| image.id)
    }

    pub fn insert_equation(
        &mut self,
        text: &mut String,
        anchor: usize,
        source: ImageSource,
        equation: Equation,
    ) -> Option<Uuid> {
        if equation.source.trim().is_empty() {
            return None;
        }
        self.insert_attachment(text, anchor, "Equation".into(), source, Some(equation))
    }

    pub fn revise_equation(
        &mut self,
        text: &str,
        id: Uuid,
        source: ImageSource,
        mut equation: Equation,
    ) -> bool {
        if equation.source.trim().is_empty() {
            return false;
        }
        let Some(attachment) = self.images.iter_mut().find(|attachment| {
            attachment.id == id && attachment.is_anchored_in(text) && attachment.equation.is_some()
        }) else {
            return false;
        };
        equation.display = attachment.equation.as_ref().unwrap().display;
        attachment.source = source;
        attachment.equation = Some(equation);
        true
    }

    fn insert_attachment(
        &mut self,
        text: &mut String,
        anchor: usize,
        name: String,
        source: ImageSource,
        equation: Option<Equation>,
    ) -> Option<Uuid> {
        if !text.is_char_boundary(anchor) {
            return None;
        }
        let display = equation.as_ref().is_none_or(|equation| equation.display);
        let prefix = if display && anchor > 0 && !text[..anchor].ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let suffix = if display && anchor < text.len() && !text[anchor..].starts_with('\n') {
            "\n"
        } else {
            ""
        };
        let insertion = format!("{prefix}{IMAGE_MARKER}{suffix}");
        if !self.reconcile_edit(text, anchor..anchor, &insertion) {
            return None;
        }
        text.insert_str(anchor, &insertion);
        let id = Uuid::new_v4();
        self.images.push(InlineImage {
            id,
            anchor: anchor + prefix.len(),
            name,
            source,
            equation,
        });
        self.images.sort_by_key(|image| image.anchor);
        Some(id)
    }

    pub(crate) fn split_at(&mut self, text: &str, at: usize) -> Self {
        self.validate_ranges(text);
        let suffix_style = self.paragraph_style_at(paragraph_anchor(text, at, &self.soft_breaks));
        let tables = std::mem::take(&mut self.tables);
        let mut suffix = self.clone();
        for table in tables {
            if table.anchor.is_some_and(|anchor| anchor >= at) {
                suffix.tables.push(table);
            } else {
                self.tables.push(table);
            }
        }
        self.reconcile_edit(text, at..text.len(), "");
        self.list_prefixes.retain(|mark| mark.range.start < at);
        suffix.reconcile_edit(text, 0..at, "");
        suffix.paragraph_styles.retain(|style| style.start != 0);
        if let Some(style) = suffix_style {
            suffix.apply_paragraph_style(0, style);
        }
        for annotation in &mut suffix.annotations {
            if self
                .annotations
                .iter()
                .any(|prior| prior.id == annotation.id)
            {
                annotation.id = Uuid::new_v4();
            }
        }
        suffix
    }

    pub fn append_at(&mut self, offset: usize, mut suffix: Self) {
        self.preserved.extend(
            suffix
                .preserved
                .into_iter()
                .map(|range| offset + range.start..offset + range.end),
        );
        for span in suffix.fonts {
            push_span(
                &mut self.fonts,
                offset + span.range.start..offset + span.range.end,
                span.format,
            );
        }
        self.paragraph_styles
            .extend(
                suffix
                    .paragraph_styles
                    .into_iter()
                    .map(|style| ParagraphStyle {
                        start: offset + style.start,
                        ..style
                    }),
            );
        for span in suffix.spans {
            push_span(
                &mut self.spans,
                offset + span.range.start..offset + span.range.end,
                span.format,
            );
        }
        for mut annotation in suffix.annotations.drain(..) {
            annotation.id = Uuid::new_v4();
            annotation.range.start += offset;
            annotation.range.end += offset;
            self.annotations.push(annotation);
        }
        for mut table in suffix.tables.drain(..) {
            table.id = Uuid::new_v4();
            table.anchor = table.anchor.map(|anchor| offset + anchor);
            self.tables.push(table);
        }
        self.links
            .extend(suffix.links.into_iter().map(|link| TextLink {
                range: offset + link.range.start..offset + link.range.end,
                ..link
            }));
        self.list_prefixes
            .extend(suffix.list_prefixes.into_iter().map(|mark| ListPrefix {
                range: offset + mark.range.start..offset + mark.range.end,
                ..mark
            }));
        self.soft_breaks.extend(
            suffix
                .soft_breaks
                .into_iter()
                .map(|position| offset + position),
        );
        for mut image in suffix.images.drain(..) {
            image.id = Uuid::new_v4();
            image.anchor += offset;
            self.images.push(image);
        }
    }

    /// Copies the supported metadata for a selection without changing the original.
    pub fn clipboard_selection(&self, text: &str, range: Range<usize>) -> Option<Self> {
        let selected = text.get(range.clone()).filter(|text| !text.is_empty())?;
        let mut fragment = self.clone();
        fragment
            .tables
            .retain(|table| table.anchor.is_some_and(|anchor| range.contains(&anchor)));
        fragment.reconcile_edit(text, range.end..text.len(), "");
        fragment
            .list_prefixes
            .retain(|mark| mark.range.start < range.end);
        fragment.reconcile_edit(&text[..range.end], 0..range.start, "");
        fragment
            .paragraph_styles
            .retain(|style| style.start != selected.len() || selected.ends_with('\n'));
        let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
        fragment.paragraph_styles.retain(|style| style.start != 0);
        if let Some(style) = self.paragraph_style_at(start) {
            fragment.apply_paragraph_style(0, style);
        }
        fragment.validate_ranges(selected);
        Some(fragment)
    }

    pub fn resolve_clipboard_styles(&mut self, source: &[NamedStyle], destination: &[NamedStyle]) {
        let styles = source
            .iter()
            .filter_map(|style| {
                destination
                    .iter()
                    .find(|candidate| candidate.name == style.name && candidate.kind == style.kind)
                    .map(|candidate| (style.id, candidate.id))
            })
            .collect();
        self.remap_named_styles(&styles);
    }

    /// Reconciles a paste at a known range. Complete source paragraphs can supply geometry.
    pub fn replace_from_clipboard(
        &mut self,
        text: &mut String,
        range: Range<usize>,
        replacement: &str,
        source: Option<Self>,
        destination: ParagraphFormat,
        match_style: bool,
    ) {
        let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
        let right_start = text[..range.end].rfind('\n').map_or(0, |at| at + 1);
        let right_style = self.paragraph_style_at(right_start);
        let has_suffix = text
            .as_bytes()
            .get(range.end)
            .is_some_and(|byte| *byte != b'\n');
        let destination_tables: Vec<_> = self
            .tables
            .iter()
            .filter(|table| table.anchor == Some(start))
            .map(|table| table.id)
            .collect();
        let inserted = range.start..range.start + replacement.len();
        let sample = if range.is_empty() && range.start > start {
            range.start - 1
        } else {
            range.start
        };
        let typing = match_style.then(|| {
            let mut typing = RichText::default();
            typing.spans.push(FormatSpan {
                range: 0..replacement.len(),
                format: self.format_at(sample),
            });
            if let Some(font) = self.fonts.iter().find(|font| font.range.contains(&sample)) {
                typing.fonts.push(FormatSpan {
                    range: 0..replacement.len(),
                    format: font.format.clone(),
                });
            }
            if let Some(link) = self.links.iter().find(|link| link.range.contains(&sample)) {
                typing.links.push(TextLink {
                    range: 0..replacement.len(),
                    ..link.clone()
                });
            }
            if self.preserves_formatting_at(sample) {
                typing.preserved.push(0..replacement.len());
            }
            if let Some(annotation) = self
                .annotations
                .iter()
                .find(|note| note.kind.is_inline() && note.range.contains(&sample))
            {
                typing.annotations.push(Annotation {
                    range: 0..replacement.len(),
                    ..annotation.clone()
                });
            }
            typing
        });
        let attributed = source.is_some();
        self.reconcile_edit(text, range.clone(), replacement);
        text.replace_range(range, replacement);
        for id in &destination_tables {
            self.set_table_anchor(*id, text, start);
        }
        self.paragraph_styles.retain(|style| {
            style.start == 0 || text.as_bytes().get(style.start - 1) == Some(&b'\n')
        });
        let mut at = start;
        for line in text[start..inserted.end].split('\n') {
            let soft_break = at > start
                && (self.soft_breaks.contains(&(at - 1))
                    || source.as_ref().is_some_and(|source| {
                        at > inserted.start
                            && source.soft_breaks.contains(&(at - inserted.start - 1))
                    }));
            if !soft_break
                && self.paragraph_style_at(at).is_none()
                && (attributed || match_style || !destination.keep_with_next.is_off())
            {
                self.apply_paragraph_style(at, destination.clone());
            }
            at += line.len() + 1;
        }
        if has_suffix && inserted.end > start {
            let last = text[..inserted.end].rfind('\n').map_or(0, |at| at + 1);
            if last > start
                && !self.soft_breaks.contains(&(last - 1))
                && source.as_ref().is_none_or(|source| {
                    last <= inserted.start
                        || !source.soft_breaks.contains(&(last - inserted.start - 1))
                })
                && let Some(style) = right_style
            {
                self.apply_paragraph_style(last, style);
            }
        }
        if let Some(mut source) = source.or(typing) {
            source.validate_ranges(replacement);
            if !destination_tables.is_empty() {
                source.tables.clear();
            }
            source.paragraph_styles.retain(|style| {
                destination_tables.is_empty()
                    && (style.start != 0 || inserted.start == start)
                    && style.start < replacement.len()
                    && (style.start == 0
                        || (replacement.as_bytes()[style.start - 1] == b'\n'
                            && !source.soft_breaks.contains(&(style.start - 1))))
                    && (!has_suffix || replacement[style.start..].contains('\n'))
            });

            self.apply(text, inserted.clone(), FormatChange::Clear);
            for span in &source.spans {
                self.apply(
                    text,
                    inserted.start + span.range.start..inserted.start + span.range.end,
                    FormatChange::Set(span.format),
                );
            }
            let mut fonts = Vec::new();
            for span in &self.fonts {
                push_span(
                    &mut fonts,
                    span.range.start..span.range.end.min(inserted.start),
                    span.format.clone(),
                );
            }
            for span in source.fonts.drain(..) {
                push_span(
                    &mut fonts,
                    inserted.start + span.range.start..inserted.start + span.range.end,
                    span.format,
                );
            }
            for span in &self.fonts {
                push_span(
                    &mut fonts,
                    span.range.start.max(inserted.end)..span.range.end,
                    span.format.clone(),
                );
            }
            self.fonts = fonts;
            source.spans.clear();

            self.set_preserved_formatting(text, inserted.clone(), false);
            self.apply_pasted_inline_marks(
                text,
                inserted.clone(),
                &source.inline_marks(0..replacement.len()),
            );
            source
                .annotations
                .retain(|annotation| !annotation.kind.is_inline());

            // Retain the unedited portions of destination links alongside pasted links.
            self.links = clip_links_outside(std::mem::take(&mut self.links), &inserted);
            self.list_prefixes
                .retain(|prefix| !ranges_overlap(&prefix.range, &inserted));
            self.soft_breaks.retain(|offset| !inserted.contains(offset));
            for style in source.paragraph_styles.drain(..) {
                self.apply_paragraph_style(inserted.start + style.start, style.format);
            }
            // A pasted copy is an independent list, while a split and rejoin keeps its identity.
            let mut list_ids = std::collections::HashMap::new();
            for mark in &mut source.list_prefixes {
                if let Some(list) = &mut mark.list {
                    list.id = *list_ids.entry(list.id).or_insert_with(Uuid::new_v4);
                }
            }
            self.append_at(inserted.start, source);
        }
        self.validate_ranges(text);
    }

    pub(crate) fn linked_annotations_mut(&mut self) -> impl Iterator<Item = &mut Annotation> {
        self.annotations
            .iter_mut()
            .filter(|annotation| !annotation.kind.is_inline())
    }

    pub fn annotations(&self) -> &[Annotation] {
        &self.annotations
    }

    pub fn annotation_mut(&mut self, id: Uuid) -> Option<&mut Annotation> {
        self.annotations
            .iter_mut()
            .find(|annotation| annotation.id == id)
    }

    pub fn add_annotation(
        &mut self,
        text: &str,
        range: Range<usize>,
        kind: AnnotationKind,
        body: impl Into<String>,
    ) -> Option<Uuid> {
        if !valid_range(text, &range) {
            return None;
        }
        let body = if kind.is_inline() {
            if self.annotations.iter().any(|annotation| {
                annotation.kind.is_inline() && ranges_overlap(&annotation.range, &range)
            }) {
                return None;
            }
            String::new()
        } else {
            body.into()
        };
        let id = Uuid::new_v4();
        self.annotations.push(Annotation {
            id,
            range,
            kind,
            body,
            body_links: Vec::new(),
            color: None,
            comment_details: None,
            footnote_number: None,
            body_missing: false,
        });
        Some(id)
    }

    pub(crate) fn attach_linked_note(&mut self, text: &str, mut note: LinkedNote) -> Option<Uuid> {
        if note.kind.is_inline() || !valid_range(text, &note.range) {
            return None;
        }
        note.emphasis
            .retain(|span| valid_range(&note.body, &span.range));
        note.body_links
            .retain(|link| Annotation::valid_body_link(note.kind, &note.body, link));
        TextLink::validate_ranges(&mut note.body_links, &note.body);
        let comment_details =
            (note.author.is_some() || !note.emphasis.is_empty()).then(|| CommentDetails {
                author: note.author.unwrap_or_default(),
                emphasis: note.emphasis,
            });
        let id = Uuid::new_v4();
        self.annotations.push(Annotation {
            id,
            range: note.range,
            kind: note.kind,
            body: note.body,
            body_links: note.body_links,
            color: note.color,
            comment_details,
            footnote_number: note
                .footnote_number
                .filter(|_| note.kind == AnnotationKind::Footnote),
            body_missing: false,
        });
        Some(id)
    }

    pub(crate) fn renew_linked_note_ids(&mut self) {
        for note in self
            .annotations
            .iter_mut()
            .filter(|note| !note.kind.is_inline())
        {
            note.id = Uuid::new_v4();
        }
        for cell in self
            .tables
            .iter_mut()
            .flat_map(|table| &mut table.cell_formatting)
        {
            cell.rich.renew_linked_note_ids();
        }
    }

    pub fn toggle_inline_annotation(
        &mut self,
        text: &str,
        range: Range<usize>,
        kind: AnnotationKind,
    ) -> bool {
        if !kind.is_inline() || !valid_range(text, &range) {
            return false;
        }
        if let Some(note) = self.annotations.iter().find(|note| {
            note.kind == kind && note.range.start <= range.start && range.end <= note.range.end
        }) {
            return self.remove_annotation(note.id);
        }
        self.add_annotation(text, range, kind, "").is_some()
    }

    pub fn extend_inline_annotation(
        &mut self,
        text: &str,
        inserted: Range<usize>,
        kind: AnnotationKind,
        color: Option<TextColor>,
    ) {
        if !kind.is_inline() || !valid_range(text, &inserted) {
            return;
        }
        if self
            .annotations
            .iter()
            .any(|note| note.kind.is_inline() && ranges_overlap(&note.range, &inserted))
        {
            return;
        }
        if let Some(note) = self.annotations.iter_mut().find(|note| {
            note.kind == kind && note.color == color && note.range.end == inserted.start
        }) {
            note.range.end = inserted.end;
        } else {
            self.annotations.push(Annotation {
                id: Uuid::new_v4(),
                range: inserted,
                kind,
                body: String::new(),
                body_links: Vec::new(),
                color,
                comment_details: None,
                footnote_number: None,
                body_missing: false,
            });
        }
    }

    /// Recolors the selected parts of inline annotations, or the entire annotation at a caret.
    pub fn recolor_inline_annotations(
        &mut self,
        text: &str,
        mut selection: Range<usize>,
        color: Option<TextColor>,
    ) -> bool {
        if text.get(selection.clone()).is_none() {
            return false;
        }
        if selection.is_empty() {
            let caret = selection.start;
            let mut notes = self
                .annotations
                .iter()
                .filter(|note| note.kind == AnnotationKind::InlineAnnotation);
            let Some(note) = notes
                .clone()
                .find(|note| note.range.contains(&caret))
                .or_else(|| notes.find(|note| note.range.end == caret))
            else {
                return false;
            };
            selection = note.range.clone();
        }

        let mut changed = false;
        let mut pieces = Vec::new();
        for note in &mut self.annotations {
            if note.kind != AnnotationKind::InlineAnnotation
                || note.color == color
                || !ranges_overlap(&note.range, &selection)
            {
                continue;
            }
            changed = true;
            let start = selection.start.max(note.range.start);
            let end = selection.end.min(note.range.end);
            if end < note.range.end {
                let mut suffix = note.clone();
                suffix.id = Uuid::new_v4();
                suffix.range.start = end;
                pieces.push(suffix);
            }
            if note.range.start < start {
                let mut selected = note.clone();
                selected.id = Uuid::new_v4();
                selected.range = start..end;
                selected.color = color;
                pieces.push(selected);
                note.range.end = start;
            } else {
                note.range.end = end;
                note.color = color;
            }
        }
        self.annotations.extend(pieces);
        changed
    }

    pub fn inline_marks(&self, selection: Range<usize>) -> Vec<InlineMark> {
        if selection.is_empty() {
            return Vec::new();
        }
        let mut ranges = self
            .annotations
            .iter()
            .filter(|note| note.kind.is_inline() && ranges_overlap(&note.range, &selection))
            .map(|note| InlineMark {
                range: note.range.start.max(selection.start) - selection.start
                    ..note.range.end.min(selection.end) - selection.start,
                kind: note.kind,
                color: note.color,
            })
            .collect::<Vec<_>>();
        ranges.sort_by_key(|mark| mark.range.start);
        ranges
    }

    /// Replaces inline marks inside an already reconciled paste with the copied marks.
    pub fn apply_pasted_inline_marks(
        &mut self,
        text: &str,
        inserted: Range<usize>,
        relative: &[InlineMark],
    ) -> bool {
        let Some(pasted) = text
            .get(inserted.clone())
            .filter(|pasted| !pasted.is_empty())
        else {
            return false;
        };
        let mut relative = relative.to_vec();
        relative.sort_by_key(|mark| mark.range.start);
        if relative
            .iter()
            .any(|mark| !mark.kind.is_inline() || !valid_range(pasted, &mark.range))
            || relative
                .windows(2)
                .any(|pair| ranges_overlap(&pair[0].range, &pair[1].range))
        {
            return false;
        }

        let mut changed = !relative.is_empty();
        let mut suffixes = Vec::new();
        self.annotations.retain_mut(|note| {
            if !note.kind.is_inline() || !ranges_overlap(&note.range, &inserted) {
                return true;
            }
            changed = true;
            if note.range.start < inserted.start {
                if inserted.end < note.range.end {
                    let mut suffix = note.clone();
                    suffix.id = Uuid::new_v4();
                    suffix.range.start = inserted.end;
                    suffixes.push(suffix);
                }
                note.range.end = inserted.start;
                true
            } else {
                note.range.start = inserted.end;
                note.range.start < note.range.end
            }
        });
        self.annotations.extend(suffixes);
        self.annotations
            .extend(relative.into_iter().map(|mark| Annotation {
                id: Uuid::new_v4(),
                range: inserted.start + mark.range.start..inserted.start + mark.range.end,
                kind: mark.kind,
                body: String::new(),
                body_links: Vec::new(),
                color: mark.color,
                comment_details: None,
                footnote_number: None,
                body_missing: false,
            }));
        changed
    }

    pub fn remove_annotation(&mut self, id: Uuid) -> bool {
        let previous = self.annotations.len();
        self.annotations.retain(|annotation| annotation.id != id);
        self.annotations.len() != previous
    }

    pub fn tables(&self) -> &[Table] {
        &self.tables
    }

    pub fn table_mut(&mut self, id: Uuid) -> Option<&mut Table> {
        self.tables.iter_mut().find(|table| table.id == id)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn insert_imported_table(&mut self, text: &str, anchor: usize, mut table: Table) {
        debug_assert!(self.is_table_boundary(text, anchor));
        table.anchor = Some(anchor);
        self.tables.push(table);
    }

    pub fn insert_table(&mut self, rows: usize, columns: usize) -> Option<Uuid> {
        self.add_table(rows, columns, None)
    }

    pub fn insert_table_at(
        &mut self,
        text: &str,
        anchor: usize,
        rows: usize,
        columns: usize,
    ) -> Option<Uuid> {
        self.is_table_boundary(text, anchor)
            .then(|| self.add_table(rows, columns, Some(anchor)))
            .flatten()
    }

    fn add_table(&mut self, rows: usize, columns: usize, anchor: Option<usize>) -> Option<Uuid> {
        let mut table = Table::new(rows, columns)?;
        table.anchor = anchor;
        let id = table.id;
        self.tables.push(table);
        Some(id)
    }

    pub fn set_table_anchor(&mut self, id: Uuid, text: &str, anchor: usize) -> bool {
        if !self.is_table_boundary(text, anchor) {
            return false;
        }
        let Some(table) = self.table_mut(id) else {
            return false;
        };
        if table.anchor == Some(anchor) {
            return false;
        }
        table.anchor = Some(anchor);
        true
    }

    /// Selects the beginning of the paragraph at the caret, or the end of the document.
    pub fn table_paragraph_anchor(&self, text: &str, caret: usize) -> usize {
        paragraph_anchor(text, caret, &self.soft_breaks)
    }

    pub fn can_move_paragraph_across_table(
        &self,
        text: &str,
        selection_start: usize,
        up: bool,
    ) -> bool {
        self.paragraph_table_move(text, selection_start, up)
            .is_some()
    }

    /// Inline tables occupy no manuscript bytes, so swapping the two only changes the anchor.
    pub fn move_paragraph_across_table(
        &mut self,
        text: &str,
        selection_start: usize,
        up: bool,
    ) -> bool {
        let Some((index, destination)) = self.paragraph_table_move(text, selection_start, up)
        else {
            return false;
        };
        self.move_table_between_paragraphs(text, index, destination, up);
        true
    }

    fn move_table_between_paragraphs(
        &mut self,
        text: &str,
        index: usize,
        destination: usize,
        up: bool,
    ) {
        let mut table = self.tables.remove(index);
        table.anchor = Some(destination);
        let at_destination = |table: &Table| {
            table
                .anchor
                .is_some_and(|anchor| self.table_visual_boundary(text, anchor) == destination)
        };
        // Keep the order of adjacent tables that share a visual boundary.
        let insertion = if up {
            self.tables.iter().position(at_destination)
        } else {
            self.tables
                .iter()
                .rposition(at_destination)
                .map(|index| index + 1)
        };
        self.tables.insert(insertion.unwrap_or(index), table);
    }

    fn paragraph_table_move(
        &self,
        text: &str,
        selection_start: usize,
        up: bool,
    ) -> Option<(usize, usize)> {
        let (source, destination) = self.paragraph_table_boundaries(text, selection_start, up)?;
        self.table_index_at_boundary(text, source, up)
            .map(|index| (index, destination))
    }

    fn table_index_at_boundary(&self, text: &str, source: usize, up: bool) -> Option<usize> {
        let at_source = |table: &Table| {
            table
                .anchor
                .is_some_and(|anchor| self.table_visual_boundary(text, anchor) == source)
        };
        if up {
            self.tables.iter().rposition(at_source)
        } else {
            self.tables.iter().position(at_source)
        }
    }

    fn paragraph_table_boundaries(
        &self,
        text: &str,
        selection_start: usize,
        up: bool,
    ) -> Option<(usize, usize)> {
        let prefix = text.get(..selection_start)?;
        let suffix = text.get(selection_start..)?;
        let start = prefix
            .match_indices('\n')
            .rfind(|(offset, _)| self.soft_breaks.binary_search(offset).is_err())
            .map_or(0, |(offset, _)| offset + 1);
        let end = suffix
            .match_indices('\n')
            .map(|(offset, _)| selection_start + offset)
            .find(|offset| self.soft_breaks.binary_search(offset).is_err())
            .map_or(text.len(), |offset| offset + 1);
        (start < end).then_some(if up { (start, end) } else { (end, start) })
    }

    fn table_visual_boundary(&self, text: &str, anchor: usize) -> usize {
        if text.as_bytes().get(anchor) == Some(&b'\n')
            && self.soft_breaks.binary_search(&anchor).is_err()
            && anchor > 0
            && (text.as_bytes()[anchor - 1] != b'\n'
                || self.soft_breaks.binary_search(&(anchor - 1)).is_ok())
        {
            anchor + 1
        } else {
            anchor
        }
    }

    pub(crate) fn is_table_boundary(&self, text: &str, offset: usize) -> bool {
        is_table_boundary(text, offset, &self.soft_breaks)
    }

    fn validate_table_anchors(&mut self, text: &str) {
        for table in &mut self.tables {
            if let Some(anchor) = &mut table.anchor
                && !is_table_boundary(text, *anchor, &self.soft_breaks)
            {
                *anchor = paragraph_anchor(text, *anchor, &self.soft_breaks);
            }
        }
    }

    pub fn remove_table(&mut self, id: Uuid) -> bool {
        let previous = self.tables.len();
        self.tables.retain(|table| table.id != id);
        self.tables.len() != previous
    }
}

fn is_table_boundary(text: &str, offset: usize, soft_breaks: &[usize]) -> bool {
    let is_hard_break = |byte| {
        text.as_bytes().get(byte) == Some(&b'\n') && soft_breaks.binary_search(&byte).is_err()
    };
    offset == 0
        || offset == text.len()
        || (text.is_char_boundary(offset) && (is_hard_break(offset - 1) || is_hard_break(offset)))
}

fn paragraph_anchor(text: &str, caret: usize, soft_breaks: &[usize]) -> usize {
    let caret = caret.min(text.len());
    if caret == text.len() {
        return caret;
    }
    text.as_bytes()[..caret]
        .iter()
        .enumerate()
        .rev()
        .find(|&(offset, byte)| *byte == b'\n' && soft_breaks.binary_search(&offset).is_err())
        .map_or(0, |(offset, _)| offset + 1)
}

fn clip_links_outside(links: Vec<TextLink>, range: &Range<usize>) -> Vec<TextLink> {
    let mut outside = Vec::new();
    for link in links {
        if !ranges_overlap(&link.range, range) {
            outside.push(link);
            continue;
        }
        if link.range.start < range.start {
            outside.push(TextLink {
                range: link.range.start..range.start,
                ..link.clone()
            });
        }
        if link.range.end > range.end {
            outside.push(TextLink {
                range: range.end..link.range.end,
                ..link
            });
        }
    }
    outside
}

fn ranges_overlap(left: &Range<usize>, right: &Range<usize>) -> bool {
    left.start < right.end && right.start < left.end
}

fn valid_range(text: &str, range: &Range<usize>) -> bool {
    range.start < range.end && text.get(range.clone()).is_some()
}

pub(crate) fn exact_replacement<'a>(
    old_text: &str,
    new_text: &'a str,
    selection: Option<Range<usize>>,
) -> Option<(Range<usize>, Range<usize>, &'a str)> {
    let range = selection?;
    let previous = old_text.get(range.clone())?;
    let replacement_len = new_text
        .len()
        .checked_sub(old_text.len() - previous.len())?;
    let inserted = range.start..range.start.checked_add(replacement_len)?;
    let replacement = new_text.get(inserted.clone())?;
    (previous != replacement
        && old_text[..range.start] == new_text[..inserted.start]
        && old_text[range.end..] == new_text[inserted.end..])
        .then_some((range, inserted, replacement))
}

fn inferred_replacement(old_text: &str, new_text: &str) -> (usize, usize, usize) {
    let start = matching_bytes(old_text.chars(), new_text.chars());
    let suffix = matching_bytes(
        old_text[start..].chars().rev(),
        new_text[start..].chars().rev(),
    );
    (start, old_text.len() - suffix, new_text.len() - suffix)
}

fn normalize_preserved_ranges(ranges: &mut Vec<Range<usize>>) {
    ranges.sort_by_key(|range| range.start);
    let mut normalized: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges.drain(..) {
        if let Some(last) = normalized.last_mut().filter(|last| last.end > range.start) {
            last.end = last.end.max(range.end);
        } else {
            normalized.push(range);
        }
    }
    *ranges = normalized;
}

pub(crate) fn remap_preserved_ranges(
    ranges: &mut Vec<Range<usize>>,
    edit: &Range<usize>,
    new_len: usize,
) {
    ranges.retain_mut(|range| adjust_range(range, edit.start, edit.end, edit.start + new_len));
    normalize_preserved_ranges(ranges);
}

fn adjust_range(
    range: &mut Range<usize>,
    start: usize,
    removed_end: usize,
    inserted_end: usize,
) -> bool {
    let shifted = |position: usize| inserted_end + (position - removed_end);
    if range.end <= start {
        return true;
    }
    if range.start >= removed_end {
        *range = shifted(range.start)..shifted(range.end);
        return true;
    }
    range.start = range.start.min(start);
    range.end = if range.end > removed_end {
        shifted(range.end)
    } else {
        inserted_end
    };
    range.start < range.end
}

fn matching_bytes(left: impl Iterator<Item = char>, right: impl Iterator<Item = char>) -> usize {
    left.zip(right)
        .take_while(|(left, right)| left == right)
        .map(|(character, _)| character.len_utf8())
        .sum()
}

fn reconcile_spans<T: Clone + Default + PartialEq>(
    spans: &[FormatSpan<T>],
    start: usize,
    removed_end: usize,
    inserted_end: usize,
) -> Vec<FormatSpan<T>> {
    let sample = if start == removed_end {
        start.saturating_sub(1)
    } else {
        start
    };
    let format = spans
        .iter()
        .find(|span| span.range.contains(&sample))
        .map_or_else(T::default, |span| span.format.clone());
    let shifted = |position: usize| inserted_end + (position - removed_end);
    let mut updated = Vec::new();
    for span in spans.iter().take_while(|span| span.range.start < start) {
        push_span(
            &mut updated,
            span.range.start..span.range.end.min(start),
            span.format.clone(),
        );
    }
    push_span(&mut updated, start..inserted_end, format);
    for span in spans.iter().filter(|span| span.range.end > removed_end) {
        push_span(
            &mut updated,
            shifted(span.range.start.max(removed_end))..shifted(span.range.end),
            span.format.clone(),
        );
    }
    updated
}

fn push_span<T: Default + PartialEq>(
    target: &mut Vec<FormatSpan<T>>,
    mut range: Range<usize>,
    format: T,
) {
    if format == T::default() {
        return;
    }
    if let Some(last) = target.last_mut() {
        range.start = range.start.max(last.range.end);
        if range.start < range.end && last.range.end == range.start && last.format == format {
            last.range.end = range.end;
            return;
        }
    }
    if range.start < range.end {
        target.push(FormatSpan { range, format });
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableAlignment {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TableMerge {
    pub row: usize,
    pub column: usize,
    pub width: usize,
    #[serde(default = "default_cell_span")]
    pub height: usize,
}

fn default_cell_span() -> usize {
    1
}

impl TableMerge {
    fn origin(self) -> (usize, usize) {
        (self.row, self.column)
    }

    fn contains(self, (row, column): (usize, usize)) -> bool {
        row.checked_sub(self.row)
            .is_some_and(|offset| offset < self.height)
            && column
                .checked_sub(self.column)
                .is_some_and(|offset| offset < self.width)
    }

    fn positions(self) -> impl Iterator<Item = (usize, usize)> {
        (self.row..self.row + self.height).flat_map(move |row| {
            (self.column..self.column + self.width).map(move |column| (row, column))
        })
    }

    fn valid_in(
        self,
        rows: &[Vec<String>],
        occupied: &mut std::collections::BTreeSet<(usize, usize)>,
    ) -> bool {
        if self.height == 0
            || self.width == 0
            || (self.height == 1 && self.width == 1)
            || self
                .row
                .checked_add(self.height)
                .is_none_or(|end| end > rows.len())
            || self
                .column
                .checked_add(self.width)
                .is_none_or(|end| end > rows[0].len())
        {
            return false;
        }
        if self.positions().any(|position @ (row, column)| {
            occupied.contains(&position)
                || (position != self.origin() && !rows[row][column].is_empty())
        }) {
            return false;
        }
        occupied.extend(self.positions());
        true
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct TableCellFormatting {
    row: usize,
    column: usize,
    rich: RichText,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub id: Uuid,
    columns: usize,
    rows: Vec<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    column_alignments: Vec<TableAlignment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    horizontal_merges: Vec<TableMerge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    cell_formatting: Vec<TableCellFormatting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    column_widths_twips: Vec<u32>,
    #[serde(skip)]
    separator_rows: Vec<usize>,
}

impl Table {
    pub fn new(rows: usize, columns: usize) -> Option<Self> {
        if !valid_table_size(rows, columns) {
            return None;
        }
        Some(Self {
            id: Uuid::new_v4(),
            columns,
            rows: vec![vec![String::new(); columns]; rows],
            column_alignments: Vec::new(),
            horizontal_merges: Vec::new(),
            cell_formatting: Vec::new(),
            anchor: None,
            column_widths_twips: Vec::new(),
            separator_rows: Vec::new(),
        })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn from_imported_cells(
        rows: usize,
        columns: usize,
        cells: Vec<(TableMerge, String, RichText)>,
    ) -> Option<Self> {
        let mut table = Self::new(rows, columns)?;
        for (span, text, mut rich) in cells {
            rich.validate_ranges(&text);
            *table.rows.get_mut(span.row)?.get_mut(span.column)? = text;
            if span.width > 1 || span.height > 1 {
                table.horizontal_merges.push(span);
            }
            if rich != RichText::default() {
                table.cell_formatting.push(TableCellFormatting {
                    row: span.row,
                    column: span.column,
                    rich,
                });
            }
        }
        table.is_valid().then_some(table)
    }

    pub fn rows(&self) -> &[Vec<String>] {
        &self.rows
    }

    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn column_count(&self) -> usize {
        self.columns
    }

    pub fn column_widths_twips(&self) -> &[u32] {
        &self.column_widths_twips
    }

    /// Set column widths in twips. A zero entry uses the output's default width.
    pub fn set_column_widths_twips(&mut self, widths: Vec<u32>) {
        self.column_widths_twips = widths;
        self.column_widths_twips.truncate(self.columns);
        while self.column_widths_twips.last() == Some(&0) {
            self.column_widths_twips.pop();
        }
    }

    pub(crate) fn is_table_separator_row(&self, row: usize) -> bool {
        self.separator_rows.binary_search(&row).is_ok()
    }

    pub(crate) fn append_compile_rows(&mut self, source: &Table, separator: bool) -> bool {
        if self.columns != source.columns
            || !valid_table_size(
                self.rows.len() + source.rows.len() + usize::from(separator),
                self.columns,
            )
        {
            return false;
        }
        if separator {
            self.separator_rows.push(self.rows.len());
            self.rows.push(vec![String::new(); self.columns]);
        }
        let start = self.rows.len();
        self.rows.extend(source.rows.iter().cloned());
        self.horizontal_merges
            .extend(source.horizontal_merges.iter().map(|span| TableMerge {
                row: span.row + start,
                ..*span
            }));
        self.cell_formatting
            .extend(source.cell_formatting.iter().cloned().map(|mut cell| {
                cell.row += start;
                cell
            }));
        true
    }

    pub fn is_valid(&self) -> bool {
        if !self.has_valid_shape() {
            return false;
        }
        let mut occupied = std::collections::BTreeSet::new();
        self.horizontal_merges
            .windows(2)
            .all(|pair| pair[0].origin() < pair[1].origin())
            && self
                .horizontal_merges
                .iter()
                .all(|merge| merge.valid_in(&self.rows, &mut occupied))
    }

    fn has_valid_shape(&self) -> bool {
        valid_table_size(self.rows.len(), self.columns)
            && self.rows.iter().all(|row| row.len() == self.columns)
    }

    fn normalize_payload(&mut self) {
        if !self.has_valid_shape() {
            self.cell_formatting.clear();
            return;
        }
        self.horizontal_merges.sort_by_key(|merge| merge.origin());
        let mut occupied = std::collections::BTreeSet::new();
        self.horizontal_merges
            .retain(|merge| merge.valid_in(&self.rows, &mut occupied));
        for merge in &self.horizontal_merges {
            occupied.remove(&merge.origin());
        }

        // Keep the first record at each origin that still has formatting after validation.
        let mut seen = std::collections::BTreeSet::new();
        self.cell_formatting.retain_mut(|cell| {
            let origin = (cell.row, cell.column);
            let Some(text) = self.rows.get(cell.row).and_then(|row| row.get(cell.column)) else {
                return false;
            };
            if occupied.contains(&origin) || seen.contains(&origin) {
                return false;
            }
            cell.rich.validate_ranges(text);
            cell.rich != RichText::default() && seen.insert(origin)
        });
        self.cell_formatting
            .sort_by_key(|cell| (cell.row, cell.column));
    }

    pub fn horizontal_merges(&self) -> &[TableMerge] {
        &self.horizontal_merges
    }

    pub fn cell_span(&self, row: usize, column: usize) -> Option<TableMerge> {
        if row >= self.row_count() || column >= self.column_count() {
            return None;
        }
        Some(
            self.horizontal_merges
                .iter()
                .copied()
                .find(|merge| merge.contains((row, column)))
                .unwrap_or(TableMerge {
                    row,
                    column,
                    width: 1,
                    height: 1,
                }),
        )
    }

    /// Returns the width at a merge origin, zero for a covered cell, or one for an ordinary cell.
    pub fn horizontal_merge_width(&self, row: usize, column: usize) -> usize {
        self.cell_span(row, column).map_or(1, |span| {
            if span.origin() == (row, column) {
                span.width
            } else {
                0
            }
        })
    }

    fn selected_spans(&self, cells: &[(usize, usize)]) -> Option<Vec<TableMerge>> {
        if !self.is_valid() {
            return None;
        }
        let mut spans = cells
            .iter()
            .map(|&(row, column)| self.cell_span(row, column))
            .collect::<Option<Vec<_>>>()?;
        spans.sort_by_key(|span| span.origin());
        spans.dedup();
        Some(spans)
    }

    pub fn merge_footprint(&self, cells: &[(usize, usize)]) -> Option<TableMerge> {
        let spans = self.selected_spans(cells)?;
        if spans.len() < 2 {
            return None;
        }
        let row = spans[0].row;
        let column = spans.iter().map(|span| span.column).min()?;
        let height = spans.iter().map(|span| span.row + span.height).max()? - row;
        let width = spans.iter().map(|span| span.column + span.width).max()? - column;
        let occupied: usize = spans.iter().map(|span| span.height * span.width).sum();
        (occupied == height * width).then_some(TableMerge {
            row,
            column,
            width,
            height,
        })
    }

    pub fn merge_cells(&mut self, cells: &[(usize, usize)]) -> Option<(usize, usize)> {
        let footprint = self.merge_footprint(cells)?;
        let spans = self.selected_spans(cells)?;
        let mut text = String::new();
        let mut formatting = RichText::default();
        for (index, span) in spans.into_iter().enumerate() {
            if index > 0 {
                text.push('\n');
            }
            if let Some(rich) = self.take_cell_formatting(span.row, span.column) {
                formatting.append_at(text.len(), rich);
            }
            text.push_str(&std::mem::take(&mut self.rows[span.row][span.column]));
        }
        self.horizontal_merges
            .retain(|merge| !footprint.contains(merge.origin()));
        let index = self
            .horizontal_merges
            .partition_point(|merge| merge.origin() < footprint.origin());
        self.horizontal_merges.insert(index, footprint);
        self.set_cell(footprint.row, footprint.column, text);
        self.set_cell_formatting(footprint.row, footprint.column, formatting);
        Some(footprint.origin())
    }

    pub fn split_target(&self, cells: &[(usize, usize)]) -> Option<(usize, usize)> {
        let mut merged = self
            .selected_spans(cells)?
            .into_iter()
            .filter(|span| span.width > 1 || span.height > 1);
        let origin = merged.next()?.origin();
        merged.next().is_none().then_some(origin)
    }

    pub fn split_cells(&mut self, cells: &[(usize, usize)]) -> Option<(usize, usize)> {
        let (row, column) = self.split_target(cells)?;
        self.split_horizontal(row, column).then_some((row, column))
    }

    pub fn cell_formatting(&self, row: usize, column: usize) -> Option<&RichText> {
        self.cell_formatting
            .iter()
            .find(|cell| (cell.row, cell.column) == (row, column))
            .map(|cell| &cell.rich)
    }

    pub fn formatted_cells(&self) -> impl Iterator<Item = (usize, usize, &str, &RichText)> {
        self.cell_formatting.iter().filter_map(|cell| {
            let text = self.rows.get(cell.row)?.get(cell.column)?;
            Some((cell.row, cell.column, text.as_str(), &cell.rich))
        })
    }

    fn take_cell_formatting(&mut self, row: usize, column: usize) -> Option<RichText> {
        let index = self
            .cell_formatting
            .iter()
            .position(|cell| (cell.row, cell.column) == (row, column))?;
        Some(self.cell_formatting.remove(index).rich)
    }

    pub fn set_cell_formatting(&mut self, row: usize, column: usize, mut rich: RichText) -> bool {
        let Some(span) = self.cell_span(row, column) else {
            return false;
        };
        if span.origin() != (row, column) {
            return false;
        }
        rich.validate_ranges(&self.rows[row][column]);
        if self
            .cell_formatting(row, column)
            .cloned()
            .unwrap_or_default()
            == rich
        {
            return false;
        }
        self.take_cell_formatting(row, column);
        if rich != RichText::default() {
            let index = self
                .cell_formatting
                .partition_point(|cell| (cell.row, cell.column) < (row, column));
            self.cell_formatting
                .insert(index, TableCellFormatting { row, column, rich });
        }
        true
    }

    pub fn can_merge_horizontal(&self, row: usize, column: usize, width: usize) -> bool {
        let Some(span) = self.cell_span(row, column) else {
            return false;
        };
        if span.origin() != (row, column) || span.height != 1 || width <= span.width {
            return false;
        }
        let Some(end) = column.checked_add(width).filter(|end| *end <= self.columns) else {
            return false;
        };
        (column + span.width..end).all(|column| {
            self.cell_span(row, column)
                .is_some_and(|cell| cell.width == 1 && cell.height == 1)
                && self.rows[row][column].is_empty()
        })
    }

    /// Creates a merge or extends one from the same origin. Covered cells must be empty.
    pub fn merge_horizontal(&mut self, row: usize, column: usize, width: usize) -> bool {
        if !self.is_valid() || !self.can_merge_horizontal(row, column, width) {
            return false;
        }
        match self
            .horizontal_merges
            .binary_search_by_key(&(row, column), |merge| (merge.row, merge.column))
        {
            Ok(index) => self.horizontal_merges[index].width = width,
            Err(index) => self.horizontal_merges.insert(
                index,
                TableMerge {
                    row,
                    column,
                    width,
                    height: 1,
                },
            ),
        }
        true
    }

    pub fn split_horizontal(&mut self, row: usize, column: usize) -> bool {
        let Ok(index) = self
            .horizontal_merges
            .binary_search_by_key(&(row, column), |merge| (merge.row, merge.column))
        else {
            return false;
        };
        self.horizontal_merges.remove(index);
        true
    }

    pub fn column_alignment(&self, index: usize) -> TableAlignment {
        self.column_alignments
            .get(index)
            .copied()
            .unwrap_or_default()
    }

    pub fn set_column_alignment(&mut self, index: usize, alignment: TableAlignment) -> bool {
        if index >= self.columns || self.column_alignment(index) == alignment || !self.is_valid() {
            return false;
        }
        if index >= self.column_alignments.len() {
            self.column_alignments
                .resize(index + 1, TableAlignment::Left);
        }
        self.column_alignments[index] = alignment;
        while self.column_alignments.last() == Some(&TableAlignment::Left) {
            self.column_alignments.pop();
        }
        true
    }

    pub fn set_cell(&mut self, row: usize, column: usize, value: impl Into<String>) -> bool {
        if self.horizontal_merge_width(row, column) == 0 {
            return false;
        }
        let Some(cell) = self.rows.get_mut(row).and_then(|row| row.get_mut(column)) else {
            return false;
        };
        let value = value.into();
        if let Some(formatting) = self
            .cell_formatting
            .iter_mut()
            .find(|cell| (cell.row, cell.column) == (row, column))
        {
            formatting
                .rich
                .reconcile_cell_input(cell, &value, None, None);
        }
        *cell = value;
        true
    }

    pub fn can_insert_row(&self, index: usize) -> bool {
        index <= self.rows.len()
            && valid_table_size(self.rows.len().saturating_add(1), self.columns)
    }

    pub fn can_insert_column(&self, index: usize) -> bool {
        index <= self.columns && valid_table_size(self.rows.len(), self.columns.saturating_add(1))
    }

    pub fn can_move_row(&self, from: usize, to: usize) -> bool {
        from.abs_diff(to) == 1
            && from.max(to) < self.rows.len()
            && self.is_valid()
            && self.horizontal_merges.iter().all(|merge| {
                merge.height == 1
                    || from.max(to) < merge.row
                    || from.min(to) >= merge.row + merge.height
            })
    }

    fn remap_cell_formatting(
        &mut self,
        mut position: impl FnMut(usize, usize) -> Option<(usize, usize)>,
    ) {
        self.cell_formatting.retain_mut(|cell| {
            let Some((row, column)) = position(cell.row, cell.column) else {
                return false;
            };
            (cell.row, cell.column) = (row, column);
            true
        });
        self.cell_formatting
            .sort_by_key(|cell| (cell.row, cell.column));
    }

    pub fn move_row(&mut self, from: usize, to: usize) -> bool {
        if !self.can_move_row(from, to) {
            return false;
        }
        self.rows.swap(from, to);
        self.remap_cell_formatting(|row, column| Some((swapped_index(row, from, to), column)));
        for merge in &mut self.horizontal_merges {
            if merge.row == from {
                merge.row = to;
            } else if merge.row == to {
                merge.row = from;
            }
        }
        self.horizontal_merges
            .sort_by_key(|merge| (merge.row, merge.column));
        true
    }

    pub fn can_move_column(&self, from: usize, to: usize) -> bool {
        let first = from.min(to);
        let last = from.max(to);
        from.abs_diff(to) == 1
            && last < self.columns
            && self.is_valid()
            && self.horizontal_merges.iter().all(|merge| {
                last < merge.column
                    || first >= merge.column + merge.width
                    || (first > merge.column && last < merge.column + merge.width)
            })
    }

    pub fn move_column(&mut self, from: usize, to: usize) -> bool {
        if !self.can_move_column(from, to) {
            return false;
        }
        for row in &mut self.rows {
            row.swap(from, to);
        }
        self.remap_cell_formatting(|row, column| Some((row, swapped_index(column, from, to))));
        let first = self.column_alignment(from);
        let second = self.column_alignment(to);
        self.set_column_alignment(from, second);
        self.set_column_alignment(to, first);
        if !self.column_widths_twips.is_empty() {
            self.column_widths_twips.resize(self.columns, 0);
            self.column_widths_twips.swap(from, to);
        }
        true
    }

    pub fn insert_row(&mut self, index: usize) -> bool {
        if !self.can_insert_row(index) || !self.is_valid() {
            return false;
        }
        self.rows.insert(index, vec![String::new(); self.columns]);
        self.remap_cell_formatting(|row, column| Some((row + usize::from(row >= index), column)));
        for merge in &mut self.horizontal_merges {
            if merge.row >= index {
                merge.row += 1;
            } else if index < merge.row + merge.height {
                merge.height += 1;
            }
        }
        true
    }

    pub fn remove_row(&mut self, index: usize) -> bool {
        if index >= self.rows.len() || self.rows.len() <= 1 || !self.is_valid() {
            return false;
        }
        let promoted: Vec<_> = self
            .horizontal_merges
            .iter()
            .filter(|merge| merge.row == index && merge.height > 1)
            .map(|merge| merge.column)
            .collect();
        for &column in &promoted {
            self.rows[index + 1][column] = std::mem::take(&mut self.rows[index][column]);
        }
        self.rows.remove(index);
        self.remap_cell_formatting(|row, column| {
            (row != index || promoted.contains(&column))
                .then(|| (row - usize::from(row > index), column))
        });
        self.horizontal_merges.retain_mut(|merge| {
            if merge.row > index {
                merge.row -= 1;
            } else if index < merge.row + merge.height {
                merge.height -= 1;
            }
            merge.height > 0 && (merge.height > 1 || merge.width > 1)
        });
        self.horizontal_merges.sort_by_key(|merge| merge.origin());
        true
    }

    pub fn insert_column(&mut self, index: usize) -> bool {
        if !self.can_insert_column(index) || !self.is_valid() {
            return false;
        }
        for row in &mut self.rows {
            row.insert(index, String::new());
        }
        for merge in &mut self.horizontal_merges {
            if index <= merge.column {
                merge.column += 1;
            } else if index < merge.column + merge.width {
                merge.width += 1;
            }
        }
        self.remap_cell_formatting(|row, column| {
            Some((row, column + usize::from(column >= index)))
        });
        if index < self.column_alignments.len() {
            self.column_alignments.insert(index, TableAlignment::Left);
        }
        if index < self.column_widths_twips.len() {
            self.column_widths_twips.insert(index, 0);
        }
        self.columns += 1;
        true
    }

    pub fn remove_column(&mut self, index: usize) -> bool {
        if index >= self.columns || self.columns <= 1 || !self.is_valid() {
            return false;
        }
        let promoted: Vec<_> = self
            .horizontal_merges
            .iter()
            .filter(|merge| merge.column == index && merge.width > 1)
            .map(|merge| merge.row)
            .collect();
        self.remap_cell_formatting(|row, column| {
            (column != index || promoted.contains(&row))
                .then(|| (row, column - usize::from(column > index)))
        });
        self.horizontal_merges.retain_mut(|merge| {
            if index < merge.column {
                merge.column -= 1;
            } else if index < merge.column + merge.width {
                if index == merge.column && merge.width > 1 {
                    // Promote the origin's content into the first covered cell.
                    self.rows[merge.row].swap(index, index + 1);
                }
                merge.width -= 1;
            }
            merge.width > 0 && (merge.height > 1 || merge.width > 1)
        });
        for row in &mut self.rows {
            row.remove(index);
        }
        if index < self.column_alignments.len() {
            self.column_alignments.remove(index);
            while self.column_alignments.last() == Some(&TableAlignment::Left) {
                self.column_alignments.pop();
            }
        }
        if index < self.column_widths_twips.len() {
            self.column_widths_twips.remove(index);
        }
        self.columns -= 1;
        true
    }
}

fn swapped_index(index: usize, first: usize, second: usize) -> usize {
    if index == first {
        second
    } else if index == second {
        first
    } else {
        index
    }
}

fn valid_table_size(rows: usize, columns: usize) -> bool {
    rows > 0
        && columns > 0
        && rows
            .checked_mul(columns)
            .is_some_and(|cells| cells <= 100_000)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleKind {
    Character,
    Paragraph,
    ParagraphAndCharacter,
}

impl StyleKind {
    pub fn is_paragraph(self) -> bool {
        matches!(self, Self::Paragraph | Self::ParagraphAndCharacter)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NamedStyle {
    pub id: Uuid,
    pub name: String,
    pub kind: StyleKind,
    pub format: CharacterFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<FontFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paragraph: Option<ParagraphFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_style: Option<Uuid>,
    #[serde(
        default = "include_style_font",
        skip_serializing_if = "style_font_is_included"
    )]
    pub include_font_family: bool,
    #[serde(
        default = "include_style_font",
        skip_serializing_if = "style_font_is_included"
    )]
    pub include_font_size: bool,
}

fn include_style_font() -> bool {
    true
}

fn style_font_is_included(included: &bool) -> bool {
    *included
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Swatch {
    pub id: Uuid,
    pub name: String,
    pub color: TextColor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorRole {
    Foreground,
    Highlight,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FormattingLibrary {
    pub styles: Vec<NamedStyle>,
    pub swatches: Vec<Swatch>,
    last_foreground: Option<TextColor>,
    last_highlight: Option<TextColor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_inline_annotation_color: Option<TextColor>,
}

impl FormattingLibrary {
    pub fn save_style(
        &mut self,
        name: impl Into<String>,
        kind: StyleKind,
        format: CharacterFormat,
    ) -> Uuid {
        let id = Uuid::new_v4();
        self.styles.push(NamedStyle {
            id,
            name: name.into(),
            kind,
            format: CharacterFormat {
                named_style: None,
                paragraph_named_style: None,
                heading_level: None,
                ..format
            },
            font: None,
            paragraph: None,
            next_style: None,
            include_font_family: true,
            include_font_size: true,
        });
        id
    }

    pub fn remove_style(&mut self, id: Uuid) -> bool {
        let Some(index) = self.styles.iter().position(|style| style.id == id) else {
            return false;
        };
        self.styles.remove(index);
        for style in &mut self.styles {
            if style.next_style == Some(id) {
                style.next_style = None;
            }
        }
        true
    }

    pub fn apply_style(
        &self,
        id: Uuid,
        rich: &mut RichText,
        text: &str,
        mut range: Range<usize>,
    ) -> bool {
        let Some(style) = self.styles.iter().find(|style| style.id == id) else {
            return false;
        };
        if range.is_empty() && style.kind.is_paragraph() {
            if !text.is_char_boundary(range.start) {
                return false;
            }
            let caret = range.start;
            range.start = text[..caret].rfind('\n').map_or(0, |index| index + 1);
            range.end = text[caret..]
                .find('\n')
                .map_or(text.len(), |offset| caret + offset + 1);
        } else if !valid_range(text, &range) {
            return false;
        } else if style.kind.is_paragraph() {
            range.start = text[..range.start].rfind('\n').map_or(0, |index| index + 1);
            let (last, _) = text[..range.end]
                .char_indices()
                .next_back()
                .expect("nonempty valid range");
            range.end = text[last..]
                .find('\n')
                .map_or(text.len(), |offset| last + offset + 1);
        }
        let imported_paragraph = style.paragraph.is_some();
        let change = if imported_paragraph && style.kind == StyleKind::Paragraph {
            FormatChange::NamedParagraph(id)
        } else {
            FormatChange::ApplyNamedStyle {
                id,
                format: style.format,
                paragraph: imported_paragraph,
            }
        };
        let mut changed = rich.apply(text, range.clone(), change);
        if let Some(font) = &style.font
            && !(imported_paragraph && style.kind == StyleKind::Paragraph)
        {
            let before = rich.fonts.clone();
            let ranges = if imported_paragraph {
                let mut remaining = Vec::new();
                let mut start = range.start;
                for inline in rich
                    .spans
                    .iter()
                    .filter(|span| span.format.named_style.is_some())
                {
                    let end = inline.range.start.min(range.end);
                    if start < end {
                        remaining.push(start..end);
                    }
                    start = start.max(inline.range.end);
                    if start >= range.end {
                        break;
                    }
                }
                if start < range.end {
                    remaining.push(start..range.end);
                }
                remaining
            } else {
                vec![range.clone()]
            };
            for range in ranges {
                rich.apply_font(text, range, font.clone());
            }
            changed |= rich.fonts != before;
        }
        if let Some(paragraph) = &style.paragraph {
            for start in std::iter::once(range.start)
                .chain(paragraph_breaks(&text[range.clone()]).map(|line| range.start + line.end))
                .filter(|&start| start < range.end)
            {
                if rich.paragraph_style_at(start).as_ref() != Some(paragraph) {
                    rich.apply_paragraph_style(start, paragraph.clone());
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn update_style(
        &mut self,
        id: Uuid,
        mut format: CharacterFormat,
    ) -> Option<(CharacterFormat, CharacterFormat)> {
        format.named_style = None;
        format.paragraph_named_style = None;
        format.heading_level = None;
        let style = self.styles.iter_mut().find(|style| style.id == id)?;
        (style.format != format).then(|| (std::mem::replace(&mut style.format, format), format))
    }

    pub fn save_swatch(&mut self, name: impl Into<String>, color: TextColor) -> Uuid {
        let id = Uuid::new_v4();
        self.swatches.push(Swatch {
            id,
            name: name.into(),
            color,
        });
        id
    }

    pub fn last_color(&self, role: ColorRole) -> Option<TextColor> {
        match role {
            ColorRole::Foreground => self.last_foreground,
            ColorRole::Highlight => self.last_highlight,
        }
    }

    pub fn apply_color(
        &mut self,
        rich: &mut RichText,
        text: &str,
        range: Range<usize>,
        role: ColorRole,
        color: Option<TextColor>,
    ) -> bool {
        if !valid_range(text, &range) {
            return false;
        }
        let attribute = match role {
            ColorRole::Foreground => {
                if color.is_some() {
                    self.last_foreground = color;
                }
                FormatChange::Foreground(color)
            }
            ColorRole::Highlight => {
                if color.is_some() {
                    self.last_highlight = color;
                }
                FormatChange::Highlight(color)
            }
        };
        rich.apply(text, range, attribute)
    }
}

#[cfg(test)]
#[test]
fn revision_mode_colors_new_typing_until_same_level_is_selected_again() {
    let mut active = None;
    let first = RevisionLevel::First;
    RevisionLevel::toggle(&mut active, first);
    let mut rich = RichText::default();
    let _ = rich.reconcile_typing("α", "α😀", active, RevisionSettings::default(), None);
    assert_eq!(rich.format_at("α".len()).foreground, Some(first.color()));
    RevisionLevel::toggle(&mut active, first);
    assert_eq!(active, None);
    let _ = rich.reconcile_typing(
        "α😀",
        "α😀 clear",
        active,
        RevisionSettings::default(),
        None,
    );
    assert_eq!(rich.format_at("α😀".len()).foreground, None);
    assert_eq!(rich.format_at("α".len()).foreground, Some(first.color()));

    let ordinary = TextColor::rgb(3, 24, 101);
    rich.apply(
        "α😀 clear",
        0.."α".len(),
        FormatChange::Foreground(Some(ordinary)),
    );
    rich.apply(
        "α😀 clear",
        0.."α😀 clear".len(),
        RevisionSettings::default().removal(None),
    );
    assert_eq!(rich.format_at(0).foreground, Some(ordinary));
    assert_eq!(rich.format_at("α".len()).foreground, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_linked_note_equivalence_checks_body_link_targets() {
        let manuscript = "Anchor";
        let version = |address: &str| {
            let mut rich = RichText::default();
            let id = rich
                .add_annotation(manuscript, 0..6, AnnotationKind::Comment, "Source")
                .unwrap();
            assert!(
                rich.annotation_mut(id)
                    .unwrap()
                    .set_body_link(0..6, address.to_owned())
                    .unwrap()
            );
            rich
        };
        let desktop = version("https://example.test/desktop");
        let equal = version("https://example.test/desktop");
        let retargeted = version("https://example.test/mobile");

        assert!(desktop.contains_imported_linked_notes(manuscript, &equal, manuscript));
        assert!(!desktop.contains_imported_linked_notes(manuscript, &retargeted, manuscript));
    }

    #[test]
    fn clearing_highlight_preserves_the_foreground() {
        let text = "Alpha βeta.";
        let mut rich = RichText::default();
        let mut library = FormattingLibrary::default();
        let red = TextColor::rgb(220, 40, 50);
        let yellow = TextColor::rgb(255, 235, 30);
        assert!(library.apply_color(&mut rich, text, 0..10, ColorRole::Foreground, Some(red)));
        assert!(library.apply_color(&mut rich, text, 6..11, ColorRole::Highlight, Some(yellow)));
        assert_eq!(rich.format_at(6).foreground, Some(red));
        assert_eq!(rich.format_at(6).highlight, Some(yellow));
        assert!(library.apply_color(&mut rich, text, 6..11, ColorRole::Highlight, None));
        assert_eq!(rich.format_at(6).foreground, Some(red));
        assert_eq!(rich.format_at(6).highlight, None);
        assert_eq!(library.last_color(ColorRole::Highlight), Some(yellow));
        assert_eq!(rich.spans().len(), 1);
        assert_eq!(rich.spans()[0].range, 0..10);
    }

    #[test]
    fn adding_a_table_row_and_column_preserves_cells() {
        let mut rich = RichText::default();
        let id = rich.insert_table(2, 2).unwrap();
        let table = rich.table_mut(id).unwrap();
        assert!(table.set_cell(0, 0, "Existing text"));
        assert!(table.insert_row(1));
        assert!(table.set_cell(1, 0, "New row"));
        assert!(table.insert_column(0));
        assert_eq!(table.rows()[0][1], "Existing text");
        assert_eq!(table.rows()[1][1], "New row");
        assert!(table.remove_column(0));
        assert!(table.remove_row(2));
        let json = serde_json::to_string(&rich).unwrap();
        let reopened: RichText = serde_json::from_str(&json).unwrap();
        assert_eq!(reopened.tables()[0].rows()[1][0], "New row");
    }

    #[test]
    fn table_alignments_default_left_and_follow_column_edits() {
        let mut table: Table = serde_json::from_str(
            r#"{"id":"00000000-0000-0000-0000-000000000000","columns":3,"rows":[["a","b","c"]]}"#,
        )
        .unwrap();
        assert!(table.is_valid());
        assert_eq!(table.column_alignment(1), TableAlignment::Left);
        assert!(table.set_column_alignment(1, TableAlignment::Center));
        assert!(table.set_column_alignment(2, TableAlignment::Right));
        assert!(table.insert_column(1));
        assert_eq!(table.column_alignment(1), TableAlignment::Left);
        assert_eq!(table.column_alignment(2), TableAlignment::Center);
        assert!(table.remove_column(0));
        let reopened: Table =
            serde_json::from_str(&serde_json::to_string(&table).unwrap()).unwrap();
        assert_eq!(reopened, table);
        assert_eq!(reopened.column_alignment(0), TableAlignment::Left);
        assert_eq!(reopened.column_alignment(1), TableAlignment::Center);
        assert_eq!(reopened.column_alignment(2), TableAlignment::Right);
        table.rows[0].pop();
        assert!(!table.is_valid());
    }

    #[test]
    fn horizontal_table_merges_preserve_contents_across_edits_and_reopen() {
        let mut table = Table::new(2, 5).unwrap();
        assert!(table.set_cell(1, 1, "Origin"));
        assert!(table.set_cell(1, 3, "Keep"));
        assert!(!table.merge_horizontal(1, 1, 3));
        assert!(table.merge_horizontal(1, 1, 2));
        assert!(table.merge_horizontal(1, 3, 2));
        assert!(!table.set_cell(1, 2, "Covered"));
        assert!(!table.merge_horizontal(1, 2, 2));
        assert!(!table.merge_horizontal(1, 1, 4));
        assert!(table.insert_row(1));
        assert!(table.remove_row(0));
        assert!(table.insert_column(2));
        assert_eq!(table.horizontal_merge_width(1, 1), 3);
        assert_eq!(table.horizontal_merge_width(1, 2), 0);
        assert_eq!(table.horizontal_merge_width(1, 4), 2);
        assert!(table.remove_column(1));
        assert_eq!(table.rows()[1][1], "Origin");
        assert_eq!(table.horizontal_merge_width(1, 1), 2);

        let mut reopened: Table =
            serde_json::from_str(&serde_json::to_string(&table).unwrap()).unwrap();
        assert_eq!(reopened, table);
        assert!(reopened.is_valid());
        assert!(reopened.remove_column(1));
        assert_eq!(reopened.rows()[1][1], "Origin");
        assert_eq!(reopened.horizontal_merge_width(1, 1), 1);
        assert!(reopened.split_horizontal(1, 2));
        assert_eq!(reopened.rows()[1][2], "Keep");
        assert!(reopened.set_cell(1, 3, "Available"));
        assert!(reopened.horizontal_merges().is_empty());
    }

    #[test]
    fn invalid_table_merges_are_detected_without_discarding_cell_contents() {
        let mut table = Table::new(1, 4).unwrap();
        assert!(table.merge_horizontal(0, 0, 2));
        table.horizontal_merges.push(TableMerge {
            row: 0,
            column: 1,
            width: 3,
            height: 1,
        });
        assert!(!table.is_valid());
        table.horizontal_merges[1].column = 2;
        table.horizontal_merges[1].width = usize::MAX;
        assert!(!table.is_valid());
        table.horizontal_merges.pop();
        table.rows[0][1] = "Still here".to_owned();
        assert!(!table.is_valid());
        assert!(table.split_horizontal(0, 0));
        assert!(table.is_valid());
        assert_eq!(table.rows()[0][1], "Still here");

        table.horizontal_merges = vec![
            TableMerge {
                row: 0,
                column: 2,
                width: 2,
                height: 1,
            },
            TableMerge {
                row: 0,
                column: 0,
                width: 2,
                height: 1,
            },
        ];
        let mut rich = RichText {
            tables: vec![table],
            ..RichText::default()
        };
        rich.validate_ranges("");
        let table = &rich.tables()[0];
        assert!(table.is_valid());
        assert_eq!(table.horizontal_merge_width(0, 0), 1);
        assert_eq!(table.horizontal_merge_width(0, 2), 2);
        assert_eq!(table.rows()[0][1], "Still here");
    }

    #[test]
    fn table_anchors_follow_unicode_edits_and_persist_without_body_markers() {
        let text = "😀 First\nαβ second\ncontinued";
        let anchor = text.find('α').unwrap();
        let soft_break = text.find("\ncontinued").unwrap();
        let mut rich = RichText::default();
        assert!(rich.mark_soft_break(text, soft_break));
        assert_eq!(rich.table_paragraph_anchor(text, soft_break + 3), anchor);
        assert!(rich.insert_table_at(text, anchor + 1, 1, 1).is_none());
        assert!(rich.insert_table_at(text, soft_break + 1, 1, 1).is_none());
        let table = rich.insert_table_at(text, anchor, 1, 1).unwrap();
        let detached = rich.insert_table(1, 1).unwrap();
        rich.table_mut(table).unwrap().set_cell(0, 0, "Heading");

        let mut rich: RichText =
            serde_json::from_str(&serde_json::to_string(&rich).unwrap()).unwrap();
        assert_eq!(rich.table_mut(table).unwrap().anchor(), Some(anchor));
        assert_eq!(rich.table_mut(detached).unwrap().anchor(), None);

        let prefix = "🪶 inserted\n";
        let next = format!("{prefix}{text}");
        rich.reconcile(text, &next);
        let shifted = anchor + prefix.len();
        assert_eq!(rich.table_mut(table).unwrap().anchor(), Some(shifted));
        assert!(rich.reconcile_edit(&next, shifted - 1..shifted, ""));
        assert_eq!(rich.table_mut(table).unwrap().anchor(), Some(prefix.len()));
        assert_eq!(rich.table_mut(table).unwrap().rows()[0][0], "Heading");
        assert!(rich.set_table_anchor(table, text, 0));
        assert_eq!(rich.table_mut(table).unwrap().anchor(), Some(0));
    }

    #[test]
    fn table_anchors_split_by_boundary_and_append_without_duplicate_payloads() {
        let text = "😀 First\nα Second";
        let at = text.find('α').unwrap();
        let mut rich = RichText::default();
        let detached = rich.insert_table(1, 1).unwrap();
        let leading = rich.insert_table_at(text, 0, 1, 1).unwrap();
        let trailing = rich.insert_table_at(text, at, 1, 1).unwrap();
        rich.table_mut(trailing).unwrap().set_cell(0, 0, "Tail");

        let suffix = rich.split_at(text, at);
        assert_eq!(
            rich.tables()
                .iter()
                .map(|table| table.id)
                .collect::<Vec<_>>(),
            [detached, leading]
        );
        assert_eq!(suffix.tables().len(), 1);
        assert_eq!(suffix.tables()[0].id, trailing);
        assert_eq!(suffix.tables()[0].anchor(), Some(0));
        rich.append_at(at, suffix);
        assert_eq!(rich.tables().len(), 3);
        assert_eq!(rich.tables()[2].anchor(), Some(at));
        assert_eq!(rich.tables()[2].rows()[0][0], "Tail");

        let end = text.len();
        let eof = rich.insert_table_at(text, end, 1, 1).unwrap();
        let joined = format!("{text}\n\nOther");
        rich.validate_ranges(&joined);
        assert_eq!(rich.table_mut(eof).unwrap().anchor(), Some(end));
    }

    #[test]
    fn list_metadata_reopens_and_tracks_edits_and_item_boundaries() {
        let text = "Lead\n    b. βeta\ncontinued";
        let start = text.find("    b. ").unwrap();
        let end = text.find('β').unwrap();
        let newline = text.find("\ncontinued").unwrap();
        let mut rich = RichText::default();
        assert!(rich.set_list_prefix(
            text,
            ListPrefix {
                range: start..end,
                depth: 1,
                kind: ListKind::Numbered(2),
                list: None,
            },
        ));
        assert!(rich.mark_soft_break(text, newline));
        let mut rich: RichText =
            serde_json::from_str(&serde_json::to_string(&rich).unwrap()).unwrap();

        let mut split_inside = rich.clone();
        let suffix = split_inside.split_at(text, start + 2);
        assert!(split_inside.list_prefixes().is_empty());
        assert!(suffix.list_prefixes().is_empty());

        let suffix = rich.split_at(text, start);
        assert!(rich.list_prefixes().is_empty());
        assert_eq!(suffix.list_prefixes()[0].range, 0..end - start);
        assert_eq!(suffix.soft_breaks(), &[newline - start]);
        rich.append_at(start, suffix);
        assert_eq!(rich.list_prefixes()[0].range, start..end);
        assert_eq!(rich.soft_breaks(), &[newline]);

        let edited = format!("😀{text}");
        rich.reconcile(text, &edited);
        assert_eq!(rich.list_prefixes()[0].range, start + 4..end + 4);
        assert_eq!(rich.soft_breaks(), &[newline + 4]);
        assert!(rich.reconcile_edit(&edited, start + 3..start + 4, ""));
        assert!(rich.list_prefixes().is_empty());
        assert_eq!(rich.soft_breaks(), &[newline + 3]);
    }

    #[test]
    fn annotations_reopen_and_follow_supported_edits() {
        let mut rich = RichText::default();
        let text = "α Alpha beta.";
        let annotation = rich
            .add_annotation(text, 3..8, AnnotationKind::Comment, "Revise")
            .unwrap();
        let json = serde_json::to_string(&rich).unwrap();
        let mut reopened: RichText = serde_json::from_str(&json).unwrap();
        let anchor = &reopened.annotations()[0];
        assert_eq!(anchor.id, annotation);
        assert_eq!(&text[anchor.range.clone()], "Alpha");
        let edited = "😀 α Alpha beta.";
        reopened.reconcile(text, edited);
        let anchor = &reopened.annotations()[0];
        assert_eq!(&edited[anchor.range.clone()], "Alpha");
        assert!(reopened.reconcile_edit(edited, anchor.range.clone(), ""));
        assert!(reopened.annotations().is_empty());
    }

    #[test]
    fn inline_footnotes_use_the_manuscript_and_preserve_other_annotations() {
        let text = "aé😀b";
        let mut rich = RichText::default();
        let inline = rich
            .add_annotation(text, 1..7, AnnotationKind::InlineFootnote, "Ignored")
            .unwrap();
        assert!(rich.annotations()[0].body.is_empty());
        assert!(
            rich.add_annotation(text, 3..8, AnnotationKind::InlineFootnote, "")
                .is_none()
        );
        assert!(
            rich.add_annotation(text, 2..7, AnnotationKind::InlineFootnote, "")
                .is_none()
        );
        assert!(
            rich.add_annotation(text, 3..8, AnnotationKind::Footnote, "Linked")
                .is_some()
        );
        assert!(
            rich.add_annotation(text, 1..7, AnnotationKind::Comment, "Comment")
                .is_some()
        );

        let mut saved = serde_json::to_value(&rich).unwrap();
        assert_eq!(saved["annotations"][0]["kind"], "inline_footnote");
        saved["annotations"][0]["body"] = serde_json::json!("Stale footnote");
        let mut reopened: RichText = serde_json::from_value(saved).unwrap();
        reopened.validate_ranges(text);
        assert_eq!(reopened.annotations()[0].id, inline);
        assert!(reopened.annotations()[0].body.is_empty());
        assert!(reopened.toggle_inline_annotation(text, 3..7, AnnotationKind::InlineFootnote));
        assert_eq!(reopened.annotations().len(), 2);
        assert!(
            reopened
                .annotations()
                .iter()
                .all(|note| !note.body.is_empty())
        );
    }

    #[test]
    fn inline_footnotes_remain_disjoint_after_replacement_and_caret_typing() {
        let text = "aé😀b";
        let mut rich = RichText::default();
        assert!(rich.toggle_inline_annotation(text, 0..3, AnnotationKind::InlineFootnote));
        assert!(rich.toggle_inline_annotation(text, 3..8, AnnotationKind::InlineFootnote));
        assert!(rich.reconcile_edit(text, 1..7, "Ω"));
        assert_eq!(rich.annotations()[0].range, 0..3);
        assert_eq!(rich.annotations()[1].range, 3..4);

        let mut rich = RichText::default();
        for (old, new) in [("a", "aé"), ("aé", "aé😀")] {
            let inserted = rich
                .reconcile_typing(old, new, None, RevisionSettings::default(), None)
                .unwrap();
            rich.extend_inline_annotation(new, inserted, AnnotationKind::InlineFootnote, None);
        }
        assert_eq!(rich.annotations().len(), 1);
        assert_eq!(rich.annotations()[0].range, 1..7);
        rich.reconcile("aé😀", "aé😀b");
        assert_eq!(rich.annotations()[0].range, 1..7);

        let mut rich = RichText::default();
        let inserted = rich
            .reconcile_typing("éé", "ééé", None, RevisionSettings::default(), Some(0..0))
            .unwrap();
        rich.extend_inline_annotation("ééé", inserted, AnnotationKind::InlineFootnote, None);
        assert_eq!(rich.annotations()[0].range, 0..2);
    }

    #[test]
    fn inline_annotations_share_range_rules_with_inline_footnotes() {
        let text = "aé😀b";
        let mut rich = RichText::default();
        assert!(rich.toggle_inline_annotation(text, 1..3, AnnotationKind::InlineAnnotation));
        assert!(!rich.toggle_inline_annotation(text, 1..7, AnnotationKind::InlineFootnote));
        rich.extend_inline_annotation(text, 3..7, AnnotationKind::InlineAnnotation, None);
        assert_eq!(rich.annotations()[0].range, 1..7);
        assert!(rich.annotations()[0].body.is_empty());
        let payload = serde_json::to_string(&rich).unwrap();
        let mut reopened: RichText = serde_json::from_str(&payload).unwrap();
        assert_eq!(reopened, rich);

        let pasting = footnote_mark(0..4);
        assert!(reopened.apply_pasted_inline_marks(text, 3..7, std::slice::from_ref(&pasting)));
        assert_eq!(reopened.annotations()[0].range, 1..3);
        assert_eq!(reopened.annotations()[1].range, 3..7);
        assert_eq!(
            reopened.annotations()[1].kind,
            AnnotationKind::InlineFootnote
        );
        assert!(reopened.toggle_inline_annotation(text, 1..3, AnnotationKind::InlineAnnotation));
        assert_eq!(reopened.annotations().len(), 1);
    }

    fn footnote_mark(range: Range<usize>) -> InlineMark {
        InlineMark {
            range,
            kind: AnnotationKind::InlineFootnote,
            color: None,
        }
    }

    fn inline_ranges(rich: &RichText, selection: Range<usize>) -> Vec<Range<usize>> {
        rich.inline_marks(selection)
            .into_iter()
            .map(|mark| mark.range)
            .collect()
    }

    #[test]
    fn inline_annotation_color_survives_subset_edits_project_storage_and_paste() {
        let text = "αé😀xβ";
        let mut source = RichText::default();
        assert!(source.toggle_inline_annotation(text, 0..9, AnnotationKind::InlineAnnotation));
        assert!(source.toggle_inline_annotation(text, 9..11, AnnotationKind::InlineFootnote));
        let blue = TextColor::rgb(0, 0, 220);
        let green = TextColor::rgb(0, 160, 0);
        assert!(source.recolor_inline_annotations(text, 0..0, Some(blue)));
        assert!(source.recolor_inline_annotations(text, 4..8, Some(green)));
        assert!(!source.recolor_inline_annotations(text, 5..8, Some(blue)));
        let stored = serde_json::to_string(&source).unwrap();
        assert_eq!(serde_json::from_str::<RichText>(&stored).unwrap(), source);

        let copied = source.inline_marks(2..11);
        assert_eq!(
            copied.iter().map(|mark| mark.color).collect::<Vec<_>>(),
            [Some(blue), Some(green), Some(blue), None]
        );
        assert_eq!(copied[3].kind, AnnotationKind::InlineFootnote);
        let mut destination = RichText::default();
        assert!(destination.apply_pasted_inline_marks(text, 2..11, &copied));
        assert_eq!(destination.inline_marks(2..11), copied);
    }

    #[test]
    fn copied_inline_footnote_ranges_clip_and_rebase_in_manuscript_order() {
        let text = "αé😀xβ";
        let mut rich = RichText::default();
        assert!(rich.toggle_inline_annotation(text, 8..11, AnnotationKind::InlineFootnote));
        assert!(rich.toggle_inline_annotation(text, 0..4, AnnotationKind::InlineFootnote));
        rich.add_annotation(text, 4..8, AnnotationKind::Footnote, "Linked")
            .unwrap();

        assert_eq!(inline_ranges(&rich, 2..9), [0..2, 6..7]);
        assert!(inline_ranges(&rich, 4..8).is_empty());
        assert!(inline_ranges(&rich, 3..3).is_empty());
    }

    #[test]
    fn pasted_inline_footnote_ranges_preserve_marks_outside_the_paste() {
        let text = "αé😀xβ";
        let mut rich = RichText::default();
        let original = rich
            .add_annotation(text, 0..11, AnnotationKind::InlineFootnote, "")
            .unwrap();
        let linked = rich
            .add_annotation(text, 2..9, AnnotationKind::Footnote, "Linked")
            .unwrap();
        rich.apply(text, 2..9, FormatChange::Bold(true));
        let unrelated = rich.clone();

        assert!(rich.apply_pasted_inline_marks(
            text,
            2..9,
            &[footnote_mark(6..7), footnote_mark(0..2)]
        ));
        assert_eq!(inline_ranges(&rich, 0..11), [0..2, 2..4, 8..9, 9..11]);
        assert_eq!(rich.annotations()[0].id, original);
        assert_eq!(rich.annotations()[1].id, linked);
        assert_eq!(rich.annotations()[1], unrelated.annotations()[1]);
        assert_eq!(rich.spans(), unrelated.spans());

        assert!(rich.apply_pasted_inline_marks(text, 2..9, &[]));
        assert_eq!(inline_ranges(&rich, 0..11), [0..2, 9..11]);
        assert!(!rich.apply_pasted_inline_marks(text, 2..9, &[]));
    }

    #[test]
    fn invalid_pasted_inline_footnote_ranges_leave_annotations_unchanged() {
        let text = "αé😀xβ";
        let mut rich = RichText::default();
        assert!(rich.toggle_inline_annotation(text, 0..11, AnnotationKind::InlineFootnote));
        let original = rich.clone();
        for (inserted, relative) in [
            (1..9, vec![0..2, 2..4]),
            (2..9, vec![0..2, 1..6]),
            (2..9, vec![0..2, 2..8]),
            (2..9, vec![0..6, 2..7]),
        ] {
            let marks = relative.into_iter().map(footnote_mark).collect::<Vec<_>>();
            assert!(!rich.apply_pasted_inline_marks(text, inserted, &marks));
            assert_eq!(rich, original);
        }
    }

    #[test]
    fn reconcile_updates_utf8_spans_and_respects_explicit_edit_location() {
        let mut rich = RichText::default();
        let old = "α β β";
        assert!(rich.apply(old, 3..5, FormatChange::Bold(true)));
        assert!(rich.apply(old, 6..8, FormatChange::Italic(true)));
        let new = "α 😀 β";
        rich.reconcile(old, new);
        assert_eq!(rich.spans()[0].range, 3..7);
        assert!(rich.spans()[0].format.bold);
        assert_eq!(rich.spans()[1].range, 8..10);
        assert!(rich.spans()[1].format.italic);
        assert!(rich.reconcile_edit(new, 0..3, ""));
        assert_eq!(rich.spans()[0].range, 0..4);
        assert_eq!(rich.spans()[1].range, 5..7);
    }

    #[test]
    fn formatting_applies_only_to_valid_selected_bytes() {
        let text = "😀xyz";
        let mut rich = RichText::default();
        assert!(!rich.apply(text, 1..4, FormatChange::Italic(true)));
        assert!(rich.apply(text, 0..7, FormatChange::Bold(true)));
        assert!(rich.apply(text, 4..6, FormatChange::Italic(true)));
        assert_eq!(
            rich.spans()
                .iter()
                .map(|span| span.range.clone())
                .collect::<Vec<_>>(),
            [0..4, 4..6, 6..7]
        );
        assert!(rich.apply(text, 4..6, FormatChange::Italic(false)));
        assert_eq!(rich.spans().len(), 1);
        assert_eq!(rich.spans()[0].range, 0..7);
    }

    #[test]
    fn styles_annotations_a01_saved_style_and_annotation_survive_reopen() {
        use crate::project::{Item, Kind, Project};

        let mut project = Project::new("Styles");
        let source = project.items[0].children[0].id;
        let style = project.formatting.save_style(
            "Emphasis",
            StyleKind::Character,
            CharacterFormat {
                bold: true,
                ..Default::default()
            },
        );
        let mut rich = RichText::default();
        let text = "α Alpha";
        let selection = 3..text.len();
        let annotation = rich
            .add_annotation(text, selection.clone(), AnnotationKind::Comment, "Revise")
            .unwrap();
        assert!(
            project
                .formatting
                .apply_style(style, &mut rich, text, selection.clone())
        );
        let mut other = Item::new("Other", Kind::Text);
        let other_id = other.id;
        other.text = "Other".into();
        let mut other_rich = RichText::default();
        assert!(
            project
                .formatting
                .apply_style(style, &mut other_rich, &other.text, 0..5)
        );
        assert!(other_rich.apply(&other.text, 0..5, FormatChange::Underline(true)));
        other.rich_text = Some(other_rich);
        project.add_relative(other, Some(source)).unwrap();
        let item = project.get_mut(source).unwrap();
        item.text = text.into();
        item.rich_text = Some(rich);

        let path =
            std::env::temp_dir().join(format!("scribbler-styles-{}.scbr", Uuid::new_v4()));
        project.write(&path).unwrap();
        let mut reopened = Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let item = reopened.get(source).unwrap();
        let rich = item.rich_text.as_ref().unwrap();
        assert_eq!(rich.annotations()[0].id, annotation);
        assert_eq!(&item.text[rich.annotations()[0].range.clone()], "Alpha");
        assert!(rich.format_at(selection.start).bold);
        assert_eq!(rich.format_at(selection.start).named_style, Some(style));

        assert!(reopened.update_style(
            style,
            CharacterFormat {
                italic: true,
                ..Default::default()
            }
        ));
        let item = reopened.get(source).unwrap();
        let rich = item.rich_text.as_ref().unwrap();
        assert_eq!(rich.annotations()[0].range, selection);
        assert!(!rich.format_at(3).bold);
        assert!(rich.format_at(3).italic);
        let other_format = reopened
            .get(other_id)
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap()
            .format_at(0);
        assert!(!other_format.bold);
        assert!(other_format.italic);
        assert!(other_format.underline);
    }

    #[test]
    fn paragraph_style_stops_before_unselected_next_paragraph() {
        let text = "a\nb\nc";
        let mut library = FormattingLibrary::default();
        let style = library.save_style(
            "Bold paragraph",
            StyleKind::Paragraph,
            CharacterFormat {
                bold: true,
                ..Default::default()
            },
        );
        let mut rich = RichText::default();
        assert!(library.apply_style(style, &mut rich, text, 2..4));
        assert!(rich.format_at(2).bold);
        assert!(rich.format_at(3).bold);
        assert!(!rich.format_at(4).bold);
        assert!(library.apply_style(style, &mut rich, text, 4..4));
        assert!(rich.format_at(4).bold);
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn text_link_reopens_after_rename_and_tracks_unicode_edits_and_split() {
        let mut project = crate::project::Project::new("Link fixture");
        let destination = project.items[0].id;
        project.items[0].title = "Renamed destination".into();
        let item = &mut project.items[0].children[0];
        item.text = "αβγ".into();
        let mut rich = RichText::default();
        let target = ReferenceTarget::Item(destination);
        assert!(rich.set_link(&item.text, 2..6, target.clone()));
        item.rich_text = Some(rich);

        let mut project: crate::project::Project =
            serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        assert_eq!(
            project.get(destination).unwrap().title,
            "Renamed destination"
        );
        let rich = project.items[0].children[0].rich_text.as_mut().unwrap();
        assert_eq!(
            rich.links(),
            &[TextLink {
                range: 2..6,
                target: target.clone(),
                proof_reference: false,
            }]
        );
        rich.reconcile("αβγ", "😀αβγ");
        assert_eq!(rich.links()[0].range, 6..10);
        let suffix = rich.split_at("😀αβγ", 8);
        assert_eq!(rich.links()[0].range, 6..8);
        assert_eq!(suffix.links()[0].range, 0..2);
        assert_eq!(suffix.links()[0].target, target);
        rich.append_at(8, suffix);
        assert_eq!(rich.links()[1].range, 8..10);
        assert_eq!(rich.links()[1].target, target);
    }

    #[test]
    fn document_split_ds_t02_uses_the_suffix_paragraph_style() {
        let text = "First\nSecond\nThird";
        let first = ParagraphFormat {
            first_line_offset_twips: 12,
            ..Default::default()
        };
        let second = ParagraphFormat {
            first_line_offset_twips: 24,
            ..Default::default()
        };
        for (split, style) in [
            (6, Some(second.clone())),
            (8, Some(second.clone())),
            (15, None),
        ] {
            let mut rich = RichText::default();
            rich.apply_paragraph_style(0, first.clone());
            rich.apply_paragraph_style(6, second.clone());
            let suffix = rich.split_at(text, split);
            assert_eq!(rich.paragraph_style_at(0), Some(first.clone()));
            assert_eq!(suffix.paragraph_style_at(0), style);
        }
    }

    #[test]
    fn splitting_and_merging_preserves_image_anchors() {
        let mut text = String::from("αβ");
        let mut leading = RichText::default();
        leading
            .insert_image(
                &mut text,
                "α".len(),
                "Photo".into(),
                ImageSource::Embedded("eA==".into()),
            )
            .unwrap();
        let at = leading.images()[0].anchor;
        let suffix = leading.split_at(&text, at);
        assert!(leading.images().is_empty());
        assert_eq!(suffix.images()[0].anchor, 0);
        assert!(suffix.images()[0].is_anchored_in(&text[at..]));
        leading.append_at(at, suffix);
        assert_eq!(leading.images()[0].anchor, at);
        assert!(leading.images()[0].is_anchored_in(&text));
    }

    #[test]
    fn image_anchor_moves_with_unicode_text_and_survives_project_reopen() {
        let mut text = String::from("αβ");
        let mut rich = RichText::default();
        let source = ImageSource::Embedded("eA==".into());
        let image = rich
            .insert_image(&mut text, "α".len(), "Photo".into(), source.clone())
            .unwrap();
        assert_eq!(text, "α\n\u{fffc}\nβ");
        let project = crate::project::Project::new("Image fixture");
        let mut project = project;
        let item = &mut project.items[0].children[0];
        item.text = text.clone();
        item.rich_text = Some(rich);
        let mut project: crate::project::Project =
            serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        let rich = project.items[0].children[0].rich_text.as_mut().unwrap();
        assert_eq!(rich.images()[0].id, image);
        assert_eq!(rich.images()[0].source, source);
        let updated = format!("😀{text}");
        rich.reconcile(&text, &updated);
        let anchor = rich.images()[0].anchor;
        assert_eq!(anchor, "😀α\n".len());
        assert!(rich.images()[0].is_anchored_in(&updated));
        assert!(rich.reconcile_edit(&updated, anchor..anchor + IMAGE_MARKER.len_utf8(), ""));
        assert!(rich.images().is_empty());
    }
}
