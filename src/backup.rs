use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    fmt,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const PAYLOAD_NAME: &str = "project.scribbler";
const PORTABLE_PAYLOAD_NAME: &str = "project.scbr";
const BACKUP_DATE: &[time::format_description::BorrowedFormatItem<'_>] = time::macros::format_description!(
    "[year]-[month]-[day] [hour][minute][second].[subsecond digits:9]Z"
);

fn dated_names_default() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Compression {
    #[default]
    None,
    Zip,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackupTrigger {
    Open,
    Close,
    Manual,
    ManualSave,
    BeforeUpgrade,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BackupConfig {
    pub destination: PathBuf,
    pub on_open: bool,
    pub on_close: bool,
    pub compression: Compression,
    /// Existing profiles use None for unlimited retention.
    pub retention: Option<usize>,
    #[serde(default = "dated_names_default")]
    pub dated_names: bool,
    /// Keep the last finite choice while retention is off.
    #[serde(default)]
    pub retention_disabled: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ProjectBackupSettings {
    pub excluded: bool,
    pub custom_folder: Option<PathBuf>,
}

impl ProjectBackupSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn effective_folder<'a>(&'a self, default: &'a Path) -> &'a Path {
        self.custom_folder
            .as_deref()
            .filter(|folder| folder.is_dir())
            .unwrap_or(default)
    }
}

impl BackupConfig {
    pub fn allows(&self, trigger: BackupTrigger) -> bool {
        match trigger {
            BackupTrigger::Open => self.on_open,
            BackupTrigger::Close => self.on_close,
            BackupTrigger::Manual | BackupTrigger::ManualSave | BackupTrigger::BeforeUpgrade => {
                true
            }
        }
    }

    fn retention_limit(&self) -> Option<usize> {
        self.retention
            .filter(|_| !self.retention_disabled)
            .map(|limit| limit.max(1))
    }

    fn namespace(&self, project_id: Uuid) -> PathBuf {
        self.destination.join(format!("scribbler-{project_id}"))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackupEntry {
    pub path: PathBuf,
    pub project_id: Uuid,
    pub source_name: Option<String>,
    pub created_at: SystemTime,
    pub compression: Compression,
}

#[derive(Debug)]
pub enum BackupError {
    Io(io::Error),
    Empty(PathBuf),
    DestinationUnavailable(PathBuf, io::Error),
    InvalidArchive(PathBuf, String),
}

impl fmt::Display for BackupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(formatter),
            Self::DestinationUnavailable(path, error) => {
                write!(
                    formatter,
                    "Backup folder unavailable: {}. {error}",
                    path.display()
                )
            }
            Self::Empty(path) => write!(formatter, "Backup payload is empty: {}", path.display()),
            Self::InvalidArchive(path, reason) => {
                write!(
                    formatter,
                    "Could not process backup archive {}: {reason}",
                    path.display()
                )
            }
        }
    }
}

impl Error for BackupError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) | Self::DestinationUnavailable(_, error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for BackupError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub fn backup_project(
    config: &BackupConfig,
    trigger: BackupTrigger,
    project_id: Uuid,
    source: impl AsRef<Path>,
) -> Result<Option<BackupEntry>, BackupError> {
    backup_project_with_destination(config, trigger, project_id, source.as_ref(), true)
}

/// Back up to an existing configured folder. A temporarily unavailable mount
/// must not be replaced with a newly created folder at the same path.
pub fn backup_project_to_existing_folder(
    config: &BackupConfig,
    trigger: BackupTrigger,
    project_id: Uuid,
    source: &Path,
) -> Result<Option<BackupEntry>, BackupError> {
    backup_project_with_destination(config, trigger, project_id, source, false)
}

fn backup_project_with_destination(
    config: &BackupConfig,
    trigger: BackupTrigger,
    project_id: Uuid,
    source: &Path,
    create_destination: bool,
) -> Result<Option<BackupEntry>, BackupError> {
    if !config.allows(trigger) {
        return Ok(None);
    }

    let mut input = open_payload(source)?;
    let namespace = config.namespace(project_id);
    prepare_namespace(&config.destination, &namespace, create_destination).map_err(|error| {
        if create_destination {
            BackupError::Io(error)
        } else {
            BackupError::DestinationUnavailable(config.destination.clone(), error)
        }
    })?;

    // Hold the same lock through slot selection, publication and pruning.
    // Independent backups never use this namespace.
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(namespace.join(".scribbler-backup.lock"))?;
    lock.lock().map_err(io::Error::from)?;

    let limit = config.retention_limit();
    let mut history = read_backup_namespace(&namespace, project_id)?;
    sort_backups(&mut history);
    let created_at = SystemTime::now();
    let extension = match config.compression {
        Compression::None => "scribbler",
        Compression::Zip => "zip",
    };
    let source_name = source
        .file_stem()
        .and_then(|name| name.to_str())
        .map(|name| {
            name.chars()
                .filter(|ch| !ch.is_control() && *ch != ':')
                .take(36)
                .collect::<String>()
        })
        .filter(|name| !name.trim().is_empty());
    let label = source_name
        .as_ref()
        .map_or_else(String::new, |name| format!("-{name}"));
    let (path, replace) = if config.dated_names {
        let date = time::OffsetDateTime::from(created_at)
            .format(BACKUP_DATE)
            .map_err(io::Error::other)?;
        (
            namespace.join(format!("{date}--{}{label}.{extension}", Uuid::new_v4())),
            false,
        )
    } else {
        let oldest = limit
            .filter(|limit| history.len() >= *limit)
            .and_then(|_| history.last());
        let slot = oldest
            .and_then(|entry| numbered_stem(&entry.path).map(|(slot, _)| slot))
            .unwrap_or_else(|| {
                let slots: std::collections::HashSet<_> = history
                    .iter()
                    .filter_map(|entry| numbered_stem(&entry.path).map(|(slot, _)| slot))
                    .collect();
                (1..).find(|slot| !slots.contains(slot)).unwrap()
            });
        let path = namespace.join(format!("scribbler-slot-{slot:03}{label}.{extension}"));
        let replace = oldest.is_some_and(|entry| entry.path == path);
        (path, replace)
    };
    let output = stage_payload(
        &mut input,
        source,
        &path,
        &namespace,
        config.compression,
        PAYLOAD_NAME,
    )?;
    if replace {
        // Replace a known slot only after the complete new copy is durable.
        output.file.sync_all()?;
        fs::rename(&output.path, &path)?;
    } else {
        output.publish(&path)?;
    }

    if let Some(limit) = limit {
        for obsolete in history
            .into_iter()
            .filter(|entry| entry.path != path)
            .skip(limit - 1)
        {
            match fs::remove_file(obsolete.path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(Some(BackupEntry {
        path,
        project_id,
        source_name,
        created_at,
        compression: config.compression,
    }))
}

/// Write one independent backup without consulting or modifying managed history.
pub fn backup_to_path(
    source: &Path,
    destination: &Path,
    compression: Compression,
) -> Result<(), BackupError> {
    let mut input = open_payload(source)?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    stage_payload(
        &mut input,
        source,
        destination,
        parent,
        compression,
        PORTABLE_PAYLOAD_NAME,
    )?
    .publish(destination)?;
    Ok(())
}

fn stage_payload(
    input: &mut File,
    source: &Path,
    destination: &Path,
    parent: &Path,
    compression: Compression,
    payload_name: &str,
) -> Result<StagedFile, BackupError> {
    let mut output = StagedFile::new(parent)?;
    match compression {
        Compression::None => {
            if io::copy(input, &mut output.file)? == 0 {
                return Err(BackupError::Empty(source.to_owned()));
            }
        }
        Compression::Zip => write_zip(parent, input, &output, destination, payload_name)?,
    }
    Ok(output)
}

fn prepare_namespace(
    destination: &Path,
    namespace: &Path,
    create_destination: bool,
) -> io::Result<()> {
    if !directory_exists(destination)? {
        if create_destination {
            fs::create_dir_all(destination)?;
        } else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Folder does not exist",
            ));
        }
    }
    if !directory_exists(namespace)? {
        match fs::create_dir(namespace) {
            Ok(()) => {}
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists && directory_exists(namespace)? => {
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub fn list_backups(
    config: &BackupConfig,
    project_id: Uuid,
) -> Result<Vec<BackupEntry>, BackupError> {
    let namespace = config.namespace(project_id);
    if !directory_exists(&config.destination)? || !directory_exists(&namespace)? {
        return Ok(Vec::new());
    }
    let mut entries = read_backup_namespace(&namespace, project_id)?;
    sort_backups(&mut entries);
    Ok(entries)
}

/// Finds retained backups even when their working project cannot be opened.
pub fn discover_backups(directory: &Path) -> Result<Vec<BackupEntry>, BackupError> {
    if !directory_exists(directory)? {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    if let Some(project_id) = namespace_id(directory) {
        entries = read_backup_namespace(directory, project_id)?;
    } else {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && let Some(project_id) = namespace_id(&entry.path())
            {
                entries.extend(read_backup_namespace(&entry.path(), project_id)?);
            }
        }
    }
    sort_backups(&mut entries);
    Ok(entries)
}

fn namespace_id(path: &Path) -> Option<Uuid> {
    let name = path.file_name()?.to_str()?.strip_prefix("scribbler-")?;
    let id = Uuid::parse_str(name).ok()?;
    (name == id.to_string()).then_some(id)
}

fn read_backup_namespace(namespace: &Path, project_id: Uuid) -> io::Result<Vec<BackupEntry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(namespace)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if let Some((created_at, compression, source_name)) = parse_backup_name(&path) {
            let source_name = source_name.map(str::to_owned);
            entries.push(BackupEntry {
                path,
                project_id,
                source_name,
                created_at,
                compression,
            });
        }
    }
    Ok(entries)
}

fn sort_backups(entries: &mut [BackupEntry]) {
    entries.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| right.path.cmp(&left.path))
    });
}

