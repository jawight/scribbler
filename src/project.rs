use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    error::Error,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    ops::Range,
    path::{Path, PathBuf},
};
use uuid::Uuid;

use crate::{
    organization::ReferenceTarget,
    progress::{DocumentTarget, WritingProgress},
    rich_text::{FormatChange, FormatSpan, RichText, TextLink, exact_replacement},
};

mod binder_images;
mod map_transfer;
mod map_merge;
pub use map_merge::MapMergeReview;
pub use binder_images::BinderImageDocument;
pub(crate) use binder_images::raster_pdf;
mod merge;
mod save_as;
mod selected_document_merge;
mod story_documents;
mod timeline_documents;

use merge::MergeDates;

pub use save_as::SaveAsReplacement;

pub const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CrossProjectBinderTarget {
    Before(Uuid),
    Into(Uuid),
}

#[derive(Debug, Eq, PartialEq)]
pub enum CrossProjectBinderCopyError {
    InvalidTargetOrSelection,
    ResearchMediaInDraft,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Draft,
    Research,
    Timeline,
    Trash,
    Folder,
    Text,
}

impl Kind {
    pub fn is_root(self) -> bool {
        matches!(self, Self::Draft | Self::Research | Self::Timeline | Self::Trash)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentIcon {
    Star,
    Diamond,
    Circle,
    Flag,
    LandPlot,
    Users,
    NotebookText,
    Box,
    Folder,
    Map,
    ChartNoAxesGantt,
    MapPin,
    FileText,
    Image,
    FolderOpen,
    Trash,
    LineDotLeftHorizontal,
    LineDotTopVertical,
    MapPlus,
    ScrollText,
    BookSearch,
    User,
    Bookmark,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Attachment {
    pub name: String,
    pub data_base64: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResearchMediaKind {
    Image,
    Pdf,
    Audiovisual,
    WebArchive,
}

impl ResearchMediaKind {
    const ALL: [Self; 4] = [Self::Image, Self::Pdf, Self::Audiovisual, Self::WebArchive];

    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Pdf => "PDF",
            Self::Audiovisual => "Audio or Video",
            Self::WebArchive => "Web Archive",
        }
    }

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Image => &["png", "jpg", "jpeg"],
            Self::Pdf => &["pdf"],
            Self::Audiovisual => &[
                "aif", "aiff", "caf", "m4a", "m4v", "mov", "mp3", "mp4", "wav",
            ],
            Self::WebArchive => &["webarchive"],
        }
    }

    pub(crate) fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        Self::ALL.into_iter().find(|kind| {
            kind.extensions()
                .iter()
                .any(|supported| supported.eq_ignore_ascii_case(extension))
        })
    }

    /// Checks that a supported research format still matches its filename after an edit.
    pub fn valid_external_edit(path: &Path, bytes: &[u8]) -> bool {
        Self::from_path(path).is_none_or(|kind| kind.matches_content(path, bytes))
    }

    fn matches_content(self, path: &Path, bytes: &[u8]) -> bool {
        match self {
            Self::Image => {
                let format = match path.extension().and_then(|extension| extension.to_str()) {
                    Some(extension) if extension.eq_ignore_ascii_case("png") => {
                        image::ImageFormat::Png
                    }
                    _ => image::ImageFormat::Jpeg,
                };
                image::load_from_memory_with_format(bytes, format).is_ok()
            }
            Self::Pdf => bytes.starts_with(b"%PDF-"),
            Self::Audiovisual => !bytes.is_empty(),
            Self::WebArchive => crate::web_archive::Archive::parse(bytes).is_ok(),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LinkedAliasFormat {
    Pdf,
    Png,
    Wav,
    Mov,
}

impl LinkedAliasFormat {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png => "png",
            Self::Wav => "wav",
            Self::Mov => "mov",
        }
    }

    pub(crate) fn is_playback(self) -> bool {
        matches!(self, Self::Wav | Self::Mov)
    }

    pub(crate) fn validate(self, path: &Path) -> io::Result<()> {
        let format_name = self.extension().to_ascii_uppercase();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(self.extension()))
            || !path.metadata()?.is_file()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Choose a readable {format_name} file."),
            ));
        }
        let mut file = File::open(path)?;
        match self {
            Self::Pdf => {
                let mut header = [0; 5];
                file.read_exact(&mut header)?;
                if !ResearchMediaKind::Pdf.matches_content(path, &header) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "The file does not match the PDF format.",
                    ));
                }
            }
            Self::Png => {
                let mut reader =
                    image::ImageReader::with_format(BufReader::new(file), image::ImageFormat::Png);
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(8192);
                limits.max_image_height = Some(8192);
                limits.max_alloc = Some(128 * 1024 * 1024);
                reader.limits(limits);
                reader
                    .decode()
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            }
            Self::Wav => {
                let mut header = [0; 12];
                file.read_exact(&mut header)?;
                if !matches!(&header[..4], b"RIFF" | b"RF64" | b"BW64" | b"RIFX")
                    || &header[8..] != b"WAVE"
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "The file does not match the WAV format.",
                    ));
                }
            }
            Self::Mov => {
                if !quicktime_movie_header(&mut file)? {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "The file does not match the MOV format.",
                    ));
                }
            }
        }
        Ok(())
    }
}

fn quicktime_movie_header(file: &mut File) -> io::Result<bool> {
    let length = file.metadata()?.len();
    let mut offset = 0;
    // Read only top-level atom headers. Media payloads can be large and are decoded on demand.
    for _ in 0..64 {
        let remaining = length - offset;
        if remaining < 8 {
            break;
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut header = [0; 8];
        file.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header[..4].try_into().unwrap());
        let (size, header_size) = match size {
            0 => (remaining, 8),
            1 if remaining >= 16 => {
                let mut extended_size = [0; 8];
                file.read_exact(&mut extended_size)?;
                (u64::from_be_bytes(extended_size), 16)
            }
            1 => break,
            size => (u64::from(size), 8),
        };
        if size < header_size || size > remaining {
            break;
        }
        if &header[4..] == b"moov" && size > header_size {
            return Ok(true);
        }
        offset += size;
    }
    Ok(false)
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub id: Uuid,
    pub title: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rich_text: Option<crate::rich_text::RichText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<crate::scriptwriting::ScriptDocument>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ItemTimestamp {
    UnixSeconds(u64),
    UnixTime { seconds: u64, nanoseconds: u32 },
    Imported(String),
}

impl ItemTimestamp {
    fn now() -> Option<Self> {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|duration| Self::UnixTime {
                seconds: duration.as_secs(),
                nanoseconds: duration.subsec_nanos(),
            })
    }
    pub(crate) fn system_time(&self) -> Option<std::time::SystemTime> {
        use std::time::{Duration, SystemTime};

        let duration = match *self {
            Self::UnixSeconds(seconds) => Duration::from_secs(seconds),
            Self::UnixTime {
                seconds,
                nanoseconds,
            } if nanoseconds < 1_000_000_000 => Duration::new(seconds, nanoseconds),
            _ => return None,
        };
        SystemTime::UNIX_EPOCH.checked_add(duration)
    }
    pub fn unix_timestamp_nanos(&self) -> Option<i128> {
        use time::{
            OffsetDateTime, format_description::well_known::Rfc3339, macros::format_description,
        };
        match self {
            ItemTimestamp::Imported(date) => OffsetDateTime::parse(date, &Rfc3339)
                .or_else(|_| {
                    OffsetDateTime::parse(
                        date,
                        format_description!("[year]-[month]-[day] [hour]:[minute]:[second] [offset_hour sign:mandatory][offset_minute]"),
                    )
                })
                .ok()
                .map(OffsetDateTime::unix_timestamp_nanos),
            _ => self
                .system_time()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|duration| duration.as_nanos() as i128),
        }
    }
}

impl std::fmt::Display for ItemTimestamp {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Imported(date) => formatter.write_str(date),
            Self::UnixSeconds(timestamp)
            | Self::UnixTime {
                seconds: timestamp, ..
            } => formatter.write_str(&format_item_timestamp(*timestamp)),
        }
    }
}

#[cfg(target_os = "macos")]
fn format_item_timestamp(timestamp: u64) -> String {
    use objc2_foundation::{NSDate, NSDateFormatter, NSDateFormatterStyle};

    objc2::rc::autoreleasepool(|_| {
        NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(
            &NSDate::dateWithTimeIntervalSince1970(timestamp as f64),
            NSDateFormatterStyle::MediumStyle,
            NSDateFormatterStyle::MediumStyle,
        )
        .to_string()
    })
}

#[cfg(not(target_os = "macos"))]
fn format_item_timestamp(timestamp: u64) -> String {
    timestamp.to_string()
}

impl Snapshot {
    pub fn new(title: impl Into<String>, text: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            text,
            captured_at_unix: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|duration| duration.as_secs()),
            rich_text: None,
            script: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Item {
    pub id: Uuid,
    pub title: String,
    pub text: String,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<ItemTimestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<ItemTimestamp>,
    #[serde(default, skip_serializing_if = "MergeDates::is_empty")]
    merge_dates: MergeDates,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked_group_view: Option<crate::group_views::GroupViewMode>,
    pub children: Vec<Item>,
    pub included: bool,
    #[serde(
        rename = "isExpanded",
        alias = "expanded",
        default = "expanded_by_default"
    )]
    pub expanded: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binder_separator: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synopsis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    note_links: Vec<TextLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note_formatting: Option<RichText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<DocumentIcon>,
    #[serde(
        default,
        skip_serializing_if = "crate::metadata::ItemMetadata::is_empty"
    )]
    pub metadata: crate::metadata::ItemMetadata,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(rename = "importedAttachments")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_image: Option<Attachment>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_card_image: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_media: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub external_media_requires_relink: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) external_media_alias_format: Option<LinkedAliasFormat>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_snapshots: Vec<Snapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rich_text: Option<crate::rich_text::RichText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<crate::scriptwriting::ScriptDocument>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}

