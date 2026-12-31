use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fmt,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use uuid::Uuid;

use crate::{
    file_exchange::exchange_files,
    organization::{Collection, CollectionKind},
    project::{Item, ItemTimestamp, Project, Snapshot},
    project_search::search,
    rich_text::{AnnotationKind, RichText},
    scriptwriting::{ScriptDocument, ScriptFormat},
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum SyncScope {
    Writing,
    All,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum SyncFormat {
    PlainText,
    RichText,
    FinalDraft,
    Fountain,
}

impl SyncFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::PlainText => "txt",
            Self::RichText => "rtf",
            Self::FinalDraft => "fdx",
            Self::Fountain => "fountain",
        }
    }

    pub const ALL: [Self; 4] = [
        Self::PlainText,
        Self::RichText,
        Self::FinalDraft,
        Self::Fountain,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PlainText => "Plain Text",
            Self::RichText => "Rich Text (RTF)",
            Self::FinalDraft => "Final Draft (FDX)",
            Self::Fountain => "Fountain",
        }
    }

    pub fn custom_extension(self) -> bool {
        matches!(self, Self::PlainText | Self::Fountain)
    }

    fn creates_script(self) -> bool {
        matches!(self, Self::FinalDraft | Self::Fountain)
    }

    #[cfg(test)]
    fn read(
        self,
        path: &Path,
        project: Option<&Project>,
        omit_style_identities: bool,
    ) -> Result<(String, Option<RichText>), SyncError> {
        let decoded = self.decode(
            &fs::read(path)?,
            path,
            project,
            omit_style_identities,
            false,
        )?;
        Ok((decoded.text, decoded.rich))
    }

    fn decode(
        self,
        bytes: &[u8],
        path: &Path,
        project: Option<&Project>,
        omit_style_identities: bool,
        blank_lines: bool,
    ) -> Result<Decoded, SyncError> {
        let utf8 = || {
            std::str::from_utf8(bytes)
                .map(|text| text.strip_prefix('\u{feff}').unwrap_or(text))
                .map_err(|error| SyncError::Read(path.to_owned(), error.to_string()))
        };
        let (text, rich, script) = match self {
            Self::PlainText => {
                let normalized = utf8()?.replace("\r\n", "\n").replace('\r', "\n");
                let text = if blank_lines {
                    normalized.replace("\n\n", "\n")
                } else {
                    normalized
                };
                (text, None, None)
            }
            Self::RichText => {
                let (text, rich) = Self::decode_rtf(bytes, path, project, omit_style_identities)?;
                (text, rich, None)
            }
            Self::FinalDraft => {
                let item = crate::interchange::decode_sync_fdx(bytes)
                    .map_err(|error| SyncError::Read(path.to_owned(), error.to_string()))?;
                (item.text, item.rich_text, item.script)
            }
            Self::Fountain => {
                let (script, text, rich) = ScriptDocument::import_fountain(utf8()?);
                (text, Some(rich), Some(script))
            }
        };
        Ok(Decoded { text, rich, script })
    }

    fn decode_rtf(
        bytes: &[u8],
        path: &Path,
        project: Option<&Project>,
        omit_style_identities: bool,
    ) -> Result<(String, Option<RichText>), SyncError> {
        crate::interchange::decode_sync_rtf(bytes, project, omit_style_identities)
            .map_err(|error| SyncError::Read(path.to_owned(), error.to_string()))
    }

    #[cfg(test)]
    fn encode(
        self,
        text: &str,
        rich: Option<&RichText>,
        project: Option<&Project>,
        omit_style_identities: bool,
    ) -> io::Result<Vec<u8>> {
        self.encode_body(text, rich, None, project, omit_style_identities, false)
    }

    fn encode_body(
        self,
        text: &str,
        rich: Option<&RichText>,
        script: Option<&ScriptDocument>,
        project: Option<&Project>,
        omit_style_identities: bool,
        blank_lines: bool,
    ) -> io::Result<Vec<u8>> {
        match self {
            Self::PlainText if blank_lines => Ok(text.replace('\n', "\n\n").into_bytes()),
            Self::PlainText => Ok(text.as_bytes().to_vec()),
            Self::RichText => {
                crate::compile::encode_sync_rtf(text, rich, project, omit_style_identities)
            }
            Self::FinalDraft => Ok(crate::compile::final_draft::encode_sync_fdx(
                text, rich, script,
            )),
            Self::Fountain => Ok(script
                .map(|script| {
                    script.to_fountain_with_preserved(
                        text,
                        rich.map_or(&[], RichText::preserved_ranges),
                    )
                })
                .unwrap_or_else(|| text.to_owned())
                .into_bytes()),
        }
    }
}

struct Decoded {
    text: String,
    rich: Option<RichText>,
    script: Option<ScriptDocument>,
}

fn sync_script(item: Option<&Item>, project: Option<&Project>) -> Option<ScriptDocument> {
    let item = item?;
    let script = item.script.as_ref().filter(|script| script.enabled())?;
    let format = project
        .and_then(|project| project.script_format.as_ref())
        .unwrap_or_else(|| ScriptFormat::fallback_screenplay());
    Some(ScriptDocument::from_elements(
        crate::ebook::paragraph_starts(&item.text)
            .enumerate()
            .map(|(row, start)| script.formatted_kind(row, start, item.rich_text.as_ref(), format))
            .collect(),
    ))
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum SyncLocation {
    Writing,
    Research,
    Trash,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum FilenameLayout {
    #[default]
    Legacy,
    Decimal,
}

impl FilenameLayout {
    fn directory(self, location: SyncLocation) -> &'static str {
        match (self, location) {
            (Self::Legacy, SyncLocation::Writing) => "Writing",
            (Self::Legacy, SyncLocation::Research) => "Research",
            (Self::Legacy, SyncLocation::Trash) => "Archive",
            (Self::Decimal, SyncLocation::Writing) => "Draft",
            (Self::Decimal, SyncLocation::Research) => "Notes",
            (Self::Decimal, SyncLocation::Trash) => "Trashed Files",
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum FilenameAssociation {
    Legacy(Uuid),
    Decimal(u64),
}

impl FilenameAssociation {
    fn number(self) -> Option<u64> {
        match self {
            Self::Decimal(number) => Some(number),
            Self::Legacy(_) => None,
        }
    }

    fn owner(self, owners: &HashMap<u64, Uuid>) -> Option<Uuid> {
        match self {
            Self::Legacy(id) => Some(id),
            Self::Decimal(number) => owners.get(&number).copied(),
        }
    }
}

impl fmt::Display for FilenameAssociation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Legacy(id) => id.fmt(formatter),
            Self::Decimal(number) => number.fmt(formatter),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SyncConfig {
    pub destination: PathBuf,
    #[serde(default = "default_sync_enabled")]
    pub enabled: bool,
    pub scope: SyncScope,
    pub format: SyncFormat,
    // Old projects have a single format for both scopes.
    #[serde(default)]
    pub other_format: Option<SyncFormat>,
    #[serde(default = "default_extension")]
    pub draft_extension: String,
    #[serde(default = "default_extension")]
    pub other_extension: String,
    #[serde(default = "default_draft_enabled")]
    pub draft_enabled: bool,
    #[serde(default)]
    pub other_destination: Option<Uuid>,
    #[serde(default = "default_containers_only")]
    pub other_destination_containers_only: bool,
    #[serde(default)]
    pub collection_filter: bool,
    #[serde(default)]
    pub selected_collection: Option<Uuid>,
    pub numbered: bool,
    pub automatic: bool,
    pub snapshots: bool,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            destination: PathBuf::new(),
            enabled: true,
            scope: SyncScope::Writing,
            format: SyncFormat::RichText,
            other_format: None,
            draft_extension: default_extension(),
            other_extension: default_extension(),
            draft_enabled: true,
            other_destination: None,
            other_destination_containers_only: default_containers_only(),
            collection_filter: false,
            selected_collection: None,
            numbered: true,
            automatic: false,
            snapshots: true,
        }
    }
}

fn default_extension() -> String {
    "txt".into()
}

fn default_sync_enabled() -> bool {
    true
}

fn default_draft_enabled() -> bool {
    true
}

fn default_containers_only() -> bool {
    true
}

fn safe_extension(extension: &str) -> io::Result<&str> {
    let trimmed = extension.trim();
    let suffix = trimmed.strip_prefix('.').unwrap_or(trimmed);
    if (suffix.is_empty() && !trimmed.is_empty())
        || suffix.len() > 64
        || suffix
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || ".\\/:*?\"<>|".contains(ch))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Enter a file extension without spaces, path separators, or filename punctuation.",
        ));
    }
    Ok(suffix)
}

impl SyncConfig {
    pub fn eligible_collections(project: &Project) -> impl Iterator<Item = &Collection> {
        project
            .organization_state
            .iter()
            .flat_map(|organization| organization.collections())
            .filter(|collection| !collection.name.eq_ignore_ascii_case("Updated Documents"))
    }