pub fn recover_project(entry: &BackupEntry, destination: &Path) -> Result<(), BackupError> {
    restore_validated(entry, destination, |path| {
        let mut project = crate::project::Project::read(path).map_err(io::Error::other)?;
        if project.id != entry.project_id {
            return Err(io::Error::other("Backup belongs to a different project."));
        }
        // A recovered copy gets its own retention namespace and cannot apply
        // automatic sync to the working project's external folder.
        project.id = Uuid::new_v4();
        if let Some(sync) = &mut project.external_sync_config {
            sync.config.automatic = false;
        }
        project.write(path).map_err(io::Error::other)
    })
}

pub fn restore_to(entry: &BackupEntry, destination: impl AsRef<Path>) -> Result<(), BackupError> {
    restore_validated(entry, destination, |_| Ok(()))
}

pub fn restore_validated(
    entry: &BackupEntry,
    destination: impl AsRef<Path>,
    validate: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), BackupError> {
    let destination = destination.as_ref();
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !directory_exists(parent)? {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "restore destination directory does not exist",
        )
        .into());
    }

    let mut input = open_payload(&entry.path)?;
    let mut output = StagedFile::new(parent)?;
    match entry.compression {
        Compression::None => {
            io::copy(&mut input, &mut output.file)?;
        }
        Compression::Zip => read_zip(&entry.path, &output)?,
    }
    output.file.sync_all()?;
    if output.file.metadata()?.len() == 0 {
        return Err(BackupError::Empty(entry.path.clone()));
    }
    validate(&output.path)?;
    output.publish(destination)?;
    Ok(())
}