fn expanded_by_default() -> bool {
    true
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DocumentNote {
    text: Option<String>,
    links: Vec<TextLink>,
    formatting: Option<RichText>,
}
impl DocumentNote {
    pub fn formatting(&self) -> Option<&RichText> {
        self.formatting.as_ref()
    }

    pub fn set_formatting(&mut self, formatting: RichText) -> bool {
        let formatting = (!formatting.spans().is_empty()).then_some(formatting);
        if self.formatting == formatting {
            return false;
        }
        self.formatting = formatting;
        true
    }
}

impl Item {
    pub fn script_mode(&self) -> bool {
        self.script
            .as_ref()
            .is_some_and(crate::scriptwriting::ScriptDocument::enabled)
    }

    pub fn set_script_mode(&mut self, enabled: bool, format: &crate::scriptwriting::ScriptFormat) {
        let was_enabled = self.script_mode();
        let script = self.script.get_or_insert_with(|| {
            crate::scriptwriting::ScriptDocument::match_existing(
                &self.text,
                self.rich_text.as_ref(),
                format,
            )
        });
        if !enabled && was_enabled && !script.transcript() {
            script.persist_paragraph_formatting(&self.text, &mut self.rich_text, format);
        }
        script.set_enabled(enabled);
    }

    pub fn new(title: impl Into<String>, kind: Kind) -> Self {
        let timestamp = ItemTimestamp::now();
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            text: String::new(),
            kind,
            created_at: timestamp.clone(),
            modified_at: timestamp,
            merge_dates: Default::default(),
            locked_group_view: None,
            children: Vec::new(),
            included: true,
            expanded: true,
            binder_separator: false,
            synopsis: None,
            notes: None,
            note_links: Vec::new(),
            note_formatting: None,
            status: None,
            label: None,
            icon: None,
            metadata: Default::default(),
            attachments: Vec::new(),
            card_image: None,
            show_card_image: false,
            external_media: None,
            external_media_requires_relink: false,
            external_media_alias_format: None,
            text_snapshots: Vec::new(),
            rich_text: None,
            script: None,
            extra: BTreeMap::new(),
        }
    }

    pub fn mark_modified(&mut self) {
        if let Some(timestamp) = ItemTimestamp::now() {
            self.merge_dates = MergeDates::effective(self);
            self.modified_at = Some(timestamp);
        }
    }

    pub fn mark_body_modified(&mut self) {
        self.mark_modified();
        self.merge_dates.body = self.modified_at.clone();
    }

    pub fn mark_synopsis_modified(&mut self) {
        self.mark_modified();
        self.merge_dates.synopsis = self.modified_at.clone();
    }

    pub fn mark_notes_modified(&mut self) {
        self.mark_modified();
        self.merge_dates.notes = self.modified_at.clone();
    }

    pub(crate) fn import_payload_dates(
        &mut self,
        body: Option<ItemTimestamp>,
        synopsis: Option<ItemTimestamp>,
        notes: Option<ItemTimestamp>,
    ) {
        self.merge_dates = MergeDates {
            body,
            synopsis,
            notes,
        };
    }

    pub fn note_snapshot(&self) -> DocumentNote {
        DocumentNote {
            text: self.notes.clone(),
            links: self.note_links.clone(),
            formatting: self.note_formatting.clone(),
        }
    }

    pub fn restore_note(&mut self, snapshot: DocumentNote) {
        self.notes = snapshot.text;
        self.note_links = snapshot.links;
        self.note_formatting = snapshot.formatting;
    }

    pub fn note_links(&self) -> &[TextLink] {
        &self.note_links
    }

    pub fn set_note_link(&mut self, range: Range<usize>, target: ReferenceTarget) -> bool {
        TextLink::set(
            &mut self.note_links,
            self.notes.as_deref().unwrap_or_default(),
            range,
            target,
        )
    }

    pub fn remove_note_link(&mut self, range: &Range<usize>) -> bool {
        TextLink::remove(&mut self.note_links, range)
    }

    pub fn note_formats(&self) -> &[FormatSpan] {
        self.note_formatting.as_ref().map_or(&[], RichText::spans)
    }

    pub fn format_note(&mut self, range: Range<usize>, change: FormatChange) -> bool {
        let mut formatting = self.note_formatting.take().unwrap_or_default();
        let changed = formatting.apply(self.notes.as_deref().unwrap_or_default(), range, change);
        self.note_formatting = (!formatting.spans().is_empty()).then_some(formatting);
        changed
    }

    pub fn set_notes(&mut self, text: String, selection: Option<Range<usize>>) -> bool {
        self.set_notes_with_revision(text, selection, None)
    }

    pub fn set_notes_with_revision(
        &mut self,
        text: String,
        selection: Option<Range<usize>>,
        revision: Option<(
            Option<crate::rich_text::RevisionLevel>,
            crate::rich_text::RevisionSettings,
        )>,
    ) -> bool {
        let old_text = self.notes.as_deref().unwrap_or_default();
        if old_text == text {
            return false;
        }
        if let Some((level, settings)) = revision {
            let mut formatting = self.note_formatting.take().unwrap_or_default();
            formatting.reconcile_typing(old_text, &text, level, settings, selection.clone());
            self.note_formatting = (!formatting.spans().is_empty()).then_some(formatting);
        } else if let Some(mut formatting) = self.note_formatting.take() {
            if let Some((range, _, replacement)) =
                exact_replacement(old_text, &text, selection.clone())
            {
                formatting.reconcile_edit(old_text, range, replacement);
            } else {
                formatting.reconcile(old_text, &text);
            }
            self.note_formatting = (!formatting.spans().is_empty()).then_some(formatting);
        }
        TextLink::reconcile(&mut self.note_links, old_text, &text, selection);
        self.notes = (!text.is_empty()).then_some(text);
        true
    }

    fn validate_persisted_formatting(&mut self) {
        if let Some(rich) = self.rich_text.as_mut() {
            rich.validate_table_payloads();
        }
        for snapshot in &mut self.text_snapshots {
            if let Some(rich) = snapshot.rich_text.as_mut() {
                rich.validate_table_payloads();
            }
        }
        TextLink::validate_ranges(
            &mut self.note_links,
            self.notes.as_deref().unwrap_or_default(),
        );
        if let Some(mut formatting) = self.note_formatting.take() {
            formatting.validate_ranges(self.notes.as_deref().unwrap_or_default());
            self.note_formatting = (!formatting.spans().is_empty()).then_some(formatting);
        }
        for child in &mut self.children {
            child.validate_persisted_formatting();
        }
    }

    /// Whether Compile can use this item as a text or folder section.
    pub fn is_compile_document(&self) -> bool {
        matches!(self.kind, Kind::Folder | Kind::Text)
            && !self.has_linked_media()
            && (self.attachments.is_empty() || !self.text.is_empty())
    }

    pub fn has_linked_media(&self) -> bool {
        self.external_media.is_some() || self.external_media_requires_relink
    }

    pub fn linked_media(&self) -> Option<&Path> {
        if self.external_media_requires_relink {
            None
        } else {
            self.external_media.as_deref()
        }
    }

    pub fn relink_research_media(&mut self, source: PathBuf) -> io::Result<bool> {
        if !self.has_linked_media() {
            return Ok(false);
        }
        if !self.external_media_requires_relink && self.external_media.as_ref() == Some(&source) {
            return Ok(false);
        }
        if let Some(format) = self.external_media_alias_format.or(self
            .external_media_requires_relink
            .then_some(LinkedAliasFormat::Pdf))
        {
            format.validate(&source)?;
        }
        if self
            .external_media
            .as_deref()
            .and_then(ResearchMediaKind::from_path)
            == Some(ResearchMediaKind::WebArchive)
        {
            if ResearchMediaKind::from_path(&source) != Some(ResearchMediaKind::WebArchive) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Choose a WebArchive file.",
                ));
            }
            crate::web_archive::Archive::parse(&crate::web_archive::read(&source)?)?;
        }
        self.external_media = Some(source);
        self.external_media_requires_relink = false;
        self.mark_modified();
        Ok(true)
    }

    pub(crate) fn managed_media(&self) -> Option<(usize, ResearchMediaKind)> {
        if self.kind != Kind::Text
            || self.has_linked_media()
            || self.script.is_some()
            || !self.text.is_empty()
        {
            return None;
        }
        let mut media = self
            .attachments
            .iter()
            .enumerate()
            .filter_map(|(index, attachment)| {
                Some((
                    index,
                    ResearchMediaKind::from_path(Path::new(&attachment.name))?,
                ))
            });
        let managed = media.next()?;
        media.next().is_none().then_some(managed)
    }

    pub fn replaceable_media_kind(&self) -> Option<ResearchMediaKind> {
        self.managed_media().map(|(_, kind)| kind)
    }

    /// Read and validate the replacement before changing the stored payload.
    pub fn replace_research_media(&mut self, source: &Path) -> io::Result<bool> {
        let (index, kind) = self.managed_media().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select a managed research file.",
            )
        })?;
        if ResearchMediaKind::from_path(source) != Some(kind) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Choose a file in the {} category.", kind.label()),
            ));
        }
        let bytes = if kind == ResearchMediaKind::WebArchive {
            crate::web_archive::read(source)?
        } else {
            if !source.metadata()?.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Choose a regular file.",
                ));
            }
            fs::read(source)?
        };
        if !kind.matches_content(source, &bytes) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The file does not match its media format.",
            ));
        }
        let replacement = Attachment {
            name: source
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            data_base64: STANDARD.encode(bytes),
        };
        if self.attachments[index] == replacement {
            return Ok(false);
        }
        self.attachments[index] = replacement;
        Ok(true)
    }

    pub fn snapshot(&self, title: impl Into<String>) -> Snapshot {
        let mut snapshot = Snapshot::new(title, self.text.clone());
        snapshot.rich_text = self.rich_text.clone();
        snapshot.script = self.script.clone();
        snapshot
    }

    pub(crate) fn reidentify(&mut self) {
        self.id = Uuid::new_v4();
        for child in &mut self.children {
            child.reidentify();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompletionScope {
    #[default]
    All,
    GeneralText,
    Element(usize),
    Unresolved(i64),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum CompletionEntry {
    All(String),
    Scoped {
        term: String,
        #[serde(default)]
        scope: CompletionScope,
    },
}

impl CompletionEntry {
    pub fn new(term: String, scope: CompletionScope) -> Self {
        match scope {
            CompletionScope::All => Self::All(term),
            _ => Self::Scoped { term, scope },
        }
    }

    pub fn term(&self) -> &str {
        match self {
            Self::All(term) | Self::Scoped { term, .. } => term,
        }
    }

    pub fn scope(&self) -> CompletionScope {
        match self {
            Self::All(_) => CompletionScope::All,
            Self::Scoped { scope, .. } => *scope,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct FootnoteMarker {
    pub enabled: bool,
    pub text: String,
}

impl Default for FootnoteMarker {
    fn default() -> Self {
        Self {
            enabled: false,
            text: "*".to_owned(),
        }
    }
}

impl FootnoteMarker {
    pub fn active_text(&self) -> Option<&str> {
        (self.enabled && !self.text.is_empty() && !self.text.contains(['\r', '\n']))
            .then_some(self.text.as_str())
    }

    fn is_default(&self) -> bool {
        !self.enabled && self.text == "*"
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Project {
    pub id: Uuid,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_attribution: Option<String>,
    pub items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<crate::planning::Timeline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_series: Option<crate::planning::Series>,
    #[serde(default, skip_serializing_if = "crate::planning::StoryBible::is_empty")]
    pub story_bible: crate::planning::StoryBible,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub maps: Vec<crate::maps::Map>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completions: Vec<CompletionEntry>,
    #[serde(
        default,
        skip_serializing_if = "crate::rich_text::FormattingLibrary::is_empty"
    )]
    pub formatting: crate::rich_text::FormattingLibrary,
    #[serde(default, skip_serializing_if = "FootnoteMarker::is_default")]
    pub footnote_marker: FootnoteMarker,
    #[serde(
        default,
        skip_serializing_if = "crate::metadata::ProjectMetadata::is_empty"
    )]
    pub metadata: crate::metadata::ProjectMetadata,
    #[serde(
        default,
        skip_serializing_if = "crate::group_views::GroupViews::is_empty"
    )]
    pub group_views: crate::group_views::GroupViews,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_sync_config: Option<crate::external_sync::ExternalSync>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_sync_setup: Option<crate::external_sync::SyncConfig>,
    #[serde(
        default,
        skip_serializing_if = "crate::backup::ProjectBackupSettings::is_default"
    )]
    pub backup_settings: crate::backup::ProjectBackupSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_ancestor: Option<crate::handoff_reconciliation::Ancestor>,
    #[serde(
        default,
        deserialize_with = "crate::handoff_reconciliation::read_decisions",
        skip_serializing_if = "Option::is_none"
    )]
    pub handoff_decisions: Option<crate::handoff_reconciliation::ConflictDecisions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<crate::progress::WritingProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_state: Option<crate::organization::Organization>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compile_settings: Option<crate::compile::CompileSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_compile_archive: Option<crate::compile::LegacyCompileArchive>,
    #[serde(default, skip_serializing_if = "crate::print::PageLayout::is_default")]
    pub direct_page_layout: crate::print::PageLayout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_compile_page_layout: Option<crate::print::PageLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_page_view: Option<crate::preferences::EditorPageView>,
    #[serde(
        default,
        skip_serializing_if = "crate::preferences::EditorLineNumbers::is_default"
    )]
    pub editor_line_numbers: crate::preferences::EditorLineNumbers,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_comparison_levels: Option<[bool; 3]>,
    #[serde(
        default,
        skip_serializing_if = "crate::preferences::EditorTypewriterSettings::is_default"
    )]
    pub editor_typewriter: crate::preferences::EditorTypewriterSettings,
    #[serde(
        default,
        skip_serializing_if = "crate::preferences::EditorMagnification::is_default"
    )]
    pub editor_magnification: crate::preferences::EditorMagnification,
    #[serde(default)]
    pub check_spelling_while_typing: bool,
    #[serde(
        default,
        skip_serializing_if = "crate::preferences::Substitutions::is_default"
    )]
    pub substitutions: crate::preferences::Substitutions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_level: Option<crate::rich_text::RevisionLevel>,
    #[serde(default)]
    pub check_grammar_with_spelling: bool,
    #[serde(default)]
    pub correct_spelling_automatically: bool,
    #[serde(default, skip_serializing_if = "group_print_options_are_default")]
    pub group_print_options: crate::print::GroupPrintOptions,
    #[serde(default, skip_serializing_if = "crate::print::ImageScale::is_default")]
    pub research_image_scale: crate::print::ImageScale,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub playback_positions_ms: BTreeMap<Uuid, u64>,
    #[serde(default, skip_serializing_if = "rewind_disabled_in_both_splits")]
    pub playback_rewind_on_pause: [bool; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_format: Option<crate::scriptwriting::ScriptFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) template_settings: Option<crate::templates::TemplateSettings>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}

fn rewind_disabled_in_both_splits(toggles: &[bool; 2]) -> bool {
    !toggles[0] && !toggles[1]
}

fn group_print_options_are_default(options: &crate::print::GroupPrintOptions) -> bool {
    *options == crate::print::GroupPrintOptions::default()
}

/// An identity-based order change. Replaying it keeps the current items and their content.
pub struct SiblingReorder {
    parent: Option<Uuid>,
    before: Vec<Uuid>,
    after: Vec<Uuid>,
}

impl SiblingReorder {
    pub fn can_apply(&self, project: &Project, redo: bool) -> bool {
        let siblings = match self.parent {
            Some(id) => {
                let Some(parent) = project.get(id) else {
                    return false;
                };
                &parent.children
            }
            None => &project.items,
        };
        let expected = if redo { &self.before } else { &self.after };
        siblings
            .iter()
            .map(|item| item.id)
            .eq(expected.iter().copied())
    }

    pub fn apply(&self, project: &mut Project, redo: bool) -> bool {
        if !self.can_apply(project, redo) {
            return false;
        }
        let order = if redo { &self.after } else { &self.before };
        let positions: HashMap<_, _> = order
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index))
            .collect();
        project
            .siblings_mut(self.parent)
            .sort_by_key(|item| positions[&item.id]);
        true
    }
}