    pub fn active_collection<'a>(&self, project: &'a Project) -> Option<&'a Collection> {
        if !self.collection_filter {
            return None;
        }
        let id = self.selected_collection?;
        Self::eligible_collections(project).find(|collection| collection.id == id)
    }

    pub fn format_for(&self, location: SyncLocation) -> SyncFormat {
        if location == SyncLocation::Research {
            self.other_format.unwrap_or(self.format)
        } else {
            self.format
        }
    }

    fn custom_for(&self, location: SyncLocation) -> &str {
        if location == SyncLocation::Research {
            &self.other_extension
        } else {
            &self.draft_extension
        }
    }

    fn extension_for(&self, location: SyncLocation) -> &str {
        let format = self.format_for(location);
        if format.custom_extension()
            && let Ok(extension) = safe_extension(self.custom_for(location))
            && !extension.is_empty()
        {
            return extension;
        }
        format.extension()
    }

    pub fn validate(&self) -> io::Result<()> {
        for location in [SyncLocation::Writing, SyncLocation::Research] {
            if self.format_for(location).custom_extension() {
                safe_extension(self.custom_for(location))?;
            }
        }
        Ok(())
    }

    fn parser_for(
        &self,
        path: &Path,
        location: SyncLocation,
        assumes_script: bool,
    ) -> Option<SyncFormat> {
        let extension = path.extension()?.to_str()?;
        match extension.to_ascii_lowercase().as_str() {
            "fdx" => Some(SyncFormat::FinalDraft),
            "rtf" => Some(SyncFormat::RichText),
            "fountain" | "spmd" => Some(SyncFormat::Fountain),
            suffix
                if matches!(suffix, "txt" | "md")
                    || (self.format_for(location).custom_extension()
                        && extension.eq_ignore_ascii_case(self.extension_for(location))) =>
            {
                Some(
                    if assumes_script && self.format_for(location) == SyncFormat::Fountain {
                        SyncFormat::Fountain
                    } else {
                        SyncFormat::PlainText
                    },
                )
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyncDocument {
    pub id: Uuid,
    pub title: String,
    pub text: String,
    pub location: SyncLocation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyncUpdate {
    pub id: Uuid,
    pub title: String,
    pub text: String,
    pub location: SyncLocation,
    pub is_new: bool,
    pub snapshot: Option<String>,
    pub snapshot_title: &'static str,
    pub rich_text: Option<RichText>,
    pub replace_rich_text: bool,
    pub script: Option<ScriptDocument>,
}

pub struct ExternalOverwriteSnapshot {
    pub item_id: Uuid,
    pub snapshot: Snapshot,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DuplicateWarning {
    pub item_id: Uuid,
    pub surviving_path: PathBuf,
    pub archived_paths: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DuplicateDecision {
    Cancel,
    Continue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SyncReport {
    Completed(Vec<SyncUpdate>),
    Cancelled,
    NeedsDecision(Vec<DuplicateWarning>),
}

#[derive(Debug)]
pub enum SyncError {
    Unavailable(PathBuf),
    Conflict(Vec<Uuid>),
    Read(PathBuf, String),
    Io(io::Error),
}

impl fmt::Display for SyncError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(path) => {
                write!(formatter, "Sync folder unavailable: {}", path.display())
            }
            Self::Conflict(ids) => write!(
                formatter,
                "Project and external files changed for {} item(s)",
                ids.len()
            ),
            Self::Read(path, reason) => {
                write!(formatter, "Could not read {}: {reason}", path.display())
            }
            Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl Error for SyncError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for SyncError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExternalSync {
    pub config: SyncConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    disconnected_destination: Option<PathBuf>,
    #[serde(default)]
    layout: FilenameLayout,
    #[serde(default)]
    pub omit_style_identities: bool,
    associations: HashMap<Uuid, Association>,
    #[serde(default)]
    pending_duplicates: Vec<DuplicateWarning>,
    #[serde(skip)]
    pub plain_text_blank_lines: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Association {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    external_path: Option<PathBuf>,
    title: String,
    text: String,
    external_title: String,
    external_text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    comments: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    external_comments: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<SyncFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    digest: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    script: Option<ScriptDocument>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    blank_lines: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<ExternalVersion>,
}

struct LocalDocument<'a> {
    format: SyncFormat,
    blank_lines: bool,
    rich: Option<&'a RichText>,
    comments: Vec<String>,
    script: Option<ScriptDocument>,
}

impl LocalDocument<'_> {
    fn settings_changed(&self, base: &Association) -> bool {
        base.format.is_some_and(|old| old != self.format) || base.blank_lines != self.blank_lines
    }

    fn script_changed(&self, base: &Association) -> bool {
        self.format.creates_script()
            && base.format == Some(self.format)
            && base.script != self.script
    }

    fn changed(&self, document: &SyncDocument, base: &Association) -> bool {
        base.title != document.title
            || base.text != document.text
            || (!self.settings_changed(base) && base.comments != self.comments)
            || self.script_changed(base)
    }
}

#[derive(Debug)]
struct Candidate {
    path: PathBuf,
    association: Option<FilenameAssociation>,
    title: String,
    location: SyncLocation,
    modified: SystemTime,
    metadata: fs::Metadata,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct ExternalVersion {
    modified: SystemTime,
    digest: [u8; 32],
}

impl ExternalVersion {
    fn capture(bytes: &[u8], modified: SystemTime) -> Self {
        Self {
            modified,
            digest: Sha256::digest(bytes).into(),
        }
    }

    fn verify(&self, path: &Path) -> io::Result<()> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file()
            || metadata.modified()? != self.modified
            || self.digest != <[u8; 32]>::from(Sha256::digest(fs::read(path)?))
        {
            return Err(io::Error::other(format!(
                "External file changed before replacement: {}",
                path.display()
            )));
        }
        Ok(())
    }

    fn snapshot(
        &self,
        item_id: Uuid,
        text: String,
        rich_text: Option<RichText>,
    ) -> ExternalOverwriteSnapshot {
        // An unsuccessful replacement can be retried without adding another
        // snapshot of the same external version.
        let mut hash = Sha256::new();
        hash.update(b"Pre-Sync External File Version");
        hash.update(item_id.as_bytes());
        hash.update(self.digest);
        if let Ok(time) = self.modified.duration_since(SystemTime::UNIX_EPOCH) {
            hash.update(time.as_nanos().to_be_bytes());
        }
        let mut id = [0; 16];
        id.copy_from_slice(&hash.finalize()[..16]);
        let mut snapshot = Snapshot::new("Pre-Sync External File Version", text);
        snapshot.id = Uuid::from_bytes(id);
        snapshot.rich_text = rich_text;
        ExternalOverwriteSnapshot { item_id, snapshot }
    }
}

enum Change {
    Archive(PathBuf),
    Retire(Candidate, Uuid),
    AlignModified(Candidate, SystemTime),
    Place {
        source: Option<PathBuf>,
        target: PathBuf,
        bytes: Option<Vec<u8>>,
        modified: Option<SystemTime>,
        expected_source: Option<ExternalVersion>,
    },
}

impl ExternalSync {
    pub fn new(config: SyncConfig) -> Self {
        Self {
            config,
            disconnected_destination: None,
            layout: FilenameLayout::Decimal,
            omit_style_identities: false,
            associations: HashMap::new(),
            pending_duplicates: Vec::new(),
            plain_text_blank_lines: false,
        }
    }

    pub fn archive_directory_name(&self) -> &'static str {
        self.layout.directory(SyncLocation::Trash)
    }

    fn number_owners(&self) -> Result<HashMap<u64, Uuid>, SyncError> {
        let mut owners = HashMap::new();
        for (&id, association) in &self.associations {
            if let Some(number) = association.number
                && owners.insert(number, id).is_some()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Duplicate project sync association numbers",
                )
                .into());
            }
        }
        Ok(owners)
    }

    pub fn is_available(&self) -> bool {
        self.has_active_destination()
            && fs::symlink_metadata(&self.config.destination)
                .is_ok_and(|metadata| metadata.file_type().is_dir())
    }

    fn has_active_destination(&self) -> bool {
        self.config.enabled && !self.config.destination.as_os_str().is_empty()
    }

    pub fn is_automatic(&self) -> bool {
        self.config.automatic && self.has_active_destination()
    }

    pub fn matches_destination(&self, destination: &Path) -> bool {
        !destination.as_os_str().is_empty()
            && (self.config.destination == destination
                || self.disconnected_destination.as_deref() == Some(destination))
    }

    pub fn apply_settings(&mut self, config: SyncConfig, omit_style_identities: bool) {
        if !config.destination.as_os_str().is_empty() {
            self.disconnected_destination = None;
        }
        self.config = config;
        self.omit_style_identities = omit_style_identities;
    }

    pub fn clear_destination(&mut self) {
        if !self.config.destination.as_os_str().is_empty() {
            self.disconnected_destination = Some(std::mem::take(&mut self.config.destination));
        }
        self.pending_duplicates.clear();
    }

    pub fn has_external_changes(&self) -> Result<bool, SyncError> {
        if !self.is_available() {
            return Err(SyncError::Unavailable(self.config.destination.clone()));
        }
        let owners = self.number_owners()?;
        let mut seen = HashSet::new();
        for file in self.scan()? {
            let Some(id) = file
                .association
                .and_then(|association| association.owner(&owners))
            else {
                return Ok(true);
            };
            let Some(base) = self.associations.get(&id) else {
                return Ok(true);
            };
            if !seen.insert(id)
                || base.external_title != file.title
                || !self.matches_external(&file, base)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Check the local side of the last sync without importing or changing files.
    pub fn needs_outbound_update(
        &self,
        documents: &[SyncDocument],
        project: &Project,
    ) -> Result<bool, SyncError> {
        if !self.is_available() {
            return Err(SyncError::Unavailable(self.config.destination.clone()));
        }
        self.config.validate()?;

        let members = self.collection_members(project);
        let document_ids: HashSet<_> = documents.iter().map(|document| document.id).collect();
        let owners = self.number_owners()?;
        let mut associated: HashSet<_> = self
            .scan()?
            .iter()
            .filter_map(|candidate| candidate.association?.owner(&owners))
            .filter(|id| document_ids.contains(id) || self.associations.contains_key(id))
            .collect();
        let mut writing_order = 0;
        for document in documents {
            let present = associated.remove(&document.id);
            if !self.includes(document.location)
                || members
                    .as_ref()
                    .is_some_and(|members| !members.contains(&document.id))
            {
                if present {
                    return Ok(true);
                }
                continue;
            }
            let order = if document.location == SyncLocation::Writing {
                writing_order += 1;
                Some(writing_order)
            } else {
                None
            };
            let Some(base) = self.associations.get(&document.id).filter(|_| present) else {
                return Ok(true);
            };
            let local =
                self.local_document(document.location, project.get(document.id), Some(project));
            if local.settings_changed(base) || local.changed(document, base) {
                return Ok(true);
            }

            // Compare with the last exported path so an external rename alone
            // does not look like a change to the Binder order or location.
            if let (Some(previous), Some(number)) = (&base.external_path, base.number) {
                let target = self.export_path(
                    document.location,
                    order,
                    &document.title,
                    FilenameAssociation::Decimal(number),
                );
                if target != self.config.destination.join(previous) {
                    return Ok(true);
                }
            }
        }
        Ok(!associated.is_empty())
    }

    fn collection_members(&self, project: &Project) -> Option<HashSet<Uuid>> {
        self.config
            .active_collection(project)
            .map(|collection| match &collection.kind {
                CollectionKind::Standard { items } => items.iter().copied().collect(),
                CollectionKind::Search { query, options } => search(project, query, options.clone())
                    .into_iter()
                    .map(|item| item.id)
                    .collect(),
            })
    }

    fn local_document<'a>(
        &self,
        location: SyncLocation,
        item: Option<&'a Item>,
        project: Option<&Project>,
    ) -> LocalDocument<'a> {
        let format = self.config.format_for(location);
        let rich = item.and_then(|item| item.rich_text.as_ref());
        LocalDocument {
            format,
            blank_lines: format == SyncFormat::PlainText && self.plain_text_blank_lines,
            rich,
            comments: if format == SyncFormat::RichText {
                comment_text(rich)
            } else {
                Vec::new()
            },
            script: sync_script(item, project),
        }
    }

    pub fn run(
        &mut self,
        documents: &[SyncDocument],
        decision: Option<DuplicateDecision>,
    ) -> Result<SyncReport, SyncError> {
        self.run_for_project(documents, decision, None)
    }

    pub fn run_for_project(
        &mut self,
        documents: &[SyncDocument],
        decision: Option<DuplicateDecision>,
        project: Option<&Project>,
    ) -> Result<SyncReport, SyncError> {
        self.run_with(documents, decision, project, false, |_| Ok(()))
    }

    /// Persist outbound snapshots before replacing the corresponding external files.
    pub fn run_manual_for_project(
        &mut self,
        documents: &[SyncDocument],
        decision: Option<DuplicateDecision>,
        project: &Project,
        persist_snapshots: impl FnOnce(Vec<ExternalOverwriteSnapshot>) -> io::Result<()>,
    ) -> Result<SyncReport, SyncError> {
        self.run_with(documents, decision, Some(project), true, persist_snapshots)
    }

    fn run_with(
        &mut self,
        documents: &[SyncDocument],
        decision: Option<DuplicateDecision>,
        project: Option<&Project>,
        manual: bool,
        persist_snapshots: impl FnOnce(Vec<ExternalOverwriteSnapshot>) -> io::Result<()>,
    ) -> Result<SyncReport, SyncError> {
        if !self.is_available() {
            return Err(SyncError::Unavailable(self.config.destination.clone()));
        }
        self.config.validate()?;
        let mut accepted_duplicates = Vec::new();
        if !self.pending_duplicates.is_empty() {
            match decision {
                None => return Ok(SyncReport::NeedsDecision(self.pending_duplicates.clone())),
                Some(DuplicateDecision::Cancel) => {
                    self.pending_duplicates.clear();
                    return Ok(SyncReport::Cancelled);
                }
                Some(DuplicateDecision::Continue) => {
                    accepted_duplicates = std::mem::take(&mut self.pending_duplicates);
                }
            }
        }

        let ids: HashSet<_> = documents.iter().map(|document| document.id).collect();
        if ids.len() != documents.len() {
            return Err(
                io::Error::new(io::ErrorKind::InvalidInput, "duplicate project item IDs").into(),
            );
        }
        let members = project.and_then(|project| self.collection_members(project));
        let owners = self.number_owners()?;
        let candidates = self.scan()?;
        let mut reserved: HashSet<_> = owners.keys().copied().collect();
        reserved.extend(
            candidates
                .iter()
                .filter_map(|candidate| match candidate.association {
                    Some(FilenameAssociation::Decimal(number)) => Some(number),
                    _ => None,
                }),
        );
        let mut next_number = 0;

        let mut associated = HashMap::<Uuid, Vec<Candidate>>::new();
        let mut unassociated = Vec::new();
        for candidate in candidates {
            if let Some(id) = candidate
                .association
                .and_then(|association| association.owner(&owners))
                .filter(|id| ids.contains(id) || self.associations.contains_key(id))
            {
                associated.entry(id).or_default().push(candidate);
            } else {
                unassociated.push(candidate);
            }
        }

        let mut changes = Vec::new();
        if let Some(members) = &members {
            associated.retain(|id, files| {
                if members.contains(id) {
                    return true;
                }
                changes.extend(files.drain(..).map(|file| Change::Retire(file, *id)));
                false
            });
        }
        let mut warnings = Vec::new();
        let mut existing_ids: Vec<_> = associated.keys().copied().collect();
        existing_ids.sort();
        for id in existing_ids {
            let files = associated.get_mut(&id).expect("collected association IDs");
            if files.len() > 1 {
                files.sort_by(|left, right| {
                    right
                        .modified
                        .cmp(&left.modified)
                        .then_with(|| left.path.cmp(&right.path))
                });
                if self.identifies_tied_incumbent(id, files) {
                    files.swap(0, 1);
                }
                let mut archived_paths = Vec::new();
                for duplicate in files.drain(1..) {
                    archived_paths.push(self.archive(&duplicate.path)?);
                }
                warnings.push(DuplicateWarning {
                    item_id: id,
                    surviving_path: files[0].path.clone(),
                    archived_paths,
                });
            }
        }
        if !warnings.is_empty() {
            self.pending_duplicates = warnings.clone();
            return Ok(SyncReport::NeedsDecision(warnings));
        }

        let mut updates = Vec::new();
        let mut outbound_snapshots = Vec::new();
        let mut observed_versions = Vec::new();
        let mut next = self.associations.clone();
        if self.layout == FilenameLayout::Decimal {
            // Reserve eligible Binder identities independently of the export scope.
            for location in [SyncLocation::Writing, SyncLocation::Research] {
                for document in documents
                    .iter()
                    .filter(|document| document.location == location)
                {
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        next.entry(document.id)
                    {
                        let number = self
                            .filename_association(
                                document.id,
                                None,
                                &mut reserved,
                                &mut next_number,
                            )?
                            .number();
                        entry.insert(Association {
                            number,
                            external_path: None,
                            title: document.title.clone(),
                            text: document.text.clone(),
                            external_title: String::new(),
                            external_text: String::new(),
                            comments: Vec::new(),
                            external_comments: Vec::new(),
                            format: None,
                            digest: None,
                            script: None,
                            blank_lines: false,
                            version: None,
                        });
                    }
                }
            }
        }
        let mut conflicts = Vec::new();
        let mut writing_order = 0;
        for document in documents {
            let candidate = associated
                .remove(&document.id)
                .and_then(|mut files| files.pop());
            if !self.includes(document.location) {
                if let Some(file) = candidate {
                    changes.push(Change::Archive(file.path));
                }
                continue;
            }
            if members
                .as_ref()
                .is_some_and(|members| !members.contains(&document.id))
            {
                continue;
            }
            let order = if document.location == SyncLocation::Writing {
                writing_order += 1;
                Some(writing_order)
            } else {
                None
            };

            let base = self.associations.get(&document.id);
            let association = self.filename_association(
                document.id,
                next.get(&document.id),
                &mut reserved,
                &mut next_number,
            )?;
            let item = project.and_then(|project| project.get(document.id));
            let local = self.local_document(document.location, item, project);
            let format = local.format;
            let blank_lines = local.blank_lines;
            let settings_changed = base.is_some_and(|base| local.settings_changed(base));
            let rich = local.rich;
            let local_comments = &local.comments;
            let script = &local.script;
            let modified = item.and_then(|item| item.modified_at.as_ref());
            let mut title = document.title.clone();
            let mut text = document.text.clone();
            let mut comments = local_comments.clone();
            let mut incoming: Option<(Decoded, SyncFormat)> = None;
            let mut inbound_competing = false;
            let mut export = candidate.is_none();
            let mut expected_source = None;
            let mut digest = None;
            let mut version_digest = None;
            if let Some(file) = &candidate {
                let bytes = fs::read(&file.path)?;
                let file_digest = Sha256::digest(&bytes).into();
                version_digest = Some(file_digest);
                let unchanged_bytes = base.is_some_and(|base| base.digest == Some(file_digest));
                let parser = self.parser(file, base, script.is_some());
                let decoded = if unchanged_bytes && let Some(base) = base {
                    Decoded {
                        text: base.external_text.clone(),
                        rich: None,
                        script: None,
                    }
                } else {
                    parser.decode(
                        &bytes,
                        &file.path,
                        project,
                        self.omit_style_identities,
                        base.filter(|_| settings_changed)
                            .map_or(self.plain_text_blank_lines, |base| base.blank_lines),
                    )?
                };
                let external_text = &decoded.text;
                let external_rich = &decoded.rich;
                let external_comments = if unchanged_bytes && let Some(base) = base {
                    base.external_comments.clone()
                } else {
                    comment_text(external_rich.as_ref())
                };
                if parser != SyncFormat::RichText || format != SyncFormat::RichText {
                    digest = Some(file_digest);
                }
                let same_body = text == *external_text && comments == external_comments;
                let accepted_duplicate = accepted_duplicates.iter().any(|warning| {
                    warning.item_id == document.id && warning.surviving_path == file.path
                });
                if accepted_duplicate {
                    if base.is_none_or(|base| base.external_title != file.title) {
                        title = file.title.clone();
                    }
                    text = external_text.clone();
                    comments = external_comments;
                    incoming = Some((decoded, parser));
                } else if let Some(base) = base {
                    let local_changed = local.changed(document, base);
                    let external_changed = base.external_title != file.title
                        || (!unchanged_bytes
                            && (base.external_text != *external_text
                                || base.external_comments != external_comments
                                || (base.digest.is_some()
                                    && (parser.creates_script()
                                        || parser == SyncFormat::RichText))));
                    if local_changed
                        && external_changed
                        && (disk_title(&title, self.layout) != file.title || !same_body)
                    {
                        if let (Some(bytes), Some(ordering)) = (
                            (manual && parser == SyncFormat::RichText).then_some(&bytes),
                            modified
                                .and_then(|timestamp| compare_modified(timestamp, file.modified)),
                        ) && base.title == title
                            && base.external_title == file.title
                            && base.text != text
                            && base.external_text != *external_text
                            && text != *external_text
                            && file.path
                                == self.export_path(document.location, order, &title, association)
                            && base
                                .external_path
                                .as_ref()
                                .is_none_or(|path| file.path == self.config.destination.join(path))
                        {
                            match ordering {
                                std::cmp::Ordering::Equal => continue,
                                std::cmp::Ordering::Less => inbound_competing = true,
                                std::cmp::Ordering::Greater => {
                                    let version = ExternalVersion::capture(bytes, file.modified);
                                    if self.config.snapshots {
                                        outbound_snapshots.push(version.snapshot(
                                            document.id,
                                            external_text.clone(),
                                            external_rich.clone(),
                                        ));
                                    }
                                    expected_source = Some(version);
                                }
                            }
                        } else {
                            conflicts.push(document.id);
                            continue;
                        }
                    }
                    if inbound_competing || (external_changed && !local_changed) {
                        if file.title != base.external_title {
                            title = file.title.clone();
                        }
                        text = external_text.clone();
                        comments = external_comments;
                        incoming = Some((decoded, parser));
                    } else {
                        export = local_changed && (!same_body || local.script_changed(base));
                    }
                } else if disk_title(&title, self.layout) != file.title || !same_body {
                    conflicts.push(document.id);
                    continue;
                }
            }
            let incoming_script = incoming
                .as_ref()
                .and_then(|(decoded, _)| script.as_ref().and(decoded.script.as_ref()));
            let output_script = incoming_script.or(script.as_ref());
            if let Some((decoded, parser)) = &incoming {
                let replace_rich_text = *parser != SyncFormat::PlainText;
                let body_changed = text != document.text
                    || (replace_rich_text && rich != decoded.rich.as_ref())
                    || incoming_script.is_some_and(|incoming| Some(incoming) != script.as_ref());
                if title != document.title || body_changed || comments != *local_comments {
                    updates.push(SyncUpdate {
                        id: document.id,
                        title: title.clone(),
                        snapshot: (self.config.snapshots && body_changed)
                            .then(|| document.text.clone()),
                        snapshot_title: if inbound_competing {
                            "Pre-External File Sync Overwrite"
                        } else {
                            "Before External Sync"
                        },
                        text: text.clone(),
                        location: document.location,
                        is_new: false,
                        rich_text: decoded.rich.clone(),
                        replace_rich_text,
                        script: incoming_script.cloned(),
                    });
                }
            }
            let target = self.export_path(document.location, order, &title, association);
            let external_path = self.relative_export_path(&target);
            let version_path = target.clone();
            let mut source = candidate.as_ref().map(|file| file.path.clone());
            let modified = modified
                .filter(|_| format == SyncFormat::RichText)
                .and_then(ItemTimestamp::system_time);
            let changed_extension = source.as_ref().is_some_and(|source| {
                source.extension() != target.extension()
                    && base
                        .and_then(|base| base.external_path.as_ref())
                        .is_some_and(|previous| *source == self.config.destination.join(previous))
            });
            let parser_differs = incoming.as_ref().is_some_and(|(_, parser)| {
                *parser != format
                    && !(format == SyncFormat::Fountain
                        && *parser == SyncFormat::PlainText
                        && script.is_none())
            });
            export |= settings_changed || changed_extension || parser_differs;
            if export || source.as_ref() != Some(&target) {
                let bytes = if export {
                    let output_rich = match &incoming {
                        Some((decoded, parser)) if *parser != SyncFormat::PlainText => {
                            decoded.rich.as_ref()
                        }
                        Some(_) => None,
                        None => rich,
                    };
                    let bytes = format.encode_body(
                        &text,
                        output_rich,
                        output_script,
                        project,
                        self.omit_style_identities,
                        blank_lines,
                    )?;
                    version_digest = Some(Sha256::digest(&bytes).into());
                    digest = version_digest.filter(|_| format != SyncFormat::RichText);
                    Some(bytes)
                } else {
                    None
                };
                if let Some(previous) = source
                    .as_ref()
                    .filter(|previous| {
                        *previous != &target && (settings_changed || changed_extension)
                    })
                    .cloned()
                {
                    changes.push(Change::Place {
                        source: None,
                        target,
                        bytes,
                        modified,
                        expected_source: None,
                    });
                    changes.push(Change::Archive(previous));
                } else {
                    changes.push(Change::Place {
                        source: source.take(),
                        target,
                        bytes,
                        modified,
                        expected_source,
                    });
                }
            } else if title == document.title
                && text == document.text
                && comments == *local_comments
                && let Some(file) = candidate
                && let Some(modified) = modified
            {
                changes.push(Change::AlignModified(file, modified));
            }
            if let Some(digest) = version_digest {
                observed_versions.push((document.id, version_path, digest));
            }
            next.insert(
                document.id,
                Association {
                    number: association.number(),
                    external_path,
                    external_title: disk_title(&title, self.layout),
                    external_text: text.clone(),
                    external_comments: comments.clone(),
                    format: Some(format),
                    digest,
                    script: output_script.cloned(),
                    blank_lines,
                    version: None,
                    title,
                    text,
                    comments,
                },
            );
        }

        if !conflicts.is_empty() {
            return Err(SyncError::Conflict(conflicts));
        }
        for (_, candidates) in associated {
            for candidate in candidates {
                changes.push(Change::Archive(candidate.path));
            }
        }
        let mut all_ids = ids;
        for file in unassociated {
            let id = match file.association {
                Some(FilenameAssociation::Legacy(id)) if !all_ids.contains(&id) => id,
                _ => Uuid::new_v4(),
            };
            all_ids.insert(id);
            let format = self.config.format_for(file.location);
            let blank_lines = format == SyncFormat::PlainText && self.plain_text_blank_lines;
            let parser = self.parser(&file, None, true);
            let original_bytes = fs::read(&file.path)?;
            let Decoded {
                text,
                rich: rich_text,
                script,
            } = parser.decode(
                &original_bytes,
                &file.path,
                project,
                self.omit_style_identities,
                self.plain_text_blank_lines,
            )?;
            let script = format
                .creates_script()
                .then(|| script.unwrap_or_else(|| ScriptDocument::from_body(&text)));
            let comments = if format == SyncFormat::RichText {
                comment_text(rich_text.as_ref())
            } else {
                Vec::new()
            };
            let title = file.title;
            let order = if file.location == SyncLocation::Writing {
                writing_order += 1;
                Some(writing_order)
            } else {
                None
            };
            let association =
                self.filename_association(id, None, &mut reserved, &mut next_number)?;
            let target = self.export_path(file.location, order, &title, association);
            let external_path = self.relative_export_path(&target);
            let bytes = if parser != format || target.extension() != file.path.extension() {
                Some(format.encode_body(
                    &text,
                    rich_text.as_ref(),
                    script.as_ref(),
                    project,
                    self.omit_style_identities,
                    blank_lines,
                )?)
            } else {
                None
            };
            let version_digest = Sha256::digest(bytes.as_deref().unwrap_or(&original_bytes)).into();
            observed_versions.push((id, target.clone(), version_digest));
            let digest = (format != SyncFormat::RichText).then_some(version_digest);
            if target != file.path || bytes.is_some() {
                changes.push(Change::Place {
                    source: Some(file.path),
                    target,
                    bytes,
                    modified: None,
                    expected_source: None,
                });
            }
            updates.push(SyncUpdate {
                id,
                title: title.clone(),
                text: text.clone(),
                location: file.location,
                is_new: true,
                snapshot: None,
                snapshot_title: "Before External Sync",
                rich_text,
                replace_rich_text: parser != SyncFormat::PlainText,
                script: script.clone(),
            });
            next.insert(
                id,
                Association {
                    number: association.number(),
                    external_path,
                    external_title: disk_title(&title, self.layout),
                    external_text: text.clone(),
                    external_comments: comments.clone(),
                    format: Some(format),
                    digest,
                    script,
                    blank_lines,
                    version: None,
                    title,
                    text,
                    comments,
                },
            );
        }
        if !outbound_snapshots.is_empty() {
            persist_snapshots(outbound_snapshots)?;
        }
        for change in changes {
            match change {
                Change::Archive(path) => {
                    self.archive(&path)?;
                }
                Change::Retire(file, id) => {
                    self.retire(&file, id)?;
                }
                Change::AlignModified(candidate, modified) => {
                    align_modified(&candidate, modified);
                }
                Change::Place {
                    source,
                    target,
                    bytes,
                    modified,
                    expected_source,
                } => {
                    self.place(
                        source.as_deref(),
                        &target,
                        bytes.as_deref(),
                        modified,
                        expected_source.as_ref(),
                    )?;
                }
            }
        }
        for (id, path, digest) in observed_versions {
            if let Ok(metadata) = fs::symlink_metadata(path)
                && metadata.is_file()
                && let Ok(modified) = metadata.modified()
            {
                next.get_mut(&id).expect("sync association").version =
                    Some(ExternalVersion { modified, digest });
            }
        }
        self.associations = next;
        Ok(SyncReport::Completed(updates))
    }

    fn relative_export_path(&self, target: &Path) -> Option<PathBuf> {
        if self.layout == FilenameLayout::Decimal {
            target
                .strip_prefix(&self.config.destination)
                .ok()
                .map(Path::to_owned)
        } else {
            None
        }
    }

    fn identifies_tied_incumbent(&self, id: Uuid, files: &[Candidate]) -> bool {
        if self.layout != FilenameLayout::Decimal {
            return false;
        }
        let [first, second] = files else {
            return false;
        };
        if first.modified != second.modified {
            return false;
        }
        let Some(base) = self.associations.get(&id) else {
            return false;
        };
        let Some(path) = &base.external_path else {
            return false;
        };
        // The normal sort already retains the first copy. Promote the second
        // only if both its path and decoded content match the last sync.
        second.path == self.config.destination.join(path)
            && self.matches_external(second, base).unwrap_or(false)
    }

    fn parser(
        &self,
        file: &Candidate,
        base: Option<&Association>,
        assumes_script: bool,
    ) -> SyncFormat {
        self.config
            .parser_for(&file.path, file.location, assumes_script)
            .or_else(|| {
                base.and_then(|base| base.format).map(|format| {
                    if assumes_script && format == SyncFormat::Fountain {
                        SyncFormat::Fountain
                    } else {
                        SyncFormat::PlainText
                    }
                })
            })
            .unwrap_or(SyncFormat::PlainText)
    }

    fn matches_external(&self, file: &Candidate, base: &Association) -> Result<bool, SyncError> {
        let bytes = fs::read(&file.path)?;
        if let Some(digest) = base.digest {
            return Ok(digest == <[u8; 32]>::from(Sha256::digest(&bytes)));
        }
        let decoded = self
            .parser(file, Some(base), base.script.is_some())
            .decode(
                &bytes,
                &file.path,
                None,
                self.omit_style_identities,
                base.blank_lines,
            )?;
        Ok(base.external_text == decoded.text
            && base.external_comments == comment_text(decoded.rich.as_ref()))
    }

    fn includes(&self, location: SyncLocation) -> bool {
        (location == SyncLocation::Writing && self.config.draft_enabled)
            || (location == SyncLocation::Research && self.config.scope == SyncScope::All)
    }

    fn scan(&self) -> Result<Vec<Candidate>, SyncError> {
        let mut files = Vec::new();
        for location in [SyncLocation::Writing, SyncLocation::Research] {
            if !self.includes(location) {
                continue;
            }
            let folder = self
                .config
                .destination
                .join(self.layout.directory(location));
            if !directory_exists(&folder)? {
                continue;
            }
            for entry in fs::read_dir(folder)? {
                let entry = entry?;
                if !entry.file_type()?.is_file() {
                    continue;
                }
                let path = entry.path();
                let recognized = self.config.parser_for(&path, location, false).is_some()
                    || path
                        .strip_prefix(&self.config.destination)
                        .is_ok_and(|relative| {
                            self.associations
                                .values()
                                .any(|base| base.external_path.as_deref() == Some(relative))
                        });
                if !recognized {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                    continue;
                };
                let (title, association) = parse_filename(
                    stem,
                    self.config.numbered && location == SyncLocation::Writing,
                    self.layout,
                );
                let metadata = entry.metadata()?;
                files.push(Candidate {
                    path,
                    association,
                    title,
                    location,
                    modified: metadata.modified()?,
                    metadata,
                });
            }
        }
        files.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(files)
    }

    fn filename_association(
        &self,
        id: Uuid,
        base: Option<&Association>,
        reserved: &mut HashSet<u64>,
        next: &mut u64,
    ) -> Result<FilenameAssociation, SyncError> {
        if self.layout == FilenameLayout::Legacy {
            return Ok(FilenameAssociation::Legacy(id));
        }
        if let Some(number) = base.and_then(|base| base.number) {
            return Ok(FilenameAssociation::Decimal(number));
        }
        while !reserved.insert(*next) {
            *next = next
                .checked_add(1)
                .ok_or_else(|| io::Error::other("No unused sync association number"))?;
        }
        Ok(FilenameAssociation::Decimal(*next))
    }

    fn export_path(
        &self,
        location: SyncLocation,
        order: Option<usize>,
        title: &str,
        association: FilenameAssociation,
    ) -> PathBuf {
        let prefix = match (self.layout, self.config.numbered, order) {
            (FilenameLayout::Legacy, true, Some(order)) => format!("{order:03} "),
            (FilenameLayout::Decimal, true, Some(order)) => format!("{order} "),
            _ => String::new(),
        };
        self.config
            .destination
            .join(self.layout.directory(location))
            .join(format!(
                "{prefix}{} [{association}].{}",
                disk_title(title, self.layout),
                self.config.extension_for(location)
            ))
    }

    fn retire(&self, file: &Candidate, id: Uuid) -> Result<(), SyncError> {
        let version = self.associations.get(&id).and_then(|base| {
            base.version.as_ref().filter(|version| {
                base.external_path.as_ref().is_some_and(|path| {
                    file.path == self.config.destination.join(path)
                        && version.modified == file.modified
                })
            })
        });
        // Move the active entry before verifying its bytes. A concurrent
        // replacement belongs in the archive if it differs from the baseline.
        let folder = file
            .path
            .with_file_name(format!(".sync-retire-{}", Uuid::new_v4()));
        fs::create_dir(&folder)?;
        let staged = folder.join(file.path.file_name().expect("scanned file name"));
        if let Err(error) = fs::rename(&file.path, &staged) {
            let _ = fs::remove_dir(&folder);
            return Err(error.into());
        }
        let result = if version.is_some_and(|version| version.verify(&staged).is_ok()) {
            fs::remove_file(&staged).map_err(SyncError::from)
        } else {
            self.archive(&staged).map(|_| ())
        };
        if result.is_err()
            && let Err(restore_error) = move_no_replace(&staged, &file.path)
        {
            return Err(io::Error::other(format!(
                "Could not restore retired copy at {}: {restore_error}",
                staged.display()
            ))
            .into());
        }
        let _ = fs::remove_dir(&folder);
        result
    }

    fn archive(&self, source: &Path) -> Result<PathBuf, SyncError> {
        let folder = self.config.destination.join(self.archive_directory_name());
        ensure_directory(&folder)?;
        let base = source
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Export");
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("txt");
        for number in 0.. {
            let name = match (self.layout, number) {
                (_, 0) => format!("{base}.{extension}"),
                (FilenameLayout::Legacy, number) => format!("{base} ({}).{extension}", number + 1),
                (FilenameLayout::Decimal, number) => format!("{base}-{number}.{extension}"),
            };
            let target = folder.join(name);
            match move_no_replace(source, &target) {
                Ok(()) => return Ok(target),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        unreachable!("archive suffixes exhausted")
    }

    fn place(
        &self,
        source: Option<&Path>,
        target: &Path,
        bytes: Option<&[u8]>,
        modified: Option<SystemTime>,
        expected_source: Option<&ExternalVersion>,
    ) -> Result<(), SyncError> {
        let parent = target.parent().expect("export inside scope folder");
        ensure_directory(parent)?;
        if let Some(bytes) = bytes {
            write_atomic(
                target,
                bytes,
                source == Some(target),
                modified,
                expected_source,
            )?;
            if let Some(source) = source.filter(|source| *source != target) {
                fs::remove_file(source)?;
            }
        } else if let Some(source) = source.filter(|source| *source != target) {
            move_no_replace(source, target)?;
        }
        Ok(())
    }
}

fn compare_modified(local: &ItemTimestamp, external: SystemTime) -> Option<std::cmp::Ordering> {
    if let ItemTimestamp::UnixSeconds(seconds) = local {
        // An older project only records the second, so a fraction within that
        // second does not establish which edit was later.
        let external = external.duration_since(SystemTime::UNIX_EPOCH).ok()?;
        return Some(seconds.cmp(&external.as_secs()));
    }
    Some(local.system_time()?.cmp(&external))
}

fn align_modified(candidate: &Candidate, modified: SystemTime) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let same_file = |metadata: &fs::Metadata| {
            metadata.is_file()
                && metadata.dev() == candidate.metadata.dev()
                && metadata.ino() == candidate.metadata.ino()
                && metadata.modified().ok() == Some(candidate.modified)
        };
        // Alignment is optional. Check that the handle still identifies the scanned file.
        if candidate.modified != modified
            && fs::symlink_metadata(&candidate.path).is_ok_and(|metadata| same_file(&metadata))
            && let Ok(file) = fs::File::open(&candidate.path)
            && file.metadata().is_ok_and(|metadata| same_file(&metadata))
        {
            let _ = file.set_times(fs::FileTimes::new().set_modified(modified));
        }
    }
    #[cfg(not(unix))]
    let _ = (&candidate.metadata, modified);
}

fn comment_text(rich: Option<&RichText>) -> Vec<String> {
    rich.into_iter()
        .flat_map(RichText::annotations)
        .filter(|annotation| annotation.kind == AnnotationKind::Comment)
        .map(|annotation| annotation.body.clone())
        .collect()
}

fn parse_filename(
    stem: &str,
    numbered: bool,
    layout: FilenameLayout,
) -> (String, Option<FilenameAssociation>) {
    if let Some((title, suffix)) = stem.rsplit_once(" [")
        && let Some((raw_id, trailing)) = suffix.split_once(']')
        && let Some(association) = match layout {
            FilenameLayout::Legacy => Uuid::parse_str(raw_id)
                .ok()
                .map(FilenameAssociation::Legacy),
            FilenameLayout::Decimal
                if trailing.is_empty() && raw_id.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                raw_id.parse().ok().map(FilenameAssociation::Decimal)
            }
            FilenameLayout::Decimal => None,
        }
    {
        let title = if numbered {
            title
                .split_once(' ')
                .filter(|(prefix, _)| {
                    (layout == FilenameLayout::Decimal || prefix.len() >= 3)
                        && prefix.bytes().all(|byte| byte.is_ascii_digit())
                })
                .map_or(title, |(_, rest)| rest)
        } else {
            title
        };
        return (disk_title(title, layout), Some(association));
    }
    (disk_title(stem, layout), None)
}

fn disk_title(title: &str, layout: FilenameLayout) -> String {
    let title: String = title
        .chars()
        .filter_map(|character| match character {
            '<' | '>' if layout == FilenameLayout::Decimal => None,
            '"' if layout == FilenameLayout::Decimal => Some('\''),
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => Some('_'),
            character if character.is_control() => Some('_'),
            character => Some(character),
        })
        .collect();
    let title = title.trim().trim_matches('.').trim();
    if title.is_empty() {
        return "Untitled".into();
    }
    let mut max_bytes = title.len().min(140);
    while !title.is_char_boundary(max_bytes) {
        max_bytes -= 1;
    }
    title[..max_bytes].trim_end().to_owned()
}

fn directory_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(true),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Not a real directory: {}", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn ensure_directory(path: &Path) -> io::Result<()> {
    if !directory_exists(path)? {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists && directory_exists(path)? => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn move_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    fs::hard_link(source, target)?;
    fs::remove_file(source)
}

fn write_atomic(
    target: &Path,
    bytes: &[u8],
    replace: bool,
    modified: Option<SystemTime>,
    expected_source: Option<&ExternalVersion>,
) -> io::Result<()> {
    let parent = target.parent().expect("temporary file next to export");
    let temporary = parent.join(format!(".scribbler-{}.tmp", Uuid::new_v4()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let mut retain_staged = false;
    let result = (|| {
        file.write_all(bytes)?;
        if let Some(modified) = modified {
            file.set_times(fs::FileTimes::new().set_modified(modified))?;
        }
        file.sync_all()?;
        drop(file);
        if let Some(expected) = expected_source {
            replace_verified(
                &temporary,
                target,
                expected,
                &mut retain_staged,
                exchange_files,
            )
        } else if replace {
            fs::rename(&temporary, target)
        } else {
            move_no_replace(&temporary, target)
        }
    })();
    if result.is_err() && !retain_staged {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn replace_verified(
    staged: &Path,
    target: &Path,
    expected: &ExternalVersion,
    retain_staged: &mut bool,
    exchange: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    crate::file_exchange::replace_verified(
        staged,
        target,
        |path| expected.verify(path),
        retain_staged,
        exchange,
    )?;
    fs::remove_file(staged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::FileTimes;
    use std::time::Duration;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("scribbler-external-sync-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn sync(&self, format: SyncFormat) -> ExternalSync {
            ExternalSync::new(SyncConfig {
                destination: self.0.join("destination"),
                scope: SyncScope::Writing,
                format,
                numbered: true,
                automatic: false,
                snapshots: true,
                ..SyncConfig::default()
            })
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn document(title: &str, text: &str) -> SyncDocument {
        SyncDocument {
            id: Uuid::new_v4(),
            title: title.into(),
            text: text.into(),
            location: SyncLocation::Writing,
        }
    }

    mod format_options;

    fn exported_path(
        sync: &ExternalSync,
        location: SyncLocation,
        order: Option<usize>,
        title: &str,
        id: Uuid,
    ) -> PathBuf {
        let number = sync
            .associations
            .get(&id)
            .and_then(|association| association.number);
        let association = number.map_or(
            FilenameAssociation::Legacy(id),
            FilenameAssociation::Decimal,
        );
        sync.export_path(location, order, title, association)
    }

    fn completed(result: Result<SyncReport, SyncError>) -> Vec<SyncUpdate> {
        match result.unwrap() {
            SyncReport::Completed(updates) => updates,
            report => panic!("Expected completion, got {report:?}"),
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rich_text_setup_import_rename_and_reexport() {
        let fixture = Fixture::new();
        let mut sync = fixture.sync(SyncFormat::RichText);
        assert!(!sync.is_available());
        fs::create_dir(&sync.config.destination).unwrap();
        let first = document("First", "First line.\nSecond line with 🐝 and {braces}.");
        let second = document("Second", "Other content.");
        let mut documents = vec![first, second];
        documents.extend((1..=9).map(|number| {
            let mut research = document(&format!("Research {number}"), "Research text.");
            research.location = SyncLocation::Research;
            research
        }));
        assert!(completed(sync.run(&documents, None)).is_empty());
        assert!(!sync.config.destination.join("Notes").exists());
        let writing = sync.config.destination.join("Draft");
        let exported = writing.join("1 First [0].rtf");
        assert_eq!(
            SyncFormat::RichText.read(&exported, None, false).unwrap().0,
            documents[0].text
        );
        assert!(writing.join("2 Second [1].rtf").is_file());

        let fresh = writing.join("Outside.rtf");
        fs::write(
            &fresh,
            SyncFormat::RichText
                .encode("External text.", None, None, false)
                .unwrap(),
        )
        .unwrap();
        let updates = completed(sync.run(&documents, None));
        assert_eq!(updates.len(), 1);
        let imported = &updates[0];
        assert!(imported.is_new);
        assert_eq!(imported.title, "Outside");
        let old_export = writing.join("3 Outside [11].rtf");
        assert!(!fresh.exists());
        let renamed = writing.join("3 Renamed [11].rtf");
        fs::rename(old_export, &renamed).unwrap();
        fs::write(
            &renamed,
            SyncFormat::RichText
                .encode("Updated outside.", None, None, false)
                .unwrap(),
        )
        .unwrap();
        documents.push(SyncDocument {
            id: imported.id,
            title: imported.title.clone(),
            text: imported.text.clone(),
            location: imported.location,
        });
        let updates = completed(sync.run(&documents, None));
        assert_eq!(updates.len(), 1);
        let update = &updates[0];
        assert_eq!(update.id, imported.id);
        assert_eq!(update.title, "Renamed");
        assert_eq!(update.text, "Updated outside.");
        assert_eq!(update.snapshot.as_deref(), Some("External text."));
        let moved = fixture.0.join("moved.rtf");
        fs::rename(&renamed, &moved).unwrap();
        documents[11].title.clone_from(&update.title);
        documents[11].text.clone_from(&update.text);
        assert!(completed(sync.run(&documents, None)).is_empty());
        assert!(moved.is_file() && renamed.is_file());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rich_exchange_uses_text_and_comment_changes_and_keeps_supported_attributes() {
        use crate::organization::ReferenceTarget;
        use crate::rich_text::{CharacterFormat, FormatChange, StyleKind};

        let fixture = Fixture::new();
        let mut sync = fixture.sync(SyncFormat::RichText);
        fs::create_dir(&sync.config.destination).unwrap();
        let mut project = Project::new("Book");
        let id = project.items[0].children[0].id;
        let target = project.items[0].id;
        let style =
            project
                .formatting
                .save_style("Name", StyleKind::Character, CharacterFormat::default());
        let text = "🐝 Alpha\nBeta";
        let start = "🐝 ".len();
        let end = start + "Alpha".len();
        let span = start..end;
        let item = project.get_mut(id).unwrap();
        item.text = text.into();
        let mut rich = RichText::default();
        rich.apply(
            text,
            span.clone(),
            FormatChange::Set(CharacterFormat {
                bold: true,
                named_style: Some(style),
                ..Default::default()
            }),
        );
        rich.mark_soft_break(text, end);
        rich.set_link(text, span.clone(), ReferenceTarget::Item(target));
        rich.add_annotation(text, span.clone(), AnnotationKind::Comment, "Comment 🐝");
        item.rich_text = Some(rich);
        let mut document = document("Writing", text);
        document.id = id;
        let docs = std::slice::from_ref(&document);
        completed(sync.run_for_project(docs, None, Some(&project)));
        let path = exported_path(&sync, document.location, Some(1), &document.title, id);
        let original = fs::read(&path).unwrap();
        let (decoded, rich) =
            crate::interchange::decode_sync_rtf(&original, Some(&project), false).unwrap();
        assert_eq!(decoded, text);
        let rich = rich.unwrap();
        assert!(rich.format_at(start).bold);
        assert_eq!(rich.format_at(start).named_style, Some(style));
        assert_eq!(rich.soft_breaks(), &[end]);
        assert_eq!(rich.links()[0].target, ReferenceTarget::Item(target));
        assert_eq!(rich.annotations()[0].range, span);
        assert_eq!(rich.annotations()[0].body, "Comment 🐝");

        let (_, without_style) =
            crate::interchange::decode_sync_rtf(&original, Some(&project), true).unwrap();
        let without_style = without_style.unwrap();
        assert!(without_style.format_at(start).bold);
        assert_eq!(without_style.format_at(start).named_style, None);
        let (_, other_project) =
            crate::interchange::decode_sync_rtf(&original, Some(&Project::new("Other")), false)
                .unwrap();
        assert!(other_project.unwrap().links().is_empty());
        assert!(!sync.has_external_changes().unwrap());

        let edited_comment = String::from_utf8(original.clone())
            .unwrap()
            .replace("Comment ", "Changed ");
        fs::write(&path, edited_comment.as_bytes()).unwrap();
        assert!(sync.has_external_changes().unwrap());
        let updates = completed(sync.run_for_project(docs, None, Some(&project)));
        assert_eq!(updates[0].text, text);
        assert_eq!(updates[0].snapshot.as_deref(), Some(text));
        assert_eq!(
            updates[0].rich_text.as_ref().unwrap().annotations()[0].body,
            "Changed 🐝"
        );

        project.get_mut(id).unwrap().rich_text = updates[0].rich_text.clone();
        let changed = edited_comment.replace(r"\cs1\b ", r"\cs1\i ");
        assert_ne!(changed, edited_comment);
        fs::write(&path, changed.as_bytes()).unwrap();
        let rich = project.get_mut(id).unwrap().rich_text.as_mut().unwrap();
        rich.apply(text, span, FormatChange::Underline(true));
        assert!(completed(sync.run_for_project(docs, None, Some(&project))).is_empty());
        assert_eq!(fs::read(&path).unwrap(), changed.as_bytes());
        assert!(
            project
                .get(id)
                .unwrap()
                .rich_text
                .as_ref()
                .unwrap()
                .format_at(start)
                .underline
        );

        let renamed = exported_path(&sync, document.location, Some(1), "Revised", id);
        fs::rename(path, &renamed).unwrap();
        fs::write(&renamed, changed.replace("Beta", "Beta plus")).unwrap();
        let updates = completed(sync.run_for_project(docs, None, Some(&project)));
        assert_eq!(updates[0].id, id);
        assert_eq!(updates[0].title, "Revised");
        assert_eq!(updates[0].text, "🐝 Alpha\nBeta plus");
        assert!(
            updates[0]
                .rich_text
                .as_ref()
                .unwrap()
                .format_at(start)
                .italic
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn invalid_rtf_stops_before_replacing_associated_body_then_allows_retry() {
        let fixture = Fixture::new();
        let mut sync = fixture.sync(SyncFormat::RichText);
        fs::create_dir(&sync.config.destination).unwrap();
        let document = document("Writing", "Before");
        let docs = std::slice::from_ref(&document);
        completed(sync.run(docs, None));
        let path = exported_path(
            &sync,
            document.location,
            Some(1),
            &document.title,
            document.id,
        );
        for invalid in [b"not RTF".as_slice(), br"{\rtf1\ansi {\b Truncated}"] {
            fs::write(&path, invalid).unwrap();
            assert!(
                matches!(sync.run(docs, None), Err(SyncError::Read(failed, _)) if failed == path)
            );
            assert_eq!(fs::read(&path).unwrap(), invalid);
        }
        fs::write(&path, br"{\rtf1\ansi {\b After}}").unwrap();
        let updates = completed(sync.run(docs, None));
        assert_eq!(updates[0].snapshot.as_deref(), Some("Before"));
        assert_eq!(updates[0].text, "After");
        assert!(updates[0].rich_text.as_ref().unwrap().format_at(0).bold);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn sync_embeds_linked_graphics_and_imports_them_as_flat_images() {
        use crate::rich_text::{Equation, ImageSource};

        let fixture = Fixture::new();
        let png = fixture.0.join("preview.png");
        image::DynamicImage::new_rgb8(2, 3).save(&png).unwrap();
        let mut text = "Before\u{e000}\nAfter".to_owned();
        let mut rich = RichText::default();
        let anchor = "Before\u{e000}\n".len();
        rich.insert_equation(
            &mut text,
            anchor,
            ImageSource::Linked(png.clone()),
            Equation {
                source: "x".into(),
                mathml: None,
                display: true,
            },
        )
        .unwrap();
        let bytes = crate::compile::encode_sync_rtf(&text, Some(&rich), None, false).unwrap();
        assert!(
            bytes
                .windows(br"\pict\pngblip".len())
                .any(|window| window == br"\pict\pngblip")
        );
        let (decoded, decoded_rich) =
            crate::interchange::decode_sync_rtf(&bytes, None, false).unwrap();
        assert_eq!(decoded, text);
        let decoded_rich = decoded_rich.unwrap();
        let images = decoded_rich.images();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].anchor, anchor);
        assert!(matches!(images[0].source, ImageSource::Embedded(_)));
        assert!(images[0].equation.is_none());
        assert_eq!(images[0].read_bytes().unwrap(), fs::read(png).unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rich_text_sync_exports_binder_images_as_flat_images() {
        use crate::{
            project::{Attachment, Item, Kind},
            rich_text::{BinderImageSource, IMAGE_MARKER, ImageSource},
        };
        use base64::{Engine as _, engine::general_purpose::STANDARD};

        let fixture = Fixture::new();
        let mut sync = fixture.sync(SyncFormat::RichText);
        fs::create_dir(&sync.config.destination).unwrap();
        let mut png = io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();

        let mut project = Project::new("Book");
        let mut source = Item::new("Field Map", Kind::Text);
        let source_id = source.id;
        source.attachments.push(Attachment {
            name: "map.png".into(),
            data_base64: STANDARD.encode(&png),
        });
        project.items.push(source);

        let item = &mut project.items[0].children[0];
        let anchor = "Before ".len();
        item.text = format!("Before {IMAGE_MARKER} After");
        let mut rich = RichText::default();
        rich.register_binder_image(
            &item.text,
            anchor,
            "Field Map.png".into(),
            BinderImageSource {
                item_id: source_id,
                original_filename: "map.png".into(),
                width: 2,
                height: 3,
            },
        );
        item.rich_text = Some(rich);
        let mut document = document("Writing", &item.text);
        document.id = item.id;

        completed(sync.run_for_project(std::slice::from_ref(&document), None, Some(&project)));
        let path = exported_path(
            &sync,
            document.location,
            Some(1),
            &document.title,
            document.id,
        );
        let (text, rich) = SyncFormat::RichText
            .read(&path, Some(&project), false)
            .unwrap();
        assert_eq!(text, document.text);
        let rich = rich.unwrap();
        let [image] = rich.images() else {
            panic!("Expected one exported image");
        };
        assert_eq!(image.anchor, anchor);
        assert!(matches!(image.source, ImageSource::Embedded(_)));
        assert_eq!(image.read_bytes().unwrap(), png);

        project.items.retain(|item| item.id != source_id);
        let item = project.get(document.id).unwrap();
        let error = crate::compile::encode_sync_rtf(
            &item.text,
            item.rich_text.as_ref(),
            Some(&project),
            false,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fresh_sync_uses_decimal_associations_and_safe_titles_with_optional_numbering() {
        for numbered in [true, false] {
            let fixture = Fixture::new();
            let format = SyncFormat::RichText;
            let mut sync = fixture.sync(format);
            sync.config.numbered = numbered;
            fs::create_dir(&sync.config.destination).unwrap();
            let writing = document("Untitled Document", "First");
            let punctuation = document(r#"A & <B> "C""#, "Second");
            let mut research = document("Reference", "Note");
            research.location = SyncLocation::Research;
            let documents = [writing, punctuation, research];
            completed(sync.run(&documents, None));
            let root_names: Vec<_> = fs::read_dir(&sync.config.destination)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(root_names, ["Draft"]);
            let draft = sync.config.destination.join("Draft");
            let (first, second) = if numbered {
                ("1 Untitled Document [0].rtf", "2 A & B 'C' [1].rtf")
            } else {
                ("Untitled Document [0].rtf", "A & B 'C' [1].rtf")
            };
            assert_eq!(
                format.read(&draft.join(first), None, false).unwrap().0,
                "First"
            );
            assert_eq!(
                format.read(&draft.join(second), None, false).unwrap().0,
                "Second"
            );
            assert!(!sync.has_external_changes().unwrap());

            sync.config.scope = SyncScope::All;
            completed(sync.run(&documents, None));
            let reference = sync.config.destination.join("Notes/Reference [2].rtf");
            assert_eq!(format.read(&reference, None, false).unwrap().0, "Note");

            sync.config.scope = SyncScope::Writing;
            let inbound = draft.join("Inbound Probe.rtf");
            fs::write(&inbound, br"{\rtf1\ansi New note}").unwrap();
            let updates = completed(sync.run(&documents, None));
            assert_eq!(updates.len(), 1);
            assert_eq!(updates[0].title, "Inbound Probe");
            assert_eq!(sync.associations[&updates[0].id].number, Some(3));
            assert_eq!(format.read(&reference, None, false).unwrap().0, "Note");
        }
    }

    #[test]
    fn older_serialized_configuration_retains_uuid_filenames_and_archives() {
        let fixture = Fixture::new();
        let config = fixture.sync(SyncFormat::PlainText).config;
        let writing = config.destination.join("Writing");
        let archive = config.destination.join("Archive");
        fs::create_dir_all(&writing).unwrap();
        fs::create_dir(&archive).unwrap();
        let item = document("Original", "Old contents");
        let renamed = writing.join(format!("001 Revised [{}].txt", item.id));
        let archived = archive.join(format!("001 Original [{}].txt", item.id));
        fs::write(&renamed, "Replacement").unwrap();
        fs::write(&archived, "Historical copy").unwrap();
        // Older saved projects have title/body baselines but no layout or decimal number.
        let mut config = serde_json::to_value(config).unwrap();
        config.as_object_mut().unwrap().remove("enabled");
        config
            .as_object_mut()
            .unwrap()
            .remove("other_destination_containers_only");
        let json = serde_json::json!({
            "config": config,
            "associations": {
                item.id.to_string(): {
                    "title": "Original",
                    "text": "Old contents",
                    "external_title": "Original",
                    "external_text": "Old contents",
                }
            },
        });
        let mut sync: ExternalSync = serde_json::from_value(json).unwrap();
        assert!(sync.config.enabled);
        assert!(sync.config.other_destination_containers_only);
        assert_eq!(sync.archive_directory_name(), "Archive");
        assert!(sync.has_external_changes().unwrap());
        let updates = completed(sync.run(std::slice::from_ref(&item), None));
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].id, item.id);
        assert_eq!(updates[0].title, "Revised");
        assert_eq!(updates[0].text, "Replacement");
        assert!(!updates[0].is_new);
        assert!(!sync.config.destination.join("Draft").exists());
        assert_eq!(fs::read_to_string(archived).unwrap(), "Historical copy");
        assert_eq!(fs::read_to_string(renamed).unwrap(), "Replacement");
        assert!(!sync.has_external_changes().unwrap());
    }

    #[test]
    fn an_obstructed_archive_keeps_the_active_copy() {
        let fixture = Fixture::new();
        let mut sync = fixture.sync(SyncFormat::PlainText);
        fs::create_dir(&sync.config.destination).unwrap();
        let mut item = document("Original", "Original bytes");
        completed(sync.run(std::slice::from_ref(&item), None));
        let active = sync.config.destination.join("Draft/1 Original [0].txt");
        let obstruction = sync.config.destination.join("Trashed Files");
        fs::write(&obstruction, "Other bytes").unwrap();
        item.location = SyncLocation::Trash;
        assert!(matches!(sync.run(&[item], None), Err(SyncError::Io(_))));
        assert_eq!(fs::read_to_string(active).unwrap(), "Original bytes");
        assert_eq!(fs::read_to_string(obstruction).unwrap(), "Other bytes");
    }

    #[test]
    fn unavailable_destination_and_repeat_archive() {
        repeat_archive(SyncFormat::PlainText);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn numbered_draft_rtf_restore_and_repeat_archive() {
        repeat_archive(SyncFormat::RichText);
    }

    fn repeat_archive(format: SyncFormat) {
        let fixture = Fixture::new();
        let mut sync = fixture.sync(format);
        let mut item = document("Original", "Content.");
        assert!(matches!(
            sync.run(std::slice::from_ref(&item), None),
            Err(SyncError::Unavailable(_))
        ));
        fs::create_dir(&sync.config.destination).unwrap();
        completed(sync.run(std::slice::from_ref(&item), None));
        let moved = fixture.0.join("moved");
        fs::rename(&sync.config.destination, &moved).unwrap();
        assert!(!sync.is_available());
        fs::rename(moved, &sync.config.destination).unwrap();
        assert!(sync.is_available());

        let archive = sync.config.destination.join("Trashed Files");
        let active = exported_path(&sync, SyncLocation::Writing, Some(1), &item.title, item.id);
        let original = fs::read(&active).unwrap();
        let extension = active.extension().unwrap().to_str().unwrap();
        let first = archive.join(format!("1 Original [0].{extension}"));
        let second = archive.join(format!("1 Original [0]-1.{extension}"));
        for archived in [&first, &second] {
            item.location = SyncLocation::Trash;
            completed(sync.run(std::slice::from_ref(&item), None));
            assert!(!active.exists());
            assert_eq!(fs::read(archived).unwrap(), original);
            item.location = SyncLocation::Writing;
            completed(sync.run(std::slice::from_ref(&item), None));
            assert_eq!(fs::read(&active).unwrap(), original);
        }
        assert_eq!(fs::read_dir(&archive).unwrap().count(), 2);
        assert_eq!(fs::read(first).unwrap(), original);
    }

    fn duplicate_case(format: SyncFormat, decision: DuplicateDecision) {
        let fixture = Fixture::new();
        let mut sync = fixture.sync(format);
        fs::create_dir(&sync.config.destination).unwrap();
        let item = document("Before", "Original text.");
        completed(sync.run(std::slice::from_ref(&item), None));
        let previous = exported_path(&sync, item.location, Some(1), &item.title, item.id);
        let newer = exported_path(&sync, item.location, Some(1), "After", item.id);
        let incoming = match format {
            SyncFormat::PlainText => b"New text.".as_slice(),
            SyncFormat::RichText => br"{\rtf1\ansi {\b New text.}}",
            _ => unreachable!(),
        };
        fs::write(&newer, incoming).unwrap();
        let old = fs::File::open(&previous).unwrap();
        old.set_times(FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(60)))
            .unwrap();
        let SyncReport::NeedsDecision(warnings) =
            sync.run(std::slice::from_ref(&item), None).unwrap()
        else {
            panic!("Missing duplicate warning");
        };
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].surviving_path, newer);
        assert_eq!(
            format
                .read(&warnings[0].archived_paths[0], None, false)
                .unwrap()
                .0,
            item.text
        );
        assert!(!previous.exists());
        let encoded = serde_json::to_vec(&sync).unwrap();
        sync = serde_json::from_slice(&encoded).unwrap();
        let result = sync
            .run(std::slice::from_ref(&item), Some(decision))
            .unwrap();
        match decision {
            DuplicateDecision::Cancel => assert_eq!(result, SyncReport::Cancelled),
            DuplicateDecision::Continue => {
                let SyncReport::Completed(updates) = result else {
                    panic!("Missing inbound update");
                };
                assert_eq!(updates.len(), 1);
                assert_eq!(updates[0].id, item.id);
                assert_eq!(updates[0].title, "After");
                assert_eq!(updates[0].text, "New text.");
                assert_eq!(updates[0].snapshot.as_deref(), Some("Original text."));
                if format == SyncFormat::RichText {
                    assert!(updates[0].rich_text.as_ref().unwrap().format_at(0).bold);
                }
            }
        }
        assert!(warnings[0].archived_paths[0].is_file());
    }

    #[test]
    fn cancel_duplicate_retains_archive() {
        duplicate_case(SyncFormat::PlainText, DuplicateDecision::Cancel);
    }

    #[test]
    fn continue_duplicate_imports_newer_with_snapshot() {
        duplicate_case(SyncFormat::PlainText, DuplicateDecision::Continue);
    }

    #[test]
    fn duplicate_warning_archives_the_added_copy_when_it_is_older() {
        let fixture = Fixture::new();
        let mut sync = fixture.sync(SyncFormat::PlainText);
        fs::create_dir(&sync.config.destination).unwrap();
        let item = document("Before", "Active body");
        completed(sync.run(std::slice::from_ref(&item), None));
        let incumbent = sync.config.destination.join("Draft/1 Before [0].txt");
        let added = sync.config.destination.join("Draft/1 Added [0].txt");
        fs::write(&added, "Other body").unwrap();
        fs::File::open(&added)
            .unwrap()
            .set_times(FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(60)))
            .unwrap();
        let SyncReport::NeedsDecision(warnings) =
            sync.run(std::slice::from_ref(&item), None).unwrap()
        else {
            panic!("Missing duplicate warning");
        };
        assert_eq!(warnings[0].item_id, item.id);
        assert_eq!(warnings[0].surviving_path, incumbent);
        assert_eq!(
            fs::read_to_string(&warnings[0].archived_paths[0]).unwrap(),
            "Other body",
        );
        let updates = completed(sync.run(&[item], Some(DuplicateDecision::Continue)));
        assert!(updates.is_empty());
        assert_eq!(fs::read_to_string(incumbent).unwrap(), "Active body");
    }

    #[test]
    fn exact_duplicate_tie_uses_the_saved_path_and_unchanged_content() {
        for incumbent_unchanged in [true, false] {
            let fixture = Fixture::new();
            let mut sync = fixture.sync(SyncFormat::PlainText);
            fs::create_dir(&sync.config.destination).unwrap();
            let item = document("Z incumbent", "Original body");
            completed(sync.run(std::slice::from_ref(&item), None));
            let serialized = serde_json::to_vec(&sync).unwrap();
            sync = serde_json::from_slice(&serialized).unwrap();
            let incumbent = sync.config.destination.join("Draft/1 Z incumbent [0].txt");
            let added = sync.config.destination.join("Draft/1 A other [0].txt");
            if !incumbent_unchanged {
                fs::write(&incumbent, "Edited incumbent").unwrap();
            }
            fs::write(&added, "Other body").unwrap();
            let modified = fs::metadata(&incumbent).unwrap().modified().unwrap();
            fs::File::open(&added)
                .unwrap()
                .set_times(FileTimes::new().set_modified(modified))
                .unwrap();
            assert_eq!(fs::metadata(&added).unwrap().modified().unwrap(), modified);
            let SyncReport::NeedsDecision(warnings) =
                sync.run(std::slice::from_ref(&item), None).unwrap()
            else {
                panic!("Missing duplicate warning");
            };
            let warning = &warnings[0];
            if incumbent_unchanged {
                assert_eq!(warning.surviving_path, incumbent);
                assert_eq!(
                    fs::read_to_string(&warning.archived_paths[0]).unwrap(),
                    "Other body"
                );
            } else {
                assert_eq!(warning.surviving_path, added);
                assert_eq!(
                    fs::read_to_string(&warning.archived_paths[0]).unwrap(),
                    "Edited incumbent"
                );
            }
            assert_eq!(
                sync.run(&[item], Some(DuplicateDecision::Cancel)).unwrap(),
                SyncReport::Cancelled
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rich_duplicates_cancel_or_apply_surviving_formatted_body() {
        duplicate_case(SyncFormat::RichText, DuplicateDecision::Cancel);
        duplicate_case(SyncFormat::RichText, DuplicateDecision::Continue);
    }

    #[test]
    fn sync_timestamp_comparison_respects_the_precision_saved_with_the_item() {
        use std::cmp::Ordering;

        let second = 1_700_000_003;
        let external = SystemTime::UNIX_EPOCH + Duration::new(second, 900_000_000);
        let legacy: ItemTimestamp = serde_json::from_str(&second.to_string()).unwrap();
        assert_eq!(legacy, ItemTimestamp::UnixSeconds(second));
        assert_eq!(compare_modified(&legacy, external), Some(Ordering::Equal));
        let precise = ItemTimestamp::UnixTime {
            seconds: second,
            nanoseconds: 100_000_000,
        };
        let stored = serde_json::to_vec(&precise).unwrap();
        assert_eq!(
            serde_json::from_slice::<ItemTimestamp>(&stored).unwrap(),
            precise
        );
        assert_eq!(compare_modified(&precise, external), Some(Ordering::Less));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn verified_exchange_preserves_a_write_between_verification_and_exchange() {
        for rollback_succeeds in [true, false] {
            let fixture = Fixture::new();
            let target = fixture.0.join("Active.rtf");
            let staged = fixture.0.join(".scribbler-test.tmp");
            let original = br"{\rtf1\ansi First}";
            let racing = br"{\rtf1\ansi {\b Racing \u233?}}";
            let replacement = br"{\rtf1\ansi {\i Binder}}";
            fs::write(&target, original).unwrap();
            fs::write(&staged, replacement).unwrap();
            let modified = fs::metadata(&target).unwrap().modified().unwrap();
            let expected = ExternalVersion::capture(original, modified);
            let mut attempts = 0;
            let mut retain_staged = false;
            let error = replace_verified(
                &staged,
                &target,
                &expected,
                &mut retain_staged,
                |source, destination| {
                    attempts += 1;
                    if attempts == 1 {
                        fs::write(destination, racing)?;
                        fs::File::open(destination)?
                            .set_times(FileTimes::new().set_modified(modified))?;
                    } else if !rollback_succeeds {
                        return Err(io::Error::other("Rollback blocked"));
                    }
                    exchange_files(source, destination)
                },
            )
            .unwrap_err();
            assert_eq!(attempts, 2);
            assert!(retain_staged);
            assert!(error.to_string().contains(staged.to_str().unwrap()));
            if rollback_succeeds {
                assert_eq!(fs::read(&target).unwrap(), racing);
                assert_eq!(fs::read(&staged).unwrap(), replacement);
            } else {
                assert_eq!(fs::read(&target).unwrap(), replacement);
                assert_eq!(fs::read(&staged).unwrap(), racing);
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn manual_outbound_conflict_requires_snapshot_persistence_and_unchanged_source() {
        let fixture = Fixture::new();
        let mut sync = fixture.sync(SyncFormat::RichText);
        fs::create_dir(&sync.config.destination).unwrap();
        let mut project = Project::new("Book");
        let item = &mut project.items[0].children[0];
        let mut doc = document("Title", "Initial");
        doc.id = item.id;
        item.text = doc.text.clone();
        completed(sync.run(std::slice::from_ref(&doc), None));
        let path = exported_path(&sync, doc.location, Some(1), &doc.title, doc.id);
        item.modified_at = Some(ItemTimestamp::UnixSeconds(1_700_000_003));
        item.text = "Binder".into();
        doc.text = item.text.clone();
        let external = br"{\rtf1\ansi {\i External}}";
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_002);
        fs::write(&path, external).unwrap();
        fs::File::open(&path)
            .unwrap()
            .set_times(FileTimes::new().set_modified(modified))
            .unwrap();
        let before = sync.clone();
        let mut snapshot_id = None;
        let docs = std::slice::from_ref(&doc);
        let rejected = sync.run_manual_for_project(docs, None, &project, |snapshots| {
            assert_eq!(snapshots.len(), 1);
            assert_eq!(snapshots[0].snapshot.text, "External");
            snapshot_id = Some(snapshots[0].snapshot.id);
            assert_eq!(fs::read(&path).unwrap(), external);
            Err(io::Error::other("Saving snapshot failed"))
        });
        assert!(matches!(rejected, Err(SyncError::Io(_))));
        assert_eq!(fs::read(&path).unwrap(), external);
        assert_eq!(sync, before);

        let edited = br"{\rtf1\ansi {\b Race}}";
        let replaced_during_save = sync.run_manual_for_project(docs, None, &project, |snapshots| {
            assert_eq!(Some(snapshots[0].snapshot.id), snapshot_id);
            fs::write(&path, edited)?;
            fs::File::open(&path)?.set_times(FileTimes::new().set_modified(modified))
        });
        assert!(matches!(replaced_during_save, Err(SyncError::Io(_))));
        assert_eq!(fs::read(&path).unwrap(), edited);
        assert_eq!(sync, before);
    }

    #[test]
    fn simultaneous_edit_preflight_leaves_all_ordinary_files_untouched() {
        let fixture = Fixture::new();
        let mut sync = fixture.sync(SyncFormat::PlainText);
        fs::create_dir(&sync.config.destination).unwrap();
        let mut first = document("First", "First text.");
        let mut second = document("Second", "Second text.");
        completed(sync.run(&[first.clone(), second.clone()], None));
        let first_path = exported_path(&sync, first.location, Some(1), &first.title, first.id);
        let second_path = exported_path(&sync, second.location, Some(2), &second.title, second.id);
        first.text = "Would have exported.".into();
        second.text = "Project edit.".into();
        fs::write(&second_path, "External edit.").unwrap();
        assert!(
            matches!(sync.run(&[first, second.clone()], None), Err(SyncError::Conflict(ids)) if ids == [second.id])
        );
        assert_eq!(fs::read_to_string(first_path).unwrap(), "First text.");
        assert_eq!(fs::read_to_string(second_path).unwrap(), "External edit.");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_scope() {
        use std::os::unix::fs::symlink;
        let fixture = Fixture::new();
        let mut sync = fixture.sync(SyncFormat::PlainText);
        fs::create_dir(&sync.config.destination).unwrap();
        let outside = fixture.0.join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, sync.config.destination.join("Draft")).unwrap();
        assert!(matches!(
            sync.run(&[document("A", "Text")], None),
            Err(SyncError::Io(_))
        ));
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    }
}