fn open_payload(path: &Path) -> Result<File, BackupError> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Expected regular file: {}", path.display()),
        )
        .into());
    }
    let file = File::open(path)?;
    if file.metadata()?.len() == 0 {
        return Err(BackupError::Empty(path.to_owned()));
    }
    Ok(file)
}

fn directory_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(true),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Expected real directory: {}", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn numbered_stem(path: &Path) -> Option<(usize, Option<&str>)> {
    let stem = path.file_stem()?.to_str()?.strip_prefix("scribbler-slot-")?;
    let (number, label) = stem
        .split_once('-')
        .map_or((stem, None), |(number, label)| (number, Some(label)));
    let slot = number.parse().ok()?;
    (slot > 0 && number == format!("{slot:03}") && label != Some("")).then_some((slot, label))
}

fn parse_backup_name(path: &Path) -> Option<(SystemTime, Compression, Option<&str>)> {
    let compression = match path.extension()?.to_str()? {
        "scribbler" => Compression::None,
        "zip" => Compression::Zip,
        _ => return None,
    };
    if let Some((_, label)) = numbered_stem(path) {
        // The staged copy has its own creation time even when it replaces a slot.
        let metadata = fs::metadata(path).ok()?;
        let created_at = metadata.created().or_else(|_| metadata.modified()).ok()?;
        return Some((created_at, compression, label));
    }
    let stem = path.file_stem()?.to_str()?;
    let (timestamp, suffix) = if stem.as_bytes().get(4) == Some(&b'-') {
        stem.split_once("--")?
    } else {
        stem.split_once('-')?
    };
    let id = suffix.get(..36)?;
    let source_name = match suffix.get(36..)? {
        "" => None,
        label => Some(label.strip_prefix('-').filter(|label| !label.is_empty())?),
    };
    if id != Uuid::parse_str(id).ok()?.to_string() {
        return None;
    }
    let time = if timestamp.len() == 39 && timestamp.bytes().all(|byte| byte.is_ascii_digit()) {
        // Previously written managed histories used a padded epoch timestamp.
        let nanos: u128 = timestamp.parse().ok()?;
        let seconds = (nanos / 1_000_000_000).try_into().ok()?;
        let remainder = (nanos % 1_000_000_000) as u32;
        UNIX_EPOCH.checked_add(Duration::new(seconds, remainder))?
    } else {
        time::PrimitiveDateTime::parse(timestamp, BACKUP_DATE)
            .ok()?
            .assume_utc()
            .into()
    };
    Some((time, compression, source_name))
}