impl Project {
    pub fn new(title: impl Into<String>) -> Self {
        let mut draft = Item::new("Draft", Kind::Draft);
        draft.children.push(Item::new("Untitled", Kind::Text));
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            editor_attribution: None,
            items: vec![
                draft,
                Item::new("Research", Kind::Research),
                Item::new("Trash", Kind::Trash),
            ],
            timeline: None,
            story_series: None,
            story_bible: Default::default(),
            maps: Vec::new(),
            completions: Vec::new(),
            formatting: Default::default(),
            footnote_marker: FootnoteMarker::default(),
            metadata: Default::default(),
            group_views: Default::default(),
            external_sync_config: None,
            external_sync_setup: None,
            handoff_ancestor: None,
            handoff_decisions: None,
            targets: None,
            organization_state: None,
            compile_settings: None,
            legacy_compile_archive: None,
            direct_page_layout: Default::default(),
            last_compile_page_layout: None,
            editor_page_view: None,
            editor_line_numbers: Default::default(),
            backup_settings: Default::default(),
            snapshot_comparison_levels: None,
            editor_typewriter: Default::default(),
            editor_magnification: Default::default(),
            check_spelling_while_typing: false,
            substitutions: crate::preferences::Substitutions::default(),
            revision_level: None,
            check_grammar_with_spelling: false,
            correct_spelling_automatically: false,
            group_print_options: Default::default(),
            research_image_scale: Default::default(),
            playback_positions_ms: BTreeMap::new(),
            playback_rewind_on_pause: [false; 2],
            script_format: None,
            template_settings: None,
            extra: BTreeMap::new(),
        }
    }

    pub fn update_style(&mut self, id: Uuid, format: crate::rich_text::CharacterFormat) -> bool {
        let Some((previous, updated)) = self.formatting.update_style(id, format) else {
            return false;
        };
        let mut pending: Vec<_> = self.items.iter_mut().collect();
        while let Some(item) = pending.pop() {
            if let Some(rich) = &mut item.rich_text
                && rich.rebase_style(id, previous, updated)
            {
                item.mark_body_modified();
            }
            pending.extend(&mut item.children);
        }
        true
    }

    pub fn set_document_target(&mut self, id: Uuid, target: DocumentTarget) -> bool {
        let Some(item) = find_mut(&mut self.items, id) else {
            return false;
        };
        item.mark_modified();
        self.targets
            .get_or_insert_with(Default::default)
            .set_document_target(id, target);
        true
    }

    pub fn prepare_template_starter(&mut self) {
        self.id = Uuid::new_v4();
        self.external_sync_config = None;
        self.external_sync_setup = None;
        self.handoff_ancestor = None;
        self.handoff_decisions = None;
        if let Some(progress) = &mut self.targets {
            progress.history.clear();
            progress.daily_history.clear();
            progress.imported_daily_history.clear();
            if let Some(session) = &mut progress.imported_session {
                session.prior = None;
                session.pending_first_open = false;
            }
            progress.current_session = crate::progress::WritingProgress::new().current_session;
        }
        self.playback_positions_ms.clear();
        self.playback_rewind_on_pause = [false; 2];
        self.editor_page_view = None;
        self.editor_line_numbers = Default::default();
        self.editor_typewriter = Default::default();
        self.editor_magnification = Default::default();
        self.revision_level = None;
        self.last_compile_page_layout = None;
        self.extra.retain(|name, _| {
            !matches!(
                name.as_str(),
                "lock"
                    | "projectLock"
                    | "userSettings"
                    | "recentProjects"
                    | "recents"
                    | "writingHistory"
            )
        });
        let mut pending: Vec<_> = self.items.iter_mut().collect();
        while let Some(item) = pending.pop() {
            item.text_snapshots.clear();
            pending.extend(&mut item.children);
        }
    }

    pub fn from_template(title: impl Into<String>, template: &Self) -> Self {
        let mut project = template.clone();
        project.id = Uuid::new_v4();
        project.title = title.into();
        project.external_sync_config = None;
        project.external_sync_setup = None;
        project.targets = None;
        project.organization_state = None;
        project.compile_settings = None;
        project.legacy_compile_archive = None;
        project.playback_positions_ms.clear();
        project.playback_rewind_on_pause = [false; 2];
        for item in &mut project.items {
            item.reidentify();
        }
        project.remap_template_map_targets(&template.items);
        project.group_views.remap(&template.items, &project.items);
        if let Some(settings) = &mut project.template_settings {
            settings.remap(&template.items, &project.items);
        }
        project
    }

    pub fn relink_research_media(&mut self, id: Uuid, source: PathBuf) -> io::Result<bool> {
        let Some(item) = self.get_mut(id) else {
            return Ok(false);
        };
        if !item.relink_research_media(source)? {
            return Ok(false);
        }
        self.playback_positions_ms.remove(&id);
        Ok(true)
    }

    pub fn get(&self, id: Uuid) -> Option<&Item> {
        find(&self.items, id)
    }

    pub fn get_mut(&mut self, id: Uuid) -> Option<&mut Item> {
        find_mut(&mut self.items, id)
    }

    pub fn add_relative(&mut self, item: Item, selection: Option<Uuid>) -> Option<Uuid> {
        let parent = match selection {
            Some(selected) if self.get(selected)?.kind == Kind::Text => {
                return self.add_after(item, selected);
            }
            Some(selected) => selected,
            None => self.items.iter().find(|item| item.kind == Kind::Draft)?.id,
        };
        let id = item.id;
        self.insert(item, parent, None).then_some(id)
    }

    pub fn add_after(&mut self, item: Item, sibling: Uuid) -> Option<Uuid> {
        let id = item.id;
        if let Some(parent) = parent_of(&self.items, sibling) {
            let index = parent.children.iter().position(|item| item.id == sibling)?;
            return self.insert(item, parent.id, Some(index + 1)).then_some(id);
        }
        let index = self.items.iter().position(|root| root.id == sibling)?;
        if self.can_insert(&item) {
            self.items.insert(index + 1, item);
            return Some(id);
        }
        None
    }

    pub fn insert(&mut self, item: Item, parent: Uuid, index: Option<usize>) -> bool {
        if !self.can_insert(&item) {
            return false;
        }
        let Some(parent) = self.get_mut(parent) else {
            return false;
        };
        let index = index.unwrap_or(parent.children.len());
        if index > parent.children.len() {
            return false;
        }
        parent.children.insert(index, item);
        true
    }

    fn can_insert(&self, item: &Item) -> bool {
        let mut ids = HashSet::new();
        validate_items(std::slice::from_ref(item), false, &mut ids).is_ok()
            && ids.iter().all(|id| self.get(*id).is_none())
    }

    /// Binder movement availability in up, down, outdent, indent order.
    pub fn binder_move_directions(&self, ids: &[Uuid]) -> [bool; 4] {
        let Some((parent, indices)) = self.sibling_selection(ids) else {
            return [false; 4];
        };
        let siblings = self.siblings(parent);
        let first = indices[0];
        [
            first > 0,
            indices.last().is_some_and(|&last| last + 1 < siblings.len()),
            parent.is_some(),
            first.checked_sub(1).is_some_and(|previous| siblings[previous].kind != Kind::Trash),
        ]
    }

    pub fn move_by(&mut self, ids: &[Uuid], offset: isize) -> bool {
        let Some((parent, indices)) = self.sibling_selection(ids) else {
            return false;
        };
        self.move_siblings_by(parent, &indices, offset)
    }

    /// Moves selected siblings one place up and records their order for history.
    pub fn move_up(&mut self, ids: &[Uuid]) -> Option<SiblingReorder> {
        let (parent, indices) = self.sibling_selection(ids)?;
        if indices[0] == 0 {
            return None;
        }
        let before = self.siblings(parent).iter().map(|item| item.id).collect();
        if !self.move_siblings_by(parent, &indices, -1) {
            return None;
        }
        let after = self.siblings(parent).iter().map(|item| item.id).collect();
        Some(SiblingReorder {
            parent,
            before,
            after,
        })
    }

    fn move_siblings_by(&mut self, parent: Option<Uuid>, indices: &[usize], offset: isize) -> bool {
        let siblings = self.siblings_mut(parent);
        let Some(destinations) = indices
            .iter()
            .map(|&index| {
                index
                    .checked_add_signed(offset)
                    .filter(|&end| end < siblings.len())
            })
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };

        let moving = take_selected(siblings, indices);
        for (destination, item) in destinations.into_iter().zip(moving) {
            siblings.insert(destination, item);
        }
        true
    }

    /// Indents siblings under the row preceding the first selected item.
    pub fn indent_items(&mut self, ids: &[Uuid]) -> bool {
        let Some((parent, indices)) = self.sibling_selection(ids) else {
            return false;
        };
        let Some(previous) = indices[0].checked_sub(1) else {
            return false;
        };
        let target = &self.siblings(parent)[previous];
        target.kind != Kind::Trash && self.move_into(ids, target.id, None)
    }

    /// Outdents siblings immediately after their containing item.
    pub fn outdent_items(&mut self, ids: &[Uuid]) -> bool {
        let Some((Some(parent), indices)) = self.sibling_selection(ids) else {
            return false;
        };
        let grandparent = parent_of(&self.items, parent).map(|item| item.id);
        let siblings = self.siblings(grandparent);
        let index = siblings
            .iter()
            .position(|item| item.id == parent)
            .expect("validated containing item")
            + 1;
        if let Some(grandparent) = grandparent {
            self.move_into(ids, grandparent, Some(index))
        } else {
            let moved = take_selected(self.siblings_mut(Some(parent)), &indices);
            self.items.splice(index..index, moved);
            true
        }
    }

    /// Inserts siblings before the destination's original index, or appends them.
    pub fn move_into(&mut self, ids: &[Uuid], parent: Uuid, index: Option<usize>) -> bool {
        let Some((source, indices)) = self.sibling_selection(ids) else {
            return false;
        };
        let Some(destination) = self.get(parent) else {
            return false;
        };
        let index = index.unwrap_or(destination.children.len());
        if index > destination.children.len()
            || indices.iter().any(|&index| {
                let moving = &self.siblings(source)[index];
                moving.id == parent || find(&moving.children, parent).is_some()
            })
        {
            return false;
        }
        let adjusted_index = if source == Some(parent) {
            index
                - indices
                    .iter()
                    .take_while(|&&original| original < index)
                    .count()
        } else {
            index
        };
        let moving = take_selected(self.siblings_mut(source), &indices);
        let destination = self.get_mut(parent).expect("validated move destination");
        destination
            .children
            .splice(adjusted_index..adjusted_index, moving);
        true
    }

    /// Appends a Binder selection to a destination, preserving its document identities.
    pub fn file_items(&mut self, ids: &[Uuid], parent: Uuid) -> bool {
        self.move_binder_items(ids, parent, None)
    }

    /// Moves a selection to the sibling list immediately before or after an anchor.
    pub fn file_items_beside(&mut self, ids: &[Uuid], anchor: Uuid, after: bool) -> bool {
        self.move_binder_items(ids, anchor, Some(after))
    }

    fn move_binder_items(&mut self, ids: &[Uuid], target: Uuid, beside: Option<bool>) -> bool {
        let Some(items) = self.items_to_copy(ids) else {
            return false;
        };
        if self.get(target).is_none()
            || items
                .iter()
                .any(|item| item.id == target || find(&item.children, target).is_some())
        {
            return false;
        }
        let parent = if beside.is_some() {
            parent_of(&self.items, target).map(|item| item.id)
        } else {
            Some(target)
        };
        let selected = items.iter().map(|item| item.id).collect();
        let mut moved = Vec::new();
        take_tree_items(&mut self.items, &selected, &mut moved);
        let siblings = self.siblings_mut(parent);
        let index = beside.map_or(siblings.len(), |after| {
            siblings
                .iter()
                .position(|item| item.id == target)
                .expect("validated filing anchor")
                + usize::from(after)
        });
        siblings.splice(index..index, moved.into_iter().rev());
        true
    }

    pub fn copy_into(
        &mut self,
        ids: &[Uuid],
        parent: Uuid,
        index: Option<usize>,
    ) -> Option<Vec<Uuid>> {
        self.copy_binder_items(ids, Some(parent), index)
    }

    pub fn copy_beside(&mut self, ids: &[Uuid], anchor: Uuid, after: bool) -> Option<Vec<Uuid>> {
        let parent = parent_of(&self.items, anchor).map(|item| item.id);
        let index = self
            .siblings(parent)
            .iter()
            .position(|item| item.id == anchor)?
            + usize::from(after);
        self.copy_binder_items(ids, parent, Some(index))
    }

    fn copy_binder_items(
        &mut self,
        ids: &[Uuid],
        parent: Option<Uuid>,
        index: Option<usize>,
    ) -> Option<Vec<Uuid>> {
        let mut copies: Vec<_> = self.items_to_copy(ids)?.into_iter().cloned().collect();
        if parent.is_some_and(|id| self.get(id).is_none()) {
            return None;
        }
        let destination = self.siblings_mut(parent);
        let index = index.unwrap_or(destination.len());
        if index > destination.len() {
            return None;
        }
        for copy in &mut copies {
            copy.reidentify();
        }
        let ids = copies.iter().map(|item| item.id).collect();
        destination.splice(index..index, copies);
        Some(ids)
    }

    fn items_to_copy(&self, ids: &[Uuid]) -> Option<Vec<&Item>> {
        if ids.is_empty()
            || ids
                .iter()
                .any(|id| self.get(*id).is_none_or(|item| item.kind.is_root()))
        {
            return None;
        }
        let selected = ids.iter().copied().collect();
        let mut items = Vec::new();
        collect_copy_items(&self.items, &selected, true, &mut items);
        Some(items)
    }

    /// Duplicates one Binder item next to its source.
    pub fn duplicate_item(&mut self, id: Uuid, with_children: bool) -> Option<Uuid> {
        self.duplicate_items(&[id], with_children).first().copied()
    }

    /// Duplicates items in effective selection order, after the last selected item.
    pub fn duplicate_items(&mut self, ids: &[Uuid], with_children: bool) -> Vec<Uuid> {
        let Some(mut plan) = self.prepare_duplication(ids, with_children) else {
            return Vec::new();
        };
        while !plan.complete() {
            if plan.copy_next(self).is_err() {
                return Vec::new();
            }
        }
        self.finish_duplication(plan).unwrap_or_default()
    }

    pub fn item_is_trashed(&self, id: Uuid) -> bool {
        self.duplicate_selection_contains_trash(&[id])
    }

    pub fn duplicate_selection_contains_trash(&self, ids: &[Uuid]) -> bool {
        self.items.iter().find(|item| item.kind == Kind::Trash).is_some_and(|trash| {
            ids.iter().any(|id| *id == trash.id || find(&trash.children, *id).is_some())
        })
    }

    pub fn can_duplicate_items(&self, ids: &[Uuid]) -> bool {
        !ids.is_empty()
            && ids.iter().all(|id| self.get(*id).is_some_and(|item| !item.kind.is_root()))
            && !self.duplicate_selection_contains_trash(ids)
    }

    pub fn prepare_duplication(&self, ids: &[Uuid], with_children: bool) -> Option<DocumentDuplication> {
        if !self.can_duplicate_items(ids) {
            return None;
        }
        let anchor = *ids.last()?;
        let (parent, _) = self.sibling_selection(&[anchor])?;
        let selected: HashSet<_> = ids.iter().copied().collect();
        let mut seen = HashSet::new();
        let sources: Vec<_> = ids.iter().copied().filter(|id| {
            seen.insert(*id) && (!with_children || !crate::project_search::ancestor_path(self, *id)
                .is_some_and(|parents| parents.iter().any(|parent| selected.contains(parent))))
        }).collect();
        let total = sources.iter().map(|id| {
            if with_children { duplicate_tree_size(self.get(*id).unwrap()) } else { 1 }
        }).sum();
        Some(DocumentDuplication {
            anchor, parent, sources, with_children, total, copied: 0, copies: Vec::new(),
        })
    }

    pub fn finish_duplication(&mut self, mut plan: DocumentDuplication) -> Option<Vec<Uuid>> {
        if !plan.complete() || !self.can_duplicate_items(&plan.sources) {
            return None;
        }
        let (parent, indices) = self.sibling_selection(&[plan.anchor])?;
        if parent != plan.parent || self.duplicate_selection_contains_trash(&[plan.anchor]) {
            return None;
        }
        if plan.with_children {
            let mut titles: HashSet<_> = self.siblings(parent).iter()
                .map(|item| item.title.to_lowercase()).collect();
            for copy in &mut plan.copies {
                if !copy.title.is_empty() && !titles.insert(copy.title.to_lowercase()) {
                    copy.title = next_duplicate_title(&copy.title, &mut titles)?;
                }
            }
            let mut layouts = crate::group_views::GroupViews::default();
            for (original, copy) in plan.sources.iter().zip(&plan.copies) {
                layouts.copy_positions_from(&self.group_views, self.get(*original)?, copy);
            }
            self.group_views.extend_positions(layouts);
        }
        let ids = plan.copies.iter().map(|copy| copy.id).collect();
        let at = indices[0] + 1;
        self.siblings_mut(parent).splice(at..at, plan.copies);
        Some(ids)
    }

    /// Copies a Binder drag into a sibling gap or appends it to an ordinary row.
    pub fn copy_cross_project_binder_drop(
        &mut self,
        source: &Self,
        ids: &[Uuid],
        target: CrossProjectBinderTarget,
    ) -> Result<Vec<Uuid>, CrossProjectBinderCopyError> {
        use CrossProjectBinderCopyError::{InvalidTargetOrSelection, ResearchMediaInDraft};

        let (parent, index) = self
            .cross_project_binder_destination(target)
            .ok_or(InvalidTargetOrSelection)?;
        let originals = source.items_to_copy(ids).ok_or(InvalidTargetOrSelection)?;
        if self.binder_parent_is_in_draft(parent)
            && originals.iter().any(|item| !can_copy_to_draft(item))
        {
            return Err(ResearchMediaInDraft);
        }
        self.copy_project_items(source, originals, parent, index, false)
            .map(|(copied, _)| copied)
            .ok_or(InvalidTargetOrSelection)
    }

    pub fn cross_project_binder_selection_fits_draft(&self, ids: &[Uuid]) -> bool {
        self.items_to_copy(ids)
            .is_some_and(|items| items.into_iter().all(can_copy_to_draft))
    }

    pub fn cross_project_binder_target_is_in_draft(
        &self,
        target: CrossProjectBinderTarget,
    ) -> bool {
        self.cross_project_binder_destination(target)
            .is_some_and(|(parent, _)| self.binder_parent_is_in_draft(parent))
    }

    pub fn binder_parent_is_in_draft(&self, parent: Uuid) -> bool {
        self.items.iter().any(|item| {
            item.kind == Kind::Draft
                && (item.id == parent || find(&item.children, parent).is_some())
        })
    }

    fn cross_project_binder_destination(
        &self,
        target: CrossProjectBinderTarget,
    ) -> Option<(Uuid, Option<usize>)> {
        match target {
            CrossProjectBinderTarget::Before(anchor) => {
                let parent = parent_of(&self.items, anchor)?;
                let index = parent.children.iter().position(|item| item.id == anchor)?;
                Some((parent.id, Some(index)))
            }
            CrossProjectBinderTarget::Into(parent) => self
                .get(parent)
                .filter(|item| matches!(item.kind, Kind::Folder | Kind::Text))
                .map(|_| (parent, None)),
        }
    }

    /// Copies selected items into a sibling gap in the destination Binder.
    pub fn copy_from_project_beside(
        &mut self,
        source: &Self,
        ids: &[Uuid],
        anchor: Uuid,
        after: bool,
    ) -> Option<Vec<Uuid>> {
        let parent = parent_of(&self.items, anchor)?;
        let index = parent.children.iter().position(|item| item.id == anchor)?;
        self.copy_from_project(source, ids, parent.id, Some(index + usize::from(after)))
    }

    /// Copies selected items in Binder order and remaps links within the copied selection.
    pub fn copy_from_project(
        &mut self,
        source: &Self,
        ids: &[Uuid],
        parent: Uuid,
        index: Option<usize>,
    ) -> Option<Vec<Uuid>> {
        let originals = source.items_to_copy(ids)?;
        self.copy_project_items(source, originals, parent, index, false)
            .map(|(copied, _)| copied)
    }

    /// Append a standalone copy of the source Binder under one ordinary folder.
    pub fn import_project(&mut self, source: &Self) -> Result<Uuid, ProjectError> {
        self.import_project_with_warnings(source).map(|(id, _)| id)
    }

    pub fn import_project_with_warnings(
        &mut self,
        source: &Self,
    ) -> Result<(Uuid, Vec<String>), ProjectError> {
        source.validate()?;
        let mut staged = self.clone();
        let group = Item::new(&source.title, Kind::Folder);
        let id = group.id;
        staged.items.push(group);
        let (_, ids) = staged
            .copy_project_items(source, source.items.iter().collect(), id, None, true)
            .expect("the new import folder exists");
        let warnings = staged.copy_maps_from(source, ids)?;
        staged.validate()?;
        *self = staged;
        Ok((id, warnings))
    }

    fn copy_project_items(
        &mut self,
        source: &Self,
        originals: Vec<&Item>,
        parent: Uuid,
        index: Option<usize>,
        whole_project: bool,
    ) -> Option<(Vec<Uuid>, BTreeMap<Uuid, Uuid>)> {
        let destination = self.get(parent)?;
        let index = index.unwrap_or(destination.children.len());
        if index > destination.children.len() {
            return None;
        }

        fn assign_ids(item: &mut Item, ids: &mut BTreeMap<Uuid, Uuid>) {
            let new_id = Uuid::new_v4();
            ids.insert(item.id, new_id);
            item.id = new_id;
            for child in &mut item.children {
                assign_ids(child, ids);
            }
        }

        fn remap_content(
            project: &Project,
            item: &mut Item,
            ids: &BTreeMap<Uuid, Uuid>,
            styles: &BTreeMap<Uuid, Uuid>,
            whole_project: bool,
        ) {
            let read_source = |id| project.binder_image_bytes(id);
            if whole_project {
                TextLink::remap_imported_items(&mut item.note_links, ids);
            }
            if let Some(rich) = &mut item.note_formatting {
                rich.remap_binder_image_sources(ids, read_source);
                if whole_project {
                    rich.remap_named_styles(styles);
                }
            }
            if let Some(rich) = &mut item.rich_text {
                rich.remap_binder_image_sources(ids, read_source);
                if whole_project {
                    rich.remap_imported_item_links(ids);
                    rich.renew_linked_note_ids();
                } else {
                    rich.remap_item_links(ids);
                }
                rich.remap_named_styles(styles);
            }
            for snapshot in &mut item.text_snapshots {
                if let Some(rich) = &mut snapshot.rich_text {
                    rich.remap_binder_image_sources(ids, read_source);
                    if whole_project {
                        rich.remap_imported_item_links(ids);
                        rich.renew_linked_note_ids();
                    }
                    rich.remap_named_styles(styles);
                }
            }
            for child in &mut item.children {
                remap_content(project, child, ids, styles, whole_project);
            }
        }

        let styles = source
            .formatting
            .styles
            .iter()
            .filter_map(|style| {
                self.formatting
                    .styles
                    .iter()
                    .find(|candidate| candidate.name == style.name && candidate.kind == style.kind)
                    .map(|candidate| (style.id, candidate.id))
            })
            .collect();

        let mut copies: Vec<_> = originals.iter().copied().cloned().collect();
        let mut ids = BTreeMap::new();
        for copy in &mut copies {
            if whole_project && copy.kind.is_root() {
                copy.kind = Kind::Folder;
            }
            assign_ids(copy, &mut ids);
        }
        for copy in &mut copies {
            remap_content(source, copy, &ids, &styles, whole_project);
            self.metadata
                .remap_copied_item(&source.metadata, copy, whole_project);
        }
        let copied = copies.iter().map(|item| item.id).collect();
        if whole_project {
            for (original, copy) in originals.into_iter().zip(&copies) {
                self.group_views.copy_positions_from(&source.group_views, original, copy);
            }
        }
        self.get_mut(parent)
            .expect("validated copy destination")
            .children
            .splice(index..index, copies);
        if let Some(organization) = &source.organization_state {
            organization.copy_item_references(&mut self.organization_state, &ids);
            if whole_project {
                self.copy_collection_boards(source, organization, &ids);
            }
        }
        if let Some(progress) = &source.targets {
            for (&original, &copied) in &ids {
                WritingProgress::copy_document_target(
                    &mut self.targets,
                    Some(progress),
                    original,
                    copied,
                );
            }
        }
        Some((copied, ids))
    }

    fn copy_collection_boards(
        &mut self,
        source: &Self,
        organization: &crate::organization::Organization,
        ids: &BTreeMap<Uuid, Uuid>,
    ) {
        use crate::organization::CollectionKind;

        for collection in organization.collections() {
            let kind = match &collection.kind {
                CollectionKind::Standard { items } => CollectionKind::Standard {
                    items: items.iter().filter_map(|id| ids.get(id).copied()).collect(),
                },
                search => search.clone(),
            };
            let destination = self.organization_state.get_or_insert_with(Default::default);
            let new_board = destination.create_collection(&collection.name, kind);
            let _ = destination.set_collection_view(new_board, collection.view);
            let _ = destination.set_collection_view_lock(new_board, collection.locked_group_view);
            if let CollectionKind::Standard { items } = &collection.kind {
                self.group_views.copy_board_positions(
                    &source.group_views,
                    collection.id,
                    new_board,
                    items.iter().filter_map(|old| Some((*old, *ids.get(old)?))),
                );
            }
        }
    }

    /// Checks a body selection, expressed in UTF-8 byte offsets.
    pub fn can_split_text(&self, id: Uuid, selection: &Range<usize>, use_title: bool) -> bool {
        let Some(item) = self.get(id) else {
            return false;
        };
        if item.kind != Kind::Text || selection.start == 0 || selection.start >= item.text.len() {
            return false;
        }
        let Some(selected) = item.text.get(selection.clone()) else {
            return false;
        };
        if use_title {
            !selected.is_empty() && selected.encode_utf16().take(501).count() <= 500
        } else {
            selection.end < item.text.len()
        }
    }

    /// Splits a text item at the start of a body selection.
    /// The original item keeps its ID and document-specific history.
    pub fn split_text(
        &mut self,
        id: Uuid,
        selection: Range<usize>,
        use_title: bool,
    ) -> Option<Uuid> {
        if !self.can_split_text(id, &selection, use_title) {
            return None;
        }
        let (parent, indices) = self.sibling_selection(&[id])?;
        let index = indices[0];
        let original = &self.siblings(parent)[index];
        let at = selection.start;
        let title = if use_title {
            let mut title = original.text[selection].replace('\n', " ");
            let mut previous_space = false;
            title.retain(|character| {
                let is_space = character == ' ';
                let keep = !is_space || !previous_space;
                previous_space = is_space;
                keep
            });
            title
        } else if original.title.is_empty() {
            String::new()
        } else {
            let mut titles = HashSet::new();
            let mut pending: Vec<_> = self.items.iter().collect();
            while let Some(item) = pending.pop() {
                titles.insert(item.title.to_lowercase());
                pending.extend(&item.children);
            }
            (2..)
                .map(|number| format!("{} ({number})", original.title))
                .find(|title| !titles.contains(&title.to_lowercase()))?
        };
        let mut suffix = Item::new(title, Kind::Text);
        let next = suffix.id;
        suffix.included = original.included;
        suffix.label.clone_from(&original.label);
        suffix.status.clone_from(&original.status);
        suffix.icon.clone_from(&original.icon);
        suffix.metadata.clone_from(&original.metadata);
        if !self.can_insert(&suffix) {
            return None;
        }

        let (prefix, later) = original.text.split_at(at);
        let trimmed = prefix.trim_end();
        let earlier = if trimmed.is_empty() { prefix } else { trimmed };
        suffix.text = later.to_owned();
        let mut leading_rich = original.rich_text.clone();
        suffix.rich_text = leading_rich.as_mut().map(|rich| {
            let mut trailing = rich.split_at(&original.text, at);
            if earlier.len() < at {
                rich.reconcile_edit(prefix, earlier.len()..at, "");
            }
            rich.validate_ranges(earlier);
            trailing.validate_ranges(later);
            trailing
        });
        let mut leading_script = None;
        if let Some(script) = &original.script {
            let (left, _) = script.split_at(&original.text, earlier.len())?;
            let (_, right) = script.split_at(&original.text, at)?;
            leading_script = Some(left);
            suffix.script = Some(right);
        }

        let prefix_len = earlier.len();
        let siblings = self.siblings_mut(parent);
        let original = &mut siblings[index];
        original.text.truncate(prefix_len);
        original.rich_text = leading_rich;
        original.script = leading_script;
        original.mark_body_modified();
        if original.children.is_empty() {
            siblings.insert(index + 1, suffix);
        } else {
            original.children.insert(0, suffix);
        }
        if let Some(organization) = &mut self.organization_state {
            organization.duplicate_document_references(id, next);
        }
        if let Some(progress) = &mut self.targets {
            let target = progress.document_target(id);
            progress.copy_document_thresholds(next, target);
            if let Some(goal) = progress.item_goals.get(&id).copied() {
                progress.item_goals.insert(next, goal);
            }
        }
        if let Some(compile) = &mut self.compile_settings {
            compile.copy_item_layouts(id, next);
        }
        Some(next)
    }

    /// Merges text siblings in Binder order. Trailing items move to Trash
    /// with their original contents and document metadata.
    pub fn merge_text(&mut self, ids: &[Uuid]) -> Option<Uuid> {
        let (parent, indices) = self.sibling_selection(ids)?;
        let trash = self.items.iter().find(|item| item.kind == Kind::Trash)?;
        let trash_id = trash.id;
        let siblings = self.siblings(parent);
        if indices.len() < 2
            || ids.iter().any(|id| find(&trash.children, *id).is_some())
            || indices
                .iter()
                .any(|&index| siblings[index].kind != Kind::Text)
        {
            return None;
        }

        let siblings = self.siblings_mut(parent);
        let mut trailing = take_selected(siblings, &indices[1..]);
        let first = &mut siblings[indices[0]];
        let id = first.id;
        if let Some(rich) = &mut first.rich_text {
            rich.validate_ranges(&first.text);
        }
        for item in &mut trailing {
            if !first.text.is_empty() && !item.text.is_empty() {
                first.text.push_str("\n\n");
            }
            if first.script.is_some() || item.script.is_some() {
                first
                    .script
                    .get_or_insert_with(|| {
                        let mut script =
                            crate::scriptwriting::ScriptDocument::from_body(&first.text);
                        script.set_enabled(item.script_mode());
                        script
                    })
                    .append_fragment(&first.text, &item.text, item.script.as_ref());
            }
            let offset = first.text.len();
            first.text.push_str(&item.text);
            if let Some(mut rich) = item.rich_text.clone() {
                rich.validate_ranges(&item.text);
                first
                    .rich_text
                    .get_or_insert_with(Default::default)
                    .append_at(offset, rich);
            }
            first.attachments.extend(item.attachments.iter().cloned());
            first.children.append(&mut item.children);
        }
        first.mark_body_modified();

        self.get_mut(trash_id)
            .expect("validated Trash root")
            .children
            .extend(trailing);
        Some(id)
    }

    pub fn group(&mut self, ids: &[Uuid], title: impl Into<String>) -> Option<Uuid> {
        let (parent, indices) = self.sibling_selection(ids)?;
        let siblings = self.siblings_mut(parent);
        let mut group = Item::new(title, Kind::Text);
        group.children = take_selected(siblings, &indices);
        let id = group.id;
        siblings.insert(indices[0], group);
        Some(id)
    }

    /// Lifts the children into the sibling list immediately after the retained container.
    pub fn ungroup(&mut self, id: Uuid) -> bool {
        let Some((parent, indices)) = self.sibling_selection(&[id]) else {
            return false;
        };
        let index = indices[0];
        let siblings = self.siblings_mut(parent);
        let children = std::mem::take(&mut siblings[index].children);
        if children.is_empty() {
            return false;
        }
        siblings.splice(index + 1..index + 1, children);
        true
    }

    pub fn convert(&mut self, id: Uuid, kind: Kind) -> bool {
        let Some(item) = self.get_mut(id) else {
            return false;
        };
        if item.kind.is_root() || kind.is_root() {
            return false;
        }
        if item.kind != kind {
            item.kind = kind;
            item.mark_modified();
        }
        true
    }

    pub fn can_trash(&self, ids: &[Uuid]) -> bool {
        self.trash_destination(ids).is_some()
    }

    fn trash_destination(&self, ids: &[Uuid]) -> Option<Uuid> {
        let trash = self.items.iter().find(|item| item.kind == Kind::Trash)?;
        (!ids.is_empty()
            && ids.iter().all(|id| {
                self.get(*id).is_some_and(|item| !item.kind.is_root())
                    && find(&trash.children, *id).is_none()
            }))
        .then_some(trash.id)
    }

    pub fn trash(&mut self, ids: &[Uuid]) -> bool {
        self.trash_destination(ids)
            .is_some_and(|trash| self.file_items(ids, trash))
    }

    /// Permanently removes selected items within Trash after confirmation.
    pub fn purge_trash_items(&mut self, ids: &[Uuid]) -> bool {
        let Some(trash) = self.items.iter_mut().find(|item| item.kind == Kind::Trash) else {
            return false;
        };
        let selected = ids.iter().copied().collect();
        let mut removed = Vec::new();
        take_tree_items(&mut trash.children, &selected, &mut removed);
        !removed.is_empty()
    }

    /// Call after the user confirms permanent deletion.
    pub fn empty_trash(&mut self) -> bool {
        let Some(trash) = self.items.iter_mut().find(|item| item.kind == Kind::Trash) else {
            return false;
        };
        trash.children.clear();
        true
    }

    pub fn validate(&self) -> Result<(), ProjectError> {
        if [Kind::Draft, Kind::Research, Kind::Trash]
            .into_iter()
            .any(|kind| self.items.iter().filter(|item| item.kind == kind).count() != 1)
        {
            return Err(ProjectError::Invalid(
                "expected one Draft, Research, and Trash root",
            ));
        }
        let mut timeline_roots = self.items.iter().filter(|item| item.kind == Kind::Timeline);
        if timeline_roots.next().is_some() && timeline_roots.next().is_some() {
            return Err(ProjectError::Invalid("expected at most one Timeline root"));
        }
        self.story_bible.validate().map_err(ProjectError::Invalid)?;
        crate::maps::validate(&self.maps, &self.story_bible).map_err(ProjectError::Invalid)?;
        if let Some(series) = &self.story_series {
            series
                .validate(&self.story_bible)
                .map_err(ProjectError::Invalid)?;
        } else if self
            .story_bible
            .records
            .iter()
            .any(|record| !record.books.is_empty())
        {
            return Err(ProjectError::Invalid("book associations require a series"));
        }
        for (_, timeline) in self.planning_timelines() {
            timeline.validate().map_err(ProjectError::Invalid)?;
            self.story_bible
                .validate_links(timeline)
                .map_err(ProjectError::Invalid)?;
        }
        validate_items(&self.items, true, &mut HashSet::new())
    }

    pub fn read(path: impl AsRef<Path>) -> Result<Self, ProjectError> {
        Self::read_with_format(path).map(|(project, _)| project)
    }

    pub fn read_with_format(path: impl AsRef<Path>) -> Result<(Self, bool), ProjectError> {
        Self::read_file(&File::open(path)?)
    }

    fn read_file(file: &File) -> Result<(Self, bool), ProjectError> {
        Self::read_document(BufReader::new(file))
    }

    pub(crate) fn read_document(reader: impl io::Read) -> Result<(Self, bool), ProjectError> {
        let data: serde_json::Value = serde_json::from_reader(reader)?;
        let (mut project, needs_upgrade): (Self, bool) =
            if data.get("version").is_some() && data.get("project").is_some() {
                let document: StoredProject<Project> = serde_json::from_value(data)?;
                if document.version != FORMAT_VERSION {
                    return Err(ProjectError::UnsupportedVersion(document.version));
                }
                (document.project, false)
            } else {
                (serde_json::from_value(data)?, true)
            };
        project.group_views.migrate_card_sizing();
        project.group_views.migrate_custom_columns(&project.metadata.fields);
        project.group_views.reconcile_custom_columns(&project.metadata.fields);
        project.validate()?;
        for item in &mut project.items {
            item.validate_persisted_formatting();
        }
        Ok((project, needs_upgrade))
    }

    pub fn write(&self, path: impl AsRef<Path>) -> Result<(), ProjectError> {
        self.write_at(path.as_ref(), true, false, || Ok(()))
    }

    /// Verify the destination revision immediately before publishing a staged replacement.
    pub fn write_if_unchanged(&self, path: &Path, saved: &Self) -> Result<(), ProjectError> {
        self.write_at(path, true, true, || {
            let on_disk = Self::read(path)
                .map_err(|error| ProjectError::DestinationUnreadable(Box::new(error)))?;
            if on_disk != *saved {
                return Err(ProjectError::DestinationChanged);
            }
            Ok(())
        })
    }

    /// Publish a complete native project only when the destination is unoccupied.
    pub fn write_new(&self, path: impl AsRef<Path>) -> Result<(), ProjectError> {
        self.write_at(path.as_ref(), false, false, || Ok(()))
    }

    /// Validate the staged file through the ordinary reader before publishing it.
    pub fn write_new_verified(&self, path: impl AsRef<Path>) -> Result<(), ProjectError> {
        self.write_new_verified_if(path, || Ok(()))
    }

    pub fn write_new_verified_if(
        &self,
        path: impl AsRef<Path>,
        check: impl FnOnce() -> Result<(), ProjectError>,
    ) -> Result<(), ProjectError> {
        self.write_at(path.as_ref(), false, true, check)
    }

    fn write_at(
        &self,
        path: &Path,
        replace: bool,
        verify: bool,
        check: impl FnOnce() -> Result<(), ProjectError>,
    ) -> Result<(), ProjectError> {
        self.stage_and_publish(path, verify, |temporary, retain_staged| {
            check()?;
            if replace {
                fs::rename(temporary, path)?;
                *retain_staged = true;
            } else {
                fs::hard_link(temporary, path)?;
            }
            Ok(())
        })
    }

    fn stage_and_publish<T>(
        &self,
        path: &Path,
        verify: bool,
        publish: impl FnOnce(&Path, &mut bool) -> Result<T, ProjectError>,
    ) -> Result<T, ProjectError> {
        self.validate()?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let temporary = parent.join(format!(".scribbler-{}.tmp", Uuid::new_v4()));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let mut retain_staged = false;
        let result = (|| {
            let mut writer = BufWriter::new(file);
            serde_json::to_writer_pretty(
                &mut writer,
                &StoredProject {
                    version: FORMAT_VERSION,
                    project: self,
                },
            )?;
            writer.flush()?;
            writer.get_ref().sync_all()?;
            drop(writer);
            if verify {
                let reopened = Self::read(&temporary)?;
                if reopened != *self {
                    return Err(ProjectError::Invalid("staged project did not round-trip"));
                }
            }
            publish(&temporary, &mut retain_staged)
        })();
        if !retain_staged {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn siblings(&self, parent: Option<Uuid>) -> &[Item] {
        parent.map_or(self.items.as_slice(), |id| {
            &self.get(id).expect("selected item's parent").children
        })
    }

    fn siblings_mut(&mut self, parent: Option<Uuid>) -> &mut Vec<Item> {
        match parent {
            Some(id) => &mut self.get_mut(id).expect("selected item's parent").children,
            None => &mut self.items,
        }
    }

    fn sibling_selection(&self, ids: &[Uuid]) -> Option<(Option<Uuid>, Vec<usize>)> {
        let parent = parent_of(&self.items, *ids.first()?).map(|parent| parent.id);
        let selected: HashSet<_> = ids.iter().copied().collect();
        let indices: Vec<_> = self
            .siblings(parent)
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                (!item.kind.is_root() && selected.contains(&item.id)).then_some(index)
            })
            .collect();
        (indices.len() == ids.len() && selected.len() == ids.len()).then_some((parent, indices))
    }
}

pub struct DocumentDuplication {
    anchor: Uuid,
    parent: Option<Uuid>,
    sources: Vec<Uuid>,
    with_children: bool,
    total: usize,
    copied: usize,
    copies: Vec<Item>,
}

impl DocumentDuplication {
    pub fn total(&self) -> usize { self.total }
    pub fn copied(&self) -> usize { self.copied }
    pub fn complete(&self) -> bool { self.copies.len() == self.sources.len() }

    pub fn copy_next(&mut self, project: &Project) -> Result<(), ProjectError> {
        let Some(id) = self.sources.get(self.copies.len()) else { return Ok(()); };
        let original = project.get(*id).ok_or(ProjectError::Invalid("a source item is missing"))?;
        fn check_media(item: &Item, descendants: bool) -> io::Result<()> {
            if let Some(path) = item.linked_media() {
                fs::File::open(path)?;
            }
            if descendants {
                for child in &item.children {
                    check_media(child, true)?;
                }
            }
            Ok(())
        }
        check_media(original, self.with_children)?;
        let mut copy = original.clone();
        if !self.with_children {
            copy.children.clear();
        }
        copy.reidentify();
        self.copied += duplicate_tree_size(&copy);
        self.copies.push(copy);
        Ok(())
    }
}

fn duplicate_tree_size(item: &Item) -> usize {
    1 + item.children.iter().map(duplicate_tree_size).sum::<usize>()
}