fn write_zip(
    namespace: &Path,
    input: &mut File,
    output: &StagedFile,
    path: &Path,
    payload_name: &str,
) -> Result<(), BackupError> {
    let workspace = ZipWorkspace::new(namespace, payload_name)?;
    let mut payload = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&workspace.payload)?;
    if io::copy(input, &mut payload)? == 0 {
        return Err(BackupError::Empty(path.to_owned()));
    }
    drop(payload);
    let result = Command::new("/usr/bin/zip")
        .current_dir(&workspace.directory)
        .args(["-q", "-X", "-", payload_name])
        .env_remove("ZIPOPT")
        .stdout(Stdio::from(output.file.try_clone()?))
        .stderr(Stdio::piped())
        .output()?;
    if !result.status.success() {
        return Err(BackupError::InvalidArchive(
            path.to_owned(),
            String::from_utf8_lossy(&result.stderr).trim().into(),
        ));
    }
    Ok(())
}

fn read_zip(path: &Path, output: &StagedFile) -> Result<(), BackupError> {
    let absolute_path = fs::canonicalize(path)?;
    let listing = Command::new("/usr/bin/unzip")
        .args(["-Z", "-1"])
        .arg(&absolute_path)
        .env_remove("UNZIP")
        .env_remove("UNZIPOPT")
        .output()?;
    let Some(payload_name) = [PAYLOAD_NAME, PORTABLE_PAYLOAD_NAME]
        .into_iter()
        .find(|name| {
            listing.status.success()
                && listing.stdout.strip_suffix(b"\n") == Some(name.as_bytes())
        })
    else {
        return Err(BackupError::InvalidArchive(
            path.to_owned(),
            "expected one project payload".into(),
        ));
    };

    let result = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(absolute_path)
        .arg(payload_name)
        .env_remove("UNZIP")
        .env_remove("UNZIPOPT")
        .stdin(Stdio::null())
        .stdout(Stdio::from(output.file.try_clone()?))
        .stderr(Stdio::piped())
        .output()?;
    if !result.status.success() {
        return Err(BackupError::InvalidArchive(
            path.to_owned(),
            String::from_utf8_lossy(&result.stderr).trim().into(),
        ));
    }
    Ok(())
}