fn next_duplicate_title(title: &str, titles: &mut HashSet<String>) -> Option<String> {
    let (base, mut number, width) = title.rsplit_once('-')
        .and_then(|(base, suffix)| {
            (suffix.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| suffix.parse::<u64>().ok().map(|number| (base, number, suffix.len())))
                .flatten()
        })
        .unwrap_or((title, 0, 0));
    loop {
        number = number.checked_add(1)?;
        let candidate = format!("{base}-{number:0width$}");
        if titles.insert(candidate.to_lowercase()) {
            return Some(candidate);
        }
    }
}

#[derive(Deserialize, Serialize)]
struct StoredProject<P> {
    version: u32,
    project: P,
}

#[derive(Debug)]
pub enum ProjectError {
    Io(io::Error),
    Json(serde_json::Error),
    UnsupportedVersion(u32),
    DestinationChanged,
    DestinationUnreadable(Box<Self>),
    Invalid(&'static str),
}

impl fmt::Display for ProjectError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(formatter),
            Self::Json(error) => error.fmt(formatter),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "Unsupported project version {version}")
            }
            Self::DestinationChanged => formatter.write_str("The destination changed on disk"),
            Self::DestinationUnreadable(error) => {
                write!(formatter, "Could not read the destination. {error}")
            }
            Self::Invalid(message) => write!(formatter, "Invalid project: {message}"),
        }
    }
}

impl Error for ProjectError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::DestinationUnreadable(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ProjectError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for ProjectError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

pub(crate) fn find(items: &[Item], id: Uuid) -> Option<&Item> {
    for item in items {
        if item.id == id {
            return Some(item);
        }
        if let Some(found) = find(&item.children, id) {
            return Some(found);
        }
    }
    None
}

fn find_mut(items: &mut [Item], id: Uuid) -> Option<&mut Item> {
    for item in items {
        if item.id == id {
            return Some(item);
        }
        if let Some(found) = find_mut(&mut item.children, id) {
            return Some(found);
        }
    }
    None
}

pub(crate) fn parent_of(items: &[Item], id: Uuid) -> Option<&Item> {
    for item in items {
        if item.children.iter().any(|child| child.id == id) {
            return Some(item);
        }
        if let Some(parent) = parent_of(&item.children, id) {
            return Some(parent);
        }
    }
    None
}

fn take_selected(siblings: &mut Vec<Item>, indices: &[usize]) -> Vec<Item> {
    let mut selected: Vec<_> = indices
        .iter()
        .rev()
        .map(|&index| siblings.remove(index))
        .collect();
    selected.reverse();
    selected
}

fn take_tree_items(items: &mut Vec<Item>, selected: &HashSet<Uuid>, result: &mut Vec<Item>) {
    for index in (0..items.len()).rev() {
        if selected.contains(&items[index].id) {
            result.push(items.remove(index));
        } else {
            take_tree_items(&mut items[index].children, selected, result);
        }
    }
}

fn can_copy_to_draft(item: &Item) -> bool {
    matches!(item.kind, Kind::Folder | Kind::Text)
        && !item.has_linked_media()
        && item.replaceable_media_kind().is_none()
        && item.children.iter().all(can_copy_to_draft)
}

fn collect_copy_items<'a>(
    items: &'a [Item],
    selected: &HashSet<Uuid>,
    with_children: bool,
    result: &mut Vec<&'a Item>,
) {
    for item in items {
        let selected_item = !item.kind.is_root() && selected.contains(&item.id);
        if selected_item {
            result.push(item);
        }
        if !selected_item || !with_children {
            collect_copy_items(&item.children, selected, with_children, result);
        }
    }
}

fn validate_items(
    items: &[Item],
    roots: bool,
    ids: &mut HashSet<Uuid>,
) -> Result<(), ProjectError> {
    for item in items {
        if !roots && item.kind.is_root() {
            return Err(ProjectError::Invalid("unexpected root kind"));
        }
        if !ids.insert(item.id) {
            return Err(ProjectError::Invalid("duplicate item identity"));
        }
        validate_items(&item.children, false, ids)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_card_image_fields_default_and_round_trip_independently() {
        let mut item = Item::new("Card", Kind::Text);
        let legacy = serde_json::to_value(&item).unwrap();
        assert!(legacy.get("card_image").is_none());
        assert!(legacy.get("show_card_image").is_none());
        assert_eq!(serde_json::from_value::<Item>(legacy).unwrap(), item);

        item.card_image = Some(Attachment {
            name: "card.PNG".into(),
            data_base64: "Y2FyZA==".into(),
        });
        for visible in [false, true] {
            item.show_card_image = visible;
            let encoded = serde_json::to_vec(&item).unwrap();
            assert_eq!(serde_json::from_slice::<Item>(&encoded).unwrap(), item);
        }
    }

    #[test]
    fn copied_table_cell_links_and_notes_follow_their_project_copy() {
        use crate::{
            organization::ReferenceTarget,
            rich_text::{AnnotationKind, CharacterFormat, FormatSpan},
        };

        fn cell(item: &Item) -> &RichText {
            item.rich_text.as_ref().unwrap().tables()[0]
                .cell_formatting(0, 0)
                .unwrap()
        }

        let mut source = Project::new("Source");
        let draft = source.items[0].id;
        let document = source.items[0].children[0].id;
        let target = Item::new("Link target", Kind::Text);
        let target_id = target.id;
        assert!(source.insert(target, draft, None));

        let content = "Link and note";
        let mut formatting = RichText::from_spans(
            content,
            vec![FormatSpan {
                range: 0..4,
                format: CharacterFormat {
                    bold: true,
                    ..Default::default()
                },
            }],
        );
        assert!(formatting.set_link(content, 0..4, ReferenceTarget::Item(target_id)));
        let note_id = formatting
            .add_annotation(content, 9..13, AnnotationKind::Comment, "Cell note")
            .unwrap();
        let rich = source
            .get_mut(document)
            .unwrap()
            .rich_text
            .get_or_insert_with(Default::default);
        let table = rich.insert_table(1, 1).unwrap();
        let table = rich.table_mut(table).unwrap();
        assert!(table.set_cell(0, 0, content));
        assert!(table.set_cell_formatting(0, 0, formatting));

        let mut destination = Project::new("Destination");
        let mut note_ids = vec![note_id];
        for _ in 0..2 {
            let folder = destination.import_project(&source).unwrap();
            let copied_draft = &destination.get(folder).unwrap().children[0];
            let copied_cell = cell(&copied_draft.children[0]);
            assert_eq!(
                copied_cell.links()[0].target,
                ReferenceTarget::Item(copied_draft.children[1].id)
            );
            assert!(copied_cell.format_at(0).bold);
            let note = &copied_cell.annotations()[0];
            assert_eq!(note.body, "Cell note");
            assert!(!note_ids.contains(&note.id));
            note_ids.push(note.id);
        }

        let copied = destination
            .copy_from_project(
                &source,
                &[document, target_id],
                destination.items[0].id,
                None,
            )
            .unwrap();
        assert_eq!(
            cell(destination.get(copied[0]).unwrap()).links()[0].target,
            ReferenceTarget::Item(copied[1])
        );
        let original = cell(source.get(document).unwrap());
        assert_eq!(original.links()[0].target, ReferenceTarget::Item(target_id));
        assert_eq!(original.annotations()[0].id, note_id);
    }

    #[test]
    fn native_reopen_normalizes_table_cell_formatting() {
        use serde_json::json;

        let mut project = Project::new("Table formatting");
        let item = &mut project.items[0].children[0];
        let document = item.id;
        let rich = item.rich_text.get_or_insert_with(Default::default);
        let table = rich.insert_table(2, 2).unwrap();
        let table = rich.table_mut(table).unwrap();
        table.set_cell(0, 0, "éA");
        table.set_cell(1, 1, "B");
        assert!(table.merge_horizontal(0, 0, 2));
        item.text_snapshots.push(item.snapshot("Saved table"));
        let mut native = serde_json::to_value(StoredProject {
            version: FORMAT_VERSION,
            project,
        })
        .unwrap();
        let nested_table = json!({
            "id": Uuid::new_v4(),
            "columns": 1,
            "rows": [["😀"]],
            "cell_formatting": [{"row": 0, "column": 0, "rich": {
                "spans": [{"range": {"start": 1, "end": 4}, "format": {"bold": true}}]
            }}]
        });
        native["project"]["items"][0]["children"][0]["rich_text"]["tables"][0]["cell_formatting"] = json!([
            {"row": 1, "column": 1, "rich": {
                "spans": [{"range": {"start": 0, "end": 1}, "format": {"underline": true}}]
            }},
            {"row": 0, "column": 1, "rich": {
                "paragraph_styles": [{"start": 0, "format": {"alignment": "right"}}]
            }},
            {"row": 9, "column": 0, "rich": {
                "paragraph_styles": [{"start": 0, "format": {"alignment": "right"}}]
            }},
            {"row": 0, "column": 0, "rich": {
                "spans": [
                    {"range": {"start": 1, "end": 2}, "format": {"italic": true}},
                    {"range": {"start": 2, "end": 3}, "format": {"bold": true}},
                    {"range": {"start": 3, "end": 99}, "format": {"italic": true}}
                ],
                "tables": [nested_table]
            }},
            {"row": 0, "column": 0, "rich": {
                "spans": [{"range": {"start": 0, "end": 3}, "format": {"italic": true}}]
            }}
        ]);

        let encoded = serde_json::to_vec(&native).unwrap();
        let (reopened, _) = Project::read_document(encoded.as_slice()).unwrap();
        let rich = reopened.get(document).unwrap().rich_text.as_ref().unwrap();
        let table = &rich.tables()[0];
        let first = table.cell_formatting(0, 0).unwrap();
        assert_eq!(first.spans().len(), 1);
        assert_eq!(first.spans()[0].range, 2..3);
        assert!(first.format_at(2).bold);
        assert!(first.tables()[0].cell_formatting(0, 0).is_none());
        assert!(table.cell_formatting(0, 1).is_none());
        assert!(table.cell_formatting(9, 0).is_none());
        assert!(table.cell_formatting(1, 1).unwrap().format_at(0).underline);

        let encoded = serde_json::to_value(rich).unwrap();
        let records = encoded["tables"][0]["cell_formatting"].as_array().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["row"], 0);
        assert_eq!(records[1]["row"], 1);
    }

    #[test]
    fn playback_positions_survive_native_storage_independently() {
        let mut project = Project::new("Playback");
        let research = project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Research)
            .unwrap();
        let first = Item::new("First Clip", Kind::Text);
        let second = Item::new("Second Clip", Kind::Text);
        let ids = [first.id, second.id];
        research.children.extend([first, second]);
        project
            .playback_positions_ms
            .extend([(ids[0], 5800), (ids[1], 8400)]);

        let encoded = serde_json::to_vec(&project).unwrap();
        let reopened: Project = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(reopened.playback_positions_ms.get(&ids[0]), Some(&5800));
        assert_eq!(reopened.playback_positions_ms.get(&ids[1]), Some(&8400));
        assert!(
            Project::from_template("New Project", &reopened)
                .playback_positions_ms
                .is_empty()
        );

        let mut legacy = serde_json::to_value(&project).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("playback_positions_ms");
        let reopened: Project = serde_json::from_value(legacy).unwrap();
        assert!(reopened.playback_positions_ms.is_empty());
    }

    #[test]
    fn item_dates_initialize_together_and_modify_independently() {
        let mut item = Item::new("Draft", Kind::Text);
        assert!(item.created_at.is_some());
        assert_eq!(item.created_at, item.modified_at);
        let created = ItemTimestamp::Imported("2024-03-02 10:11:12 +0200".into());
        item.created_at = Some(created.clone());
        item.modified_at = Some(created.clone());
        item.mark_modified();
        assert_eq!(item.created_at, Some(created));
        assert!(matches!(
            item.modified_at,
            Some(ItemTimestamp::UnixTime { .. })
        ));
        let json = serde_json::to_vec(&item).unwrap();
        assert_eq!(serde_json::from_slice::<Item>(&json).unwrap(), item);

        let legacy = format!(
            r#"{{"id":"{}","title":"Legacy","text":"","kind":"text","children":[],"included":true}}"#,
            Uuid::new_v4()
        );
        let legacy: Item = serde_json::from_str(&legacy).unwrap();
        assert!(legacy.created_at.is_none() && legacy.modified_at.is_none());
    }
    use serde_json::json;
    use std::path::PathBuf;

    #[test]
    fn managed_media_replacement_preserves_item_and_links_through_save() {
        use crate::{metadata::FieldValue, organization::ReferenceTarget, rich_text::RichText};

        let directory = TestDirectory::new();
        let original = directory.0.join("original.png");
        let updated = directory.0.join("replacement.JPEG");
        for (path, color) in [(&original, [255u8, 0, 0]), (&updated, [0, 255, 0])] {
            image::RgbImage::from_pixel(4, 4, image::Rgb(color))
                .save(path)
                .unwrap();
        }
        let mut media = crate::interchange::import_file(&original).unwrap();
        media.title = "Cover image".into();
        media.synopsis = Some("Current cover".into());
        media.notes = Some("Review print colors".into());
        media.label = Some("Artwork".into());
        media
            .metadata
            .custom
            .insert(Uuid::new_v4(), FieldValue::Checkbox(true));
        let id = media.id;
        let mut project = Project::new("Research");
        let research = project.items[1].id;
        assert!(project.insert(media, research, None));
        let incoming = &mut project.items[0].children[0];
        incoming.text = "Cover".into();
        let mut rich = RichText::default();
        assert!(rich.set_link(&incoming.text, 0..5, ReferenceTarget::Item(id)));
        incoming.rich_text = Some(rich);
        let mut expected = project.clone();
        expected.get_mut(id).unwrap().attachments = crate::interchange::import_file(&updated)
            .unwrap()
            .attachments;

        let media = project.get_mut(id).unwrap();
        assert_eq!(
            media.replaceable_media_kind(),
            Some(ResearchMediaKind::Image)
        );
        assert!(media.replace_research_media(&updated).unwrap());
        assert!(!media.replace_research_media(&updated).unwrap());
        assert_eq!(project, expected);
        let native = directory.0.join("Project.scbr");
        project.write_new(&native).unwrap();
        assert_eq!(Project::read(&native).unwrap(), expected);
    }

    #[test]
    fn managed_media_replacement_rejects_wrong_category_and_unavailable_sources() {
        let directory = TestDirectory::new();
        let original = directory.0.join("original.png");
        image::RgbImage::new(4, 4).save(&original).unwrap();
        let pdf = directory.0.join("reference.pdf");
        fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let plain = directory.0.join("notes.txt");
        fs::write(&plain, b"A plain note.").unwrap();
        let misleading = directory.0.join("mistitled.jpg");
        fs::copy(&pdf, &misleading).unwrap();
        let corrupt = directory.0.join("truncated.png");
        fs::write(&corrupt, b"\x89PNG\r\n\x1a\n").unwrap();
        let folder = directory.0.join("folder.png");
        fs::create_dir(&folder).unwrap();
        let mut media = crate::interchange::import_file(&original).unwrap();
        let original_media = media.clone();
        for rejected in [
            pdf,
            plain,
            misleading,
            corrupt,
            folder,
            directory.0.join("missing.png"),
        ] {
            assert!(
                media.replace_research_media(&rejected).is_err(),
                "{}",
                rejected.display()
            );
            assert_eq!(media, original_media);
        }

        let mut linked = media.clone();
        linked.external_media = Some(original);
        let mut native_text = Item::new("Manuscript", Kind::Text);
        native_text.text = "A writing item".into();
        native_text.attachments.clone_from(&media.attachments);
        for item in [
            linked,
            native_text,
            Item::new("Empty text", Kind::Text),
            Item::new("Folder", Kind::Folder),
        ] {
            assert!(item.replaceable_media_kind().is_none());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn managed_media_replacement_updates_pdf_on_reopen() {
        let directory = TestDirectory::new();
        let original = directory.0.join("original.pdf");
        let updated = directory.0.join("updated.pdf");
        crate::print::write_pdf(&["Prior material"], &original).unwrap();
        crate::print::write_pdf(&["Updated material"], &updated).unwrap();
        let media = crate::interchange::import_file(&original).unwrap();
        let id = media.id;
        let mut project = Project::new("Research");
        let research = project.items[1].id;
        assert!(project.insert(media, research, None));
        let native = directory.0.join("Project.scbr");
        project.write_new(&native).unwrap();

        let item = project.get_mut(id).unwrap();
        assert_eq!(item.replaceable_media_kind(), Some(ResearchMediaKind::Pdf));
        assert!(item.replace_research_media(&updated).unwrap());
        project.write(&native).unwrap();
        let reopened = Project::read(&native).unwrap();
        assert_eq!(reopened, project);
        let attachment = &reopened.get(id).unwrap().attachments[0];
        assert_eq!(attachment.name, "updated.pdf");
        let data = STANDARD.decode(&attachment.data_base64).unwrap();
        assert_eq!(data, fs::read(updated).unwrap());
        assert_ne!(data, fs::read(original).unwrap());
    }

    #[test]
    fn blank_project_and_relative_creation() {
        let mut project = Project::new("Blank");
        let draft = project.items[0].id;
        let initial = project.items[0].children[0].id;
        assert_eq!(project.items.len(), 3);
        assert_eq!(project.get(initial).unwrap().kind, Kind::Text);
        assert!(project.get(initial).unwrap().included);

        let added = project
            .add_relative(Item::new("Untitled", Kind::Text), Some(draft))
            .unwrap();
        project.get_mut(added).unwrap().title = "Confirmed".into();
        let children = &project.get(draft).unwrap().children;
        assert_eq!(children[0].id, initial);
        assert_eq!(children[1].id, added);
        assert_eq!(children[1].title, "Confirmed");
        assert!(children[1].text.is_empty() && children[1].included);

        let template = Project::from_template("From template", &project);
        assert_eq!(template.items[0].children[1].title, "Confirmed");
        assert_ne!(template.id, project.id);
        assert_ne!(template.items[0].children[1].id, added);
    }

    #[test]
    fn filing_mixed_branches_preserves_order_and_rejects_cycles() {
        let mut project = Project::new("Filing");
        let first = project.items[0].children[0].id;
        let research = project.items[1].id;
        let second = project
            .add_relative(Item::new("Second", Kind::Text), Some(research))
            .unwrap();
        let nested = Item::new("Nested", Kind::Text);
        let nested_id = nested.id;
        assert!(project.insert(nested, first, None));
        let before = project.clone();
        assert!(!project.file_items(&[first, second], nested_id));
        assert_eq!(project, before);

        let copies = project
            .copy_into(&[second, nested_id, first], research, None)
            .unwrap();
        assert_eq!(copies.len(), 2);
        assert_ne!(copies[0], first);
        assert_eq!(project.get(copies[0]).unwrap().children.len(), 1);
        assert!(project.file_items(&[second, nested_id, first], research));
        let children = &project.get(research).unwrap().children;
        assert_eq!(
            children.iter().map(|item| item.id).collect::<Vec<_>>(),
            [copies[0], copies[1], first, second]
        );
        assert_eq!(project.get(first).unwrap().children[0].id, nested_id);
        assert!(project.file_items_beside(&[second, first], copies[0], false));
        let children = &project.get(research).unwrap().children;
        assert_eq!(
            children.iter().map(|item| item.id).collect::<Vec<_>>(),
            [first, second, copies[0], copies[1]]
        );
        assert!(project.file_items_beside(&[first], copies[1], true));
        assert_eq!(
            project.get(research).unwrap().children.last().unwrap().id,
            first
        );
        assert!(project.validate().is_ok());
    }

    #[test]
    fn indent_and_outdent_gather_siblings_in_binder_order() {
        let mut project = Project::new("Moves");
        let draft = project.items[0].id;
        let host = project.items[0].children[0].id;
        let ids: Vec<_> = ["First", "Unselected", "Last"]
            .into_iter()
            .map(|title| {
                let item = Item::new(title, Kind::Text);
                let id = item.id;
                assert!(project.insert(item, draft, None));
                id
            })
            .collect();
        let selected = [ids[2], ids[0]];
        assert!(project.indent_items(&selected));
        assert_eq!(
            project
                .get(host)
                .unwrap()
                .children
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>(),
            [ids[0], ids[2]]
        );
        assert!(!project.indent_items(&[host, ids[0]]));
        assert!(project.outdent_items(&selected));
        assert_eq!(
            project.items[0]
                .children
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>(),
            [host, ids[0], ids[2], ids[1]]
        );
        assert!(project.outdent_items(&selected));
        assert_eq!(project.items[1].id, ids[0]);
        assert_eq!(project.items[2].id, ids[2]);
        assert!(project.validate().is_ok());
    }

    #[test]
    fn moves_preserve_subtrees_and_reject_invalid_selections_atomically() {
        let mut project = Project::new("Moves");
        let draft = project.items[0].id;
        let research = project.items[1].id;
        let first = project.items[0].children[0].id;
        let mut folder = Item::new("Folder", Kind::Folder);
        let child = Item::new("Nested", Kind::Text);
        let nested = child.id;
        folder.children.push(child);
        let second = project.add_relative(folder, Some(draft)).unwrap();
        let third = project
            .add_relative(Item::new("Third", Kind::Text), Some(draft))
            .unwrap();

        let original = project.clone();
        assert!(!project.move_by(&[first, second], -1));
        assert!(!project.move_by(&[second, third], 1));
        assert!(!project.move_into(&[second], nested, None));
        assert!(!project.move_into(&[second, nested], research, None));
        assert!(!project.move_into(&[second, second], research, None));
        assert_eq!(project, original);

        assert!(project.move_by(&[second, first], 1));
        assert!(project.move_into(&[third], draft, Some(2)));
        assert!(project.move_into(&[second, first], research, None));
        assert_eq!(project.get(draft).unwrap().children[0].id, third);
        let moved = &project.get(research).unwrap().children;
        assert_eq!(moved[0].id, first);
        assert_eq!(moved[1].id, second);
        assert_eq!(moved[1].children[0].id, nested);
    }

    #[test]
    fn document_split_combined_editing_a01_placement_survives_reopen() {
        let mut project = Project::new("Split");
        let draft = &mut project.items[0];
        let mut source = Item::new("Scene", Kind::Text);
        source.text = "First.Second".into();
        let source_id = source.id;
        let before = Item::new("Before", Kind::Text);
        let after = Item::new("After", Kind::Text);
        let expected_neighbors = (before.id, after.id);
        draft.children = vec![before, source, after];

        let suffix_id = project.split_text(source_id, 6..6, false).unwrap();
        let dir = TestDirectory::new();
        let path = dir.0.join("split.scribbler");
        project.write(&path).unwrap();
        let reopened = Project::read(path).unwrap();
        let children = &reopened.items[0].children;
        assert_eq!(
            children.iter().map(|item| item.id).collect::<Vec<_>>(),
            [
                expected_neighbors.0,
                source_id,
                suffix_id,
                expected_neighbors.1
            ]
        );
        assert_eq!(children[1].text, "First.");
        assert_eq!(children[2].text, "Second");
        assert!(children[2].created_at.is_some());
    }

    #[test]
    fn document_split_ds_t02_partitions_rich_content_and_preserves_children() {
        use crate::rich_text::{FormatChange, RichText};
        let dir = TestDirectory::new();
        let path = dir.0.join("split.scribbler");
        for (prefix, expected_prefix) in [("First \t\n", "First"), (" \t\n", " \t\n")] {
            let mut project = Project::new("Split");
            let draft = project.items[0].id;
            let source_id = project.items[0].children[0].id;
            let first_child = Item::new("First child", Kind::Text);
            let second_child = Item::new("Second child", Kind::Text);
            let expected_children = [first_child.id, second_child.id];
            let source = project.get_mut(source_id).unwrap();
            source.children = vec![first_child, second_child];
            source.text = format!("{prefix}Second");
            let mut rich = RichText::default();
            let at = prefix.len();
            let end = source.text.len();
            assert!(rich.apply(&source.text, 0..end, FormatChange::Bold(true)));
            for range in [0..1, at..end] {
                assert!(rich.set_link(&source.text, range, ReferenceTarget::Item(draft)));
            }
            source.rich_text = Some(rich);

            let suffix_id = project.split_text(source_id, at..at, false).unwrap();
            project.write(&path).unwrap();
            let reopened = Project::read(&path).unwrap();
            for checked in [&project, &reopened] {
                let source = checked.get(source_id).unwrap();
                assert_eq!(
                    source
                        .children
                        .iter()
                        .map(|item| item.id)
                        .collect::<Vec<_>>(),
                    [suffix_id, expected_children[0], expected_children[1]]
                );
                let suffix = checked.get(suffix_id).unwrap();
                for (item, body, link) in
                    [(source, expected_prefix, 0..1), (suffix, "Second", 0..6)]
                {
                    assert_eq!(item.text, body);
                    let rich = item.rich_text.as_ref().unwrap();
                    assert_eq!(rich.spans()[0].range, 0..body.len());
                    assert_eq!(rich.links()[0].range, link);
                    assert_eq!(rich.links()[0].target, ReferenceTarget::Item(draft));
                }
            }
        }
    }

    #[test]
    fn document_split_ds_t04_checks_utf16_endpoints_and_unavailable_source() {
        let mut project = Project::new("Split");
        let source = project.items[0].children[0].id;
        let unavailable = project.items[0].id;
        for use_title in [false, true] {
            let before = project.clone();
            assert_eq!(project.split_text(source, 0..0, use_title), None);
            assert_eq!(project.split_text(unavailable, 1..2, use_title), None);
            assert_eq!(project, before);
        }
        let text = format!("A{}BZ", "😀".repeat(250));
        let end = text.len();
        project.get_mut(source).unwrap().text = text;
        let before = project.clone();
        for (range, use_title) in [
            (0..0, false),
            (end..end, false),
            (1..end, false),
            (0..1, true),
            (1..1, true),
            (end..end, true),
            (1..end - 1, true),
        ] {
            assert_eq!(project.split_text(source, range, use_title), None);
            assert_eq!(project, before);
        }
        assert!(project.split_text(source, 1..end - 2, true).is_some());
        let mut project = before;
        project.get_mut(source).unwrap().text = "AB".into();
        assert!(project.split_text(source, 1..2, true).is_some());
    }

    #[test]
    fn document_split_ds_t05_preserves_and_copies_metadata_independently() {
        use crate::{
            compile::{CompileFormat, CompileSettings, SectionLayout},
            metadata::FieldValue,
            organization::Organization,
            progress::{DocumentTarget, DocumentTargetUnit, WritingProgress},
        };
        let mut project = Project::new("Split");
        let source = &mut project.items[0].children[0];
        let id = source.id;
        source.title = "Metadata".into();
        source.text = "PrefixSuffix".into();
        source.synopsis = Some("Synopsis".into());
        source.notes = Some("Notes".into());
        source.text_snapshots.push(source.snapshot("History"));
        source.label = Some("Label".into());
        source.icon = Some(DocumentIcon::Flag);
        source.included = false;
        let label_id = Uuid::new_v4();
        source.metadata.label = Some(label_id);
        let field = Uuid::new_v4();
        source
            .metadata
            .custom
            .insert(field, FieldValue::Text("Value".into()));
        let mut organization = Organization::default();
        let keyword = organization.create_keyword("Keyword");
        organization.assign_keyword(id, keyword).unwrap();
        let bookmark = organization
            .add_bookmark(Some(id), "Self", ReferenceTarget::Item(id))
            .unwrap();
        project.organization_state = Some(organization);
        let mut compile = CompileSettings::default();
        compile.set_item_layout(id, Some(SectionLayout::TitleAndText));
        compile.format = CompileFormat::Odt;
        compile.set_item_layout(id, Some(SectionLayout::TextAndNotes));
        project.compile_settings = Some(compile);
        let goal = DocumentTarget {
            goal: 300,
            unit: DocumentTargetUnit::Characters,
            minimum: 150,
            allowance: 25,
            show_allowance: true,
            show_overrun: true,
            notify: true,
        };
        let mut progress = WritingProgress::default();
        progress.set_document_target(id, goal);
        project.targets = Some(progress);
        let suffix = project.split_text(id, 6..6, false).unwrap();

        let dir = TestDirectory::new();
        let path = dir.0.join("split.scribbler");
        project.write(&path).unwrap();
        let reopened = Project::read(path).unwrap();
        for checked in [&project, &reopened] {
            let source = checked.get(id).unwrap();
            let later = checked.get(suffix).unwrap();
            assert_eq!(source.synopsis.as_deref(), Some("Synopsis"));
            assert_eq!(source.notes.as_deref(), Some("Notes"));
            assert_eq!(source.text_snapshots.len(), 1);
            assert_eq!(source.text, "Prefix");
            assert_eq!(later.text, "Suffix");
            assert_eq!(later.synopsis, None);
            assert_eq!(later.notes, None);
            assert!(later.text_snapshots.is_empty());
            assert_eq!(later.label.as_deref(), Some("Label"));
            assert_eq!(later.metadata.label, Some(label_id));
            assert_eq!(
                later.metadata.custom[&field],
                FieldValue::Text("Value".into())
            );
            assert_eq!(later.icon, Some(DocumentIcon::Flag));
            assert!(!later.included);
            let organization = checked.organization_state.as_ref().unwrap();
            assert_eq!(
                organization.item_keywords(suffix).next().unwrap().id,
                keyword
            );
            let copied = organization.bookmarks_for(Some(suffix)).next().unwrap();
            assert_ne!(copied.id, bookmark);
            assert_eq!(copied.title, "Self");
            assert_eq!(copied.target, ReferenceTarget::Item(id));
            let mut compile = checked.compile_settings.clone().unwrap();
            assert_eq!(
                compile.item_layout(suffix),
                Some(SectionLayout::TextAndNotes)
            );
            compile.format = CompileSettings::default().format;
            assert_eq!(
                compile.item_layout(suffix),
                Some(SectionLayout::TitleAndText)
            );
            assert_eq!(
                checked.targets.as_ref().unwrap().document_target(suffix),
                goal
            );
        }
    }

    #[test]
    fn split_preserves_utf8_text_order_and_partitions_formatting() {
        use crate::rich_text::{AnnotationKind, FormatChange, RichText};

        let mut project = Project::new("Split");
        let draft = project.items[0].id;
        let first = project.items[0].children[0].id;
        let text = "Å🔭alpha";
        let split = "Å🔭".len();
        let item = project.get_mut(first).unwrap();
        item.text = text.into();
        item.notes = Some("Original notes".into());
        item.included = false;
        let mut rich = RichText::default();
        assert!(rich.apply(text, 0..text.len(), FormatChange::Bold(true)));
        let annotation = rich
            .add_annotation(text, 0..text.len(), AnnotationKind::Comment, "Across split")
            .unwrap();
        let table = rich.insert_table(1, 1).unwrap();
        item.rich_text = Some(rich);

        let original = project.clone();
        assert_eq!(project.split_text(first, 1..1, false), None);
        assert_eq!(project, original);
        let second = project.split_text(first, split..text.len(), true).unwrap();
        let siblings = &project.get(draft).unwrap().children;
        assert_eq!(siblings[0].id, first);
        assert_eq!(siblings[1].id, second);
        assert_eq!(siblings[1].title, "alpha");
        assert_eq!(siblings[0].text, "Å🔭");
        assert_eq!(siblings[1].text, "alpha");
        assert_eq!(siblings[0].notes.as_deref(), Some("Original notes"));
        assert!(!siblings[1].included);
        let leading = siblings[0].rich_text.as_ref().unwrap();
        let trailing = siblings[1].rich_text.as_ref().unwrap();
        assert_eq!(leading.spans()[0].range, 0..split);
        assert_eq!(trailing.spans()[0].range, 0..5);
        assert_eq!(leading.annotations()[0].id, annotation);
        assert_ne!(trailing.annotations()[0].id, annotation);
        assert_eq!(leading.tables()[0].id, table);
        assert!(trailing.tables().is_empty());
        assert!(project.validate().is_ok());
    }

    #[test]
    fn merge_orders_siblings_and_keeps_source_documents_recoverable() {
        use crate::rich_text::{FormatChange, RichText};

        let mut project = Project::new("Merge");
        let draft = project.items[0].id;
        let first = project.items[0].children[0].id;
        project.get_mut(first).unwrap().text = "First 🔭".into();
        let unrelated = project
            .add_relative(Item::new("Other", Kind::Text), Some(first))
            .unwrap();
        let mut trailing = Item::new("Trailing", Kind::Text);
        let second = trailing.id;
        trailing.text = "Later".into();
        trailing.notes = Some("Source notes".into());
        let mut styled = RichText::default();
        assert!(styled.apply("Later", 0..5, FormatChange::Italic(true)));
        trailing.rich_text = Some(styled);
        assert!(project.insert(trailing, draft, None));
        let original = project.clone();

        assert_eq!(project.merge_text(&[first, first]), None);
        assert_eq!(project.merge_text(&[draft, second]), None);
        assert_eq!(project, original);
        assert_eq!(project.merge_text(&[second, first]), Some(first));
        let children = &project.get(draft).unwrap().children;
        assert_eq!(
            children.iter().map(|item| item.id).collect::<Vec<_>>(),
            [first, unrelated]
        );
        assert_eq!(children[0].text, "First 🔭\n\nLater");
        let format = children[0].rich_text.as_ref().unwrap();
        let start = "First 🔭\n\n".len();
        assert!(!format.format_at(start - 1).italic);
        assert!(format.format_at(start).italic);
        let trash = project
            .items
            .iter()
            .find(|item| item.kind == Kind::Trash)
            .unwrap();
        assert_eq!(trash.children[0], *original.get(second).unwrap());
        assert!(project.validate().is_ok());
    }

    #[test]
    fn ungroup_keeps_container_and_moves_children_after_it() {
        let mut project = Project::new("Grouping");
        let draft = project.items[0].id;
        let first = project.items[0].children[0].id;
        let second = project
            .add_relative(Item::new("Second", Kind::Text), Some(first))
            .unwrap();
        let folder = project.group(&[second, first], "Group").unwrap();
        project.get_mut(folder).unwrap().notes = Some("Keep this".into());

        assert!(project.ungroup(folder));
        let items = &project.get(draft).unwrap().children;
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            [folder, first, second]
        );
        assert!(items[0].children.is_empty());
        assert_eq!(items[0].notes.as_deref(), Some("Keep this"));
        assert!(!project.ungroup(folder));
        assert!(!project.ungroup(draft));
        assert!(project.validate().is_ok());
    }

    #[test]
    fn grouping_copy_conversion_and_trash() {
        let mut project = Project::new("Trash");
        let research = project.items[1].id;
        let trash = project.items[2].id;
        let initial = project.items[0].children[0].id;
        let second = project
            .add_relative(Item::new("Second", Kind::Text), Some(initial))
            .unwrap();
        let group = project.group(&[second, initial], "Group").unwrap();
        assert_eq!(project.get(group).unwrap().children[0].id, initial);
        assert!(project.convert(group, Kind::Text));
        assert!(!project.convert(group, Kind::Trash));
        let copied = project.copy_into(&[group], research, None).unwrap()[0];
        assert_ne!(copied, group);
        assert_ne!(project.get(copied).unwrap().children[0].id, initial);
        assert!(project.trash(&[group]));
        assert_eq!(project.get(trash).unwrap().children[0].id, group);
        assert!(project.get(initial).is_some());
        assert!(project.empty_trash());
        assert!(project.get(initial).is_none());
        assert!(project.get(copied).is_some());
    }

    #[test]
    fn binder_duplicate_supports_nested_and_shallow_copies() {
        let mut project = Project::new("Scene");
        let draft = project.items[0].id;
        let mut folder = Item::new("Scene-5", Kind::Folder);
        folder.binder_separator = true;
        folder.children.push(Item::new("Notes", Kind::Text));
        let original = folder.id;
        let original_child = folder.children[0].id;
        assert!(project.insert(folder, draft, None));
        assert!(project.insert(Item::new("Scene-6", Kind::Folder), draft, None));

        let nested = project.duplicate_item(original, true).unwrap();
        let shallow = project.duplicate_item(original, false).unwrap();
        let children = &project.get(draft).unwrap().children;
        assert_eq!(children[2].id, shallow);
        assert_eq!(children[2].title, "Scene-5");
        assert!(children[2].children.is_empty());
        assert_eq!(children[3].id, nested);
        assert_eq!(children[3].title, "Scene-7");
        assert!(children[2].binder_separator && children[3].binder_separator);
        assert_eq!(children[3].children[0].title, "Notes");
        assert_ne!(children[3].children[0].id, original_child);
        assert!(project.duplicate_item(draft, true).is_none());
        assert!(project.validate().is_ok());
    }

    #[test]
    fn cross_project_binder_drop_accepts_matching_ids_in_an_independent_copy() {
        let mut source = Project::new("Source");
        let mut folder = Item::new("Shared folder", Kind::Folder);
        let folder_id = folder.id;
        let text = Item::new("Shared child", Kind::Text);
        let child_id = text.id;
        folder.children.push(text);
        source.items[1].children.push(folder);
        let mut destination = source.clone();
        let copied = destination
            .copy_cross_project_binder_drop(
                &source,
                &[folder_id],
                CrossProjectBinderTarget::Into(child_id),
            )
            .unwrap();

        assert!(source.get(child_id).unwrap().children.is_empty());
        let nested = &destination.get(child_id).unwrap().children[0];
        assert_eq!(nested.id, copied[0]);
        assert_ne!(nested.id, folder_id);
        assert_ne!(nested.children[0].id, child_id);
    }

    #[test]
    fn cross_project_copy_beside_inserts_fresh_subtrees_in_binder_order() {
        let mut source = Project::new("Source");
        let source_draft = &mut source.items[0];
        source_draft.children = ["A", "B", "C", "D"]
            .map(|title| {
                let mut item = Item::new(title, Kind::Text);
                item.text = format!("{title} body");
                item
            })
            .into();
        let mut child = Item::new("Nested", Kind::Text);
        child.text = "Nested body".into();
        let original_child = child.id;
        source_draft.children[1].children.push(child);
        let original_b = source_draft.children[1].id;
        let original_d = source_draft.children[3].id;
        let original_source = source.clone();

        let mut destination = Project::new("Destination");
        let research = destination.items[1].id;
        let mut folder = Item::new("Destination folder", Kind::Folder);
        let folder_id = folder.id;
        folder.children = ["Before", "After"]
            .map(|title| Item::new(title, Kind::Text))
            .into();
        let before = folder.children[0].id;
        let after = folder.children[1].id;
        assert!(destination.insert(folder, research, None));

        for (anchor, insert_after) in [(before, true), (after, false)] {
            let mut destination = destination.clone();
            let copied = destination
                .copy_from_project_beside(&source, &[original_d, original_b], anchor, insert_after)
                .unwrap();
            let siblings = &destination.get(folder_id).unwrap().children;
            assert_eq!(
                siblings.iter().map(|item| item.id).collect::<Vec<_>>(),
                [before, copied[0], copied[1], after]
            );
            let b = &siblings[1];
            let d = &siblings[2];
            assert_eq!((b.title.as_str(), b.text.as_str()), ("B", "B body"));
            assert_eq!((d.title.as_str(), d.text.as_str()), ("D", "D body"));
            assert_eq!(b.children.len(), 1);
            let child = &b.children[0];
            assert_eq!(
                (child.title.as_str(), child.text.as_str()),
                ("Nested", "Nested body")
            );
            for id in [b.id, d.id, child.id] {
                assert!(![original_b, original_d, original_child].contains(&id));
            }
            assert!(destination.validate().is_ok());
        }
        assert_eq!(source, original_source);
    }

    #[test]
    fn cross_project_copy_remaps_only_links_to_copied_items() {
        use crate::{organization::ReferenceTarget, rich_text::RichText};

        let mut source = Project::new("Source");
        let first = source.items[0].children[0].id;
        let outside = source.items[1].id;
        let sibling = source
            .add_relative(Item::new("Other branch", Kind::Text), Some(outside))
            .unwrap();
        let item = source.get_mut(first).unwrap();
        item.text = "a b c d".into();
        let mut rich = RichText::default();
        let external = ReferenceTarget::External("https://example.com".into());
        for (offset, target) in [
            (0, ReferenceTarget::Item(first)),
            (2, ReferenceTarget::Item(sibling)),
            (4, ReferenceTarget::Item(outside)),
            (6, external.clone()),
        ] {
            assert!(rich.set_link(&item.text, offset..offset + 1, target));
        }
        item.rich_text = Some(rich);
        let organization = source
            .organization_state
            .get_or_insert_with(Default::default);
        for (owner, title, target) in [
            (Some(first), "Sibling", ReferenceTarget::Item(sibling)),
            (Some(first), "Outside", ReferenceTarget::Item(outside)),
            (Some(first), "Web", external.clone()),
            (None, "Project", ReferenceTarget::Item(sibling)),
        ] {
            organization.add_bookmark(owner, title, target).unwrap();
        }
        let keyword = organization.create_keyword("Plot");
        organization.assign_keyword(first, keyword).unwrap();
        let goal = crate::progress::Goal {
            amount: 500,
            unit: crate::progress::Unit::Words,
        };
        source
            .targets
            .get_or_insert_with(Default::default)
            .item_goals
            .insert(first, goal);

        let original = source.clone();

        let mut destination = Project::new("Destination");
        let parent = destination.items[0].id;
        let plot = destination
            .organization_state
            .get_or_insert_with(Default::default)
            .create_keyword("Plot");
        let ids = destination
            .copy_from_project(&source, &[sibling, first], parent, None)
            .unwrap();
        assert_ne!(ids[0], first);
        assert_ne!(ids[1], sibling);
        let links = destination
            .get(ids[0])
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap()
            .links();
        assert_eq!(
            links.iter().map(|link| &link.target).collect::<Vec<_>>(),
            [
                &ReferenceTarget::Item(ids[0]),
                &ReferenceTarget::Item(ids[1]),
                &ReferenceTarget::Item(outside),
                &external,
            ]
        );
        let organization = destination.organization_state.as_ref().unwrap();
        assert_eq!(organization.keywords().len(), 1);
        assert_eq!(organization.item_keywords(ids[0]).next().unwrap().id, plot);
        assert_eq!(organization.bookmarks_for(None).count(), 0);
        assert_eq!(
            organization
                .bookmarks_for(Some(ids[0]))
                .map(|bookmark| &bookmark.target)
                .collect::<Vec<_>>(),
            [&ReferenceTarget::Item(ids[1]), &external],
        );
        assert_eq!(
            destination
                .targets
                .as_ref()
                .unwrap()
                .item_goals
                .get(&ids[0]),
            Some(&goal)
        );
        assert_eq!(source, original);
        assert!(destination.validate().is_ok());
    }

    #[test]
    fn cross_project_copy_preserves_formatting_and_matches_style_identity() {
        use crate::rich_text::{CharacterFormat, RichText, StyleKind};

        let mut source = Project::new("Source");
        let mut destination = Project::new("Destination");
        let bold = CharacterFormat {
            bold: true,
            ..Default::default()
        };
        let italic = CharacterFormat {
            italic: true,
            ..Default::default()
        };
        let matched = source
            .formatting
            .save_style("Dialogue", StyleKind::Character, bold);
        let unmatched = source
            .formatting
            .save_style("Aside", StyleKind::Character, italic);
        let target = destination
            .formatting
            .save_style("Dialogue", StyleKind::Character, italic);
        destination
            .formatting
            .save_style("Aside", StyleKind::Paragraph, bold);
        let mut rich = RichText::default();
        assert!(
            source
                .formatting
                .apply_style(matched, &mut rich, "Ada aside", 0..3)
        );
        assert!(
            source
                .formatting
                .apply_style(unmatched, &mut rich, "Ada aside", 4..9)
        );
        let item = &mut source.items[0].children[0];
        item.text = "Ada aside".into();
        item.rich_text = Some(rich);
        item.text_snapshots.push(item.snapshot("Before copy"));
        let source_id = item.id;

        let copied = destination
            .copy_from_project(&source, &[source_id], destination.items[0].id, None)
            .unwrap()[0];
        let copied = destination.get(copied).unwrap();
        for rich in [&copied.rich_text, &copied.text_snapshots[0].rich_text] {
            let rich = rich.as_ref().unwrap();
            assert_eq!(
                rich.format_at(0),
                CharacterFormat {
                    named_style: Some(target),
                    ..bold
                }
            );
            assert_eq!(rich.format_at(4), italic);
        }
        assert_eq!(
            source
                .get(source_id)
                .unwrap()
                .rich_text
                .as_ref()
                .unwrap()
                .format_at(0)
                .named_style,
            Some(matched)
        );
    }

    #[test]
    fn json_save_copy_and_move_preserve_content() {
        let directory = TestDirectory::new();
        let original = directory.0.join("original.scribbler");
        let copy = directory.0.join("copy.scribbler");
        let moved = directory.0.join("moved.scribbler");
        let mut project = Project::new("Saved");
        project.items[0].children[0].text = "Alpha beta.".into();
        project.write(&original).unwrap();
        assert_eq!(Project::read(&original).unwrap(), project);
        project.write(&copy).unwrap();
        project.items[0].children[0].text = "Updated copy.".into();
        project.write(&copy).unwrap();
        fs::rename(copy, &moved).unwrap();
        assert_eq!(Project::read(moved).unwrap(), project);
        assert_eq!(
            Project::read(original).unwrap().items[0].children[0].text,
            "Alpha beta."
        );
    }

    #[test]
    fn direct_json_preserves_unknown_content_and_nullable_metadata() {
        let directory = TestDirectory::new();
        let path = directory.0.join("portable.scribbler");
        let project = Project::new("Portable");
        let mut data = serde_json::to_value(project).unwrap();
        data["configuration"] = json!({"export": [1, 2, 3]});
        let item = &mut data["items"][0]["children"][0];
        item["snapshots"] = json!([{"text": "Earlier version."}]);
        item["synopsis"] = json!(null);
        item["notes"] = json!("Some notes.");
        item["isExpanded"] = json!(false);
        fs::write(&path, serde_json::to_vec(&data).unwrap()).unwrap();

        let loaded = Project::read(&path).unwrap();
        let item = &loaded.items[0].children[0];
        assert!(!item.expanded);
        assert_eq!(item.synopsis, None);
        assert_eq!(item.notes.as_deref(), Some("Some notes."));
        loaded.write(&path).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["project"]["configuration"], data["configuration"]);
        assert_eq!(
            saved["project"]["items"][0]["children"][0]["snapshots"],
            data["items"][0]["children"][0]["snapshots"]
        );
    }

    #[test]
    fn invalid_save_does_not_replace_existing_project() {
        let directory = TestDirectory::new();
        let path = directory.0.join("valid.scribbler");
        let mut project = Project::new("Valid");
        project.write(&path).unwrap();
        let original = fs::read(&path).unwrap();
        project.items[1].id = project.items[0].id;
        assert!(matches!(
            project.write(&path),
            Err(ProjectError::Invalid(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), original);

        let mut data: serde_json::Value = serde_json::from_slice(&original).unwrap();
        data["version"] = json!(2);
        fs::write(&path, serde_json::to_vec(&data).unwrap()).unwrap();
        assert!(matches!(
            Project::read(&path),
            Err(ProjectError::UnsupportedVersion(2))
        ));
        fs::write(&path, b"unreadable").unwrap();
        assert!(matches!(Project::read(&path), Err(ProjectError::Json(_))));
    }

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("scribbler-test-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
#[path = "project/linked_note_tests.rs"]
mod linked_note_tests;