struct StagedFile {
    path: PathBuf,
    file: File,
}

impl StagedFile {
    fn new(parent: &Path) -> io::Result<Self> {
        let path = parent.join(format!(".scribbler-backup-{}.tmp", Uuid::new_v4()));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self { path, file })
    }

    fn publish(&self, destination: &Path) -> io::Result<()> {
        self.file.sync_all()?;
        fs::hard_link(&self.path, destination)
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

struct ZipWorkspace {
    directory: PathBuf,
    payload: PathBuf,
}

impl ZipWorkspace {
    fn new(namespace: &Path, payload_name: &str) -> io::Result<Self> {
        let directory = namespace.join(format!(".scribbler-zip-{}", Uuid::new_v4()));
        fs::create_dir(&directory)?;
        let payload = directory.join(payload_name);
        Ok(Self { directory, payload })
    }
}

impl Drop for ZipWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.payload);
        let _ = fs::remove_dir(&self.directory);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_and_recovers_an_older_copy_without_a_working_project() {
        use crate::external_sync::{ExternalSync, SyncConfig, SyncFormat, SyncScope};
        use crate::project::Project;

        let fixture = Fixture::new();
        let source = fixture.0.join("Damaged Novel.scbr");
        let mut project = Project::new("Novel");
        project.items[0].children[0].text = "Older draft".into();
        project.external_sync_config = Some(ExternalSync::new(SyncConfig {
            destination: fixture.0.join("external"),
            scope: SyncScope::Writing,
            format: SyncFormat::PlainText,
            numbered: true,
            automatic: true,
            snapshots: true,
            ..SyncConfig::default()
        }));
        let config = BackupConfig {
            destination: fixture.0.join("history"),
            compression: Compression::Zip,
            retention: None,
            dated_names: true,
            retention_disabled: false,
            on_close: true,
            on_open: false,
        };
        project.write(&source).unwrap();
        let older = backup_project(&config, BackupTrigger::Close, project.id, &source)
            .unwrap()
            .unwrap();
        let archived = fs::read(&older.path).unwrap();
        project.items[0].children[0].text = "Latest draft".into();
        project.write(&source).unwrap();
        backup_project(&config, BackupTrigger::Close, project.id, &source).unwrap();
        fs::write(&source, b"damaged project").unwrap();

        assert!(Project::read(&source).is_err());
        let available = discover_backups(&config.destination).unwrap();
        assert_eq!(available.len(), 2);
        assert_eq!(available[1].path, older.path);
        assert_eq!(available[1].source_name.as_deref(), Some("Damaged Novel"));

        let destination = fixture.0.join("Recovered.scbr");
        recover_project(&available[1], &destination).unwrap();
        let recovered = Project::read(&destination).unwrap();
        assert_ne!(recovered.id, project.id);
        assert_eq!(recovered.items[0].children[0].text, "Older draft");
        assert!(!recovered.external_sync_config.unwrap().config.automatic);
        assert_eq!(fs::read(&source).unwrap(), b"damaged project");
        assert_eq!(fs::read(&older.path).unwrap(), archived);
        let restored_bytes = fs::read(&destination).unwrap();
        assert!(recover_project(&available[0], &destination).is_err());
        assert_eq!(fs::read(&destination).unwrap(), restored_bytes);
    }

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("scribbler-backup-check-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn config(&self) -> BackupConfig {
            BackupConfig {
                destination: self.0.join("backups"),
                on_open: false,
                on_close: true,
                compression: Compression::None,
                retention: None,
                dated_names: true,
                retention_disabled: false,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn close_backup_recovers_saved_edits_to_new_path() {
        let fixture = Fixture::new();
        let config = fixture.config();
        let source = fixture.0.join("project.scribbler");
        let project_id = Uuid::new_v4();
        fs::write(&source, b"saved close edits").unwrap();
        assert!(
            backup_project(&config, BackupTrigger::Open, project_id, &source)
                .unwrap()
                .is_none()
        );
        let backup = backup_project(&config, BackupTrigger::Close, project_id, &source)
            .unwrap()
            .unwrap();
        assert_eq!(
            list_backups(&config, project_id).unwrap(),
            std::slice::from_ref(&backup)
        );
        fs::write(&source, b"newer working edits").unwrap();

        let recovered = fixture.0.join("recovered.scribbler");
        restore_to(&backup, &recovered).unwrap();
        assert_eq!(fs::read(&recovered).unwrap(), b"saved close edits");
        assert_eq!(fs::read(source).unwrap(), b"newer working edits");
        fs::write(&recovered, b"existing data").unwrap();
        assert!(
            matches!(restore_to(&backup, &recovered), Err(BackupError::Io(error)) if error.kind() == io::ErrorKind::AlreadyExists)
        );
        assert_eq!(fs::read(recovered).unwrap(), b"existing data");
    }

    #[test]
    fn retention_rotates_managed_backups_only_for_one_project() {
        let fixture = Fixture::new();
        let mut config = fixture.config();
        config.retention = Some(2);
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let source = fixture.0.join("project.scribbler");
        fs::write(&source, b"original").unwrap();
        let other = backup_project(&config, BackupTrigger::Manual, second, &source)
            .unwrap()
            .unwrap();
        let oldest = backup_project(&config, BackupTrigger::Manual, first, &source)
            .unwrap()
            .unwrap();
        let unrelated = config.namespace(first).join("personal.zip");
        fs::write(&unrelated, b"keep me").unwrap();
        for bytes in [b"second" as &[u8], b"third"] {
            fs::write(&source, bytes).unwrap();
            backup_project(&config, BackupTrigger::Manual, first, &source)
                .unwrap()
                .unwrap();
        }
        let entries = list_backups(&config, first).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(fs::read(&entries[0].path).unwrap(), b"third");
        assert!(!oldest.path.exists());
        assert!(other.path.exists());
        assert_eq!(fs::read(unrelated).unwrap(), b"keep me");
    }

    #[test]
    fn numbered_history_reuses_the_oldest_slot_and_recovers_the_last_five_revisions() {
        use crate::project::Project;

        let fixture = Fixture::new();
        let mut config = fixture.config();
        config.dated_names = false;
        config.retention = Some(5);
        config.compression = Compression::Zip;
        let source = fixture.0.join("Novel.scbr");
        let mut project = Project::new("Novel");
        let mut created = Vec::new();
        for revision in 1..=6 {
            project.items[0].children[0].text = format!("Draft {revision}").into();
            project.write(&source).unwrap();
            let trigger = if revision % 2 == 0 {
                BackupTrigger::Manual
            } else {
                BackupTrigger::Close
            };
            created.push(
                backup_project(&config, trigger, project.id, &source)
                    .unwrap()
                    .unwrap()
                    .path,
            );
        }

        assert_eq!(created[5], created[0]);
        assert_ne!(created[5], created[4]);
        let history = discover_backups(&config.destination).unwrap();
        assert_eq!(history.len(), 5);
        for (entry, revision) in history.iter().zip((2..=6).rev()) {
            let restored = fixture.0.join(format!("Restored {revision}.scbr"));
            recover_project(entry, &restored).unwrap();
            let project = Project::read(&restored).unwrap();
            assert_eq!(
                project.items[0].children[0].text.to_string(),
                format!("Draft {revision}")
            );
        }
    }

    #[test]
    fn unbounded_dated_history_keeps_all_copies_and_remembers_the_limit() {
        let fixture = Fixture::new();
        let mut config = fixture.config();
        config.retention = Some(5);
        config.retention_disabled = true;
        let profile = serde_json::to_vec(&config).unwrap();
        let config: BackupConfig = serde_json::from_slice(&profile).unwrap();
        assert_eq!(config.retention, Some(5));
        assert_eq!(config.retention_limit(), None);
        let source = fixture.0.join("Manuscript.scbr");
        let id = Uuid::new_v4();
        let mut paths = Vec::new();
        for revision in 1..=6 {
            fs::write(&source, [revision]).unwrap();
            paths.push(
                backup_project(&config, BackupTrigger::Manual, id, &source)
                    .unwrap()
                    .unwrap()
                    .path,
            );
        }

        let history = list_backups(&config, id).unwrap();
        assert_eq!(history.len(), 6);
        for (entry, revision) in history.iter().zip((1..=6).rev()) {
            let name = entry.path.file_name().unwrap().to_str().unwrap();
            let (date, _) = name.split_once("--").unwrap();
            assert!(time::PrimitiveDateTime::parse(date, BACKUP_DATE).is_ok());
            assert_eq!(entry.path, paths[revision as usize - 1]);
            assert_eq!(fs::read(&entry.path).unwrap(), [revision]);
        }
        assert!(
            history
                .windows(2)
                .all(|pair| pair[0].created_at > pair[1].created_at)
        );
    }

    #[test]
    fn unavailable_numbered_history_preserves_every_slot_until_successful_retry() {
        let fixture = Fixture::new();
        let mut config = fixture.config();
        config.dated_names = false;
        config.retention = Some(3);
        let parked = fixture.0.join("parked history");
        let source = fixture.0.join("Manuscript.scbr");
        let id = Uuid::new_v4();
        for revision in 1..=3 {
            fs::write(&source, [revision]).unwrap();
            backup_project(&config, BackupTrigger::Manual, id, &source).unwrap();
        }
        let before = list_backups(&config, id).unwrap();
        fs::rename(&config.destination, &parked).unwrap();
        fs::write(&source, [4]).unwrap();
        assert!(matches!(
            backup_project_to_existing_folder(&config, BackupTrigger::Manual, id, &source),
            Err(BackupError::DestinationUnavailable(..))
        ));
        assert!(!config.destination.exists());
        fs::rename(parked, &config.destination).unwrap();
        // A write that reaches publication must also preserve the managed copies.
        config.compression = Compression::Zip;
        let blocked_slot = before[2].path.with_extension("zip");
        fs::create_dir(&blocked_slot).unwrap();
        assert!(
            backup_project_to_existing_folder(&config, BackupTrigger::Manual, id, &source).is_err()
        );
        assert_eq!(list_backups(&config, id).unwrap(), before);
        for (entry, revision) in before.iter().zip((1..=3).rev()) {
            assert_eq!(fs::read(&entry.path).unwrap(), [revision]);
        }

        fs::remove_dir(blocked_slot).unwrap();
        config.compression = Compression::None;
        backup_project_to_existing_folder(&config, BackupTrigger::Manual, id, &source).unwrap();
        let history = list_backups(&config, id).unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].path, before[2].path);
        for (entry, revision) in history.iter().zip((2..=4).rev()) {
            assert_eq!(fs::read(&entry.path).unwrap(), [revision]);
        }
    }

    #[test]
    fn profiles_and_histories_written_before_dated_names_still_work() {
        let fixture = Fixture::new();
        let config = fixture.config();
        let mut profile = serde_json::to_value(config).unwrap();
        let object = profile.as_object_mut().unwrap();
        object.remove("dated_names");
        object.remove("retention_disabled");
        let config: BackupConfig = serde_json::from_value(profile).unwrap();
        assert!(config.dated_names);
        assert_eq!(config.retention_limit(), None);

        let id = Uuid::new_v4();
        let namespace = config.namespace(id);
        fs::create_dir_all(&namespace).unwrap();
        let legacy = namespace.join(format!("{:039}-{}-Old draft.scribbler", 42, Uuid::new_v4()));
        fs::write(&legacy, b"old backup").unwrap();
        let source = fixture.0.join("Manuscript.scbr");
        fs::write(&source, b"new backup").unwrap();
        backup_project(&config, BackupTrigger::Manual, id, source).unwrap();
        let history = list_backups(&config, id).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[1].path, legacy);
        assert_eq!(history[1].source_name.as_deref(), Some("Old draft"));
        assert_eq!(history[1].created_at, UNIX_EPOCH + Duration::from_nanos(42));
    }

    #[test]
    fn upgrade_backup_runs_without_optional_triggers_and_missing_input_is_reported() {
        let fixture = Fixture::new();
        let mut config = fixture.config();
        config.on_close = false;
        let source = fixture.0.join("project.scribbler");
        let id = Uuid::new_v4();
        assert!(
            matches!(backup_project(&config, BackupTrigger::BeforeUpgrade, id, &source), Err(BackupError::Io(error)) if error.kind() == io::ErrorKind::NotFound)
        );
        fs::write(&source, b"before conversion").unwrap();
        let entry = backup_project(&config, BackupTrigger::BeforeUpgrade, id, &source)
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(entry.path).unwrap(), b"before conversion");
        assert_eq!(fs::read(source).unwrap(), b"before conversion");
    }

    #[test]
    fn invalid_restore_does_not_publish_staged_bytes() {
        let fixture = Fixture::new();
        let config = fixture.config();
        let source = fixture.0.join("project.scribbler");
        let destination = fixture.0.join("new.scribbler");
        fs::write(&source, b"damaged nonempty project").unwrap();
        let backup = backup_project(&config, BackupTrigger::Manual, Uuid::new_v4(), &source)
            .unwrap()
            .unwrap();
        let result = restore_validated(&backup, &destination, |_staged| {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid project",
            ))
        });
        assert!(
            matches!(result, Err(BackupError::Io(error)) if error.kind() == io::ErrorKind::InvalidData)
        );
        assert!(!destination.exists());
        fs::write(&backup.path, []).unwrap();
        assert!(matches!(
            restore_to(&backup, &destination),
            Err(BackupError::Empty(_))
        ));
        assert!(!destination.exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn zip_roundtrip_and_corruption() {
        let fixture = Fixture::new();
        let mut config = fixture.config();
        config.compression = Compression::Zip;
        let source = fixture.0.join("source with spaces.scribbler");
        fs::write(&source, b"compressed project bytes").unwrap();
        let entry = backup_project(&config, BackupTrigger::Manual, Uuid::new_v4(), source)
            .unwrap()
            .unwrap();
        assert!(fs::read(&entry.path).unwrap().starts_with(b"PK"));
        let recovered = fixture.0.join("recovered.scribbler");
        restore_to(&entry, &recovered).unwrap();
        assert_eq!(fs::read(recovered).unwrap(), b"compressed project bytes");

        fs::write(&entry.path, b"corrupt archive").unwrap();
        let destination = fixture.0.join("corrupt.scribbler");
        assert!(matches!(
            restore_to(&entry, &destination),
            Err(BackupError::InvalidArchive(_, _))
        ));
        assert!(!destination.exists());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_backup_namespace() {
        use std::os::unix::fs::symlink;
        let fixture = Fixture::new();
        let config = fixture.config();
        let project_id = Uuid::new_v4();
        let source = fixture.0.join("project.scribbler");
        let outside = fixture.0.join("outside");
        fs::write(&source, b"project").unwrap();
        fs::create_dir(&outside).unwrap();
        fs::create_dir(&config.destination).unwrap();
        symlink(&outside, config.namespace(project_id)).unwrap();
        assert!(matches!(
            backup_project(&config, BackupTrigger::Manual, project_id, source),
            Err(BackupError::Io(_))
        ));
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    }
}
