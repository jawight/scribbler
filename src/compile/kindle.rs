use super::{CompileFormat, converter};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct KindleOptions {
    pub keep_log: bool,
    pub keep_source: bool,
}

impl KindleOptions {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug)]
pub struct KindleConverter {
    path: PathBuf,
    version: String,
}

#[derive(Debug)]
struct Quarantined(PathBuf);

impl std::fmt::Display for Quarantined {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "KindleGen is flagged by macOS quarantine. Locate the executable or install a trusted copy: {}",
            self.0.display()
        )
    }
}

impl std::error::Error for Quarantined {}

impl KindleConverter {
    pub fn quarantined_path(error: &io::Error) -> Option<&Path> {
        let flagged = error.get_ref()?.downcast_ref::<Quarantined>()?;
        Some(&flagged.0)
    }

    pub fn discover(manual: Option<&Path>) -> io::Result<Self> {
        Self::discover_at(&previewer_roots(), manual)
    }

    fn discover_at(roots: &[PathBuf], manual: Option<&Path>) -> io::Result<Self> {
        let mut automatic_error = None;
        for root in roots {
            let locations = [
                "Contents/MacOS/lib/fc/bin/kindlegen",
                "Contents/MacOS/kindlegen",
                "Contents/Resources/kindlegen",
                "lib/fc/bin/kindlegen.exe",
                "kindlegen.exe",
            ];
            for path in locations.map(|location| root.join(location)) {
                if path.exists() {
                    match Self::check(&path) {
                        Ok(converter) => return Ok(converter),
                        Err(error) => automatic_error = Some(error),
                    }
                }
            }
        }
        match manual {
            Some(path) => Self::check(path),
            None => Err(automatic_error.unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "Install Kindle Previewer or choose a compatible KindleGen executable.",
                )
            })),
        }
    }

    pub fn check(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || !converter::is_executable(path) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "Choose an executable KindleGen file. Unavailable: {}",
                    path.display()
                ),
            ));
        }
        #[cfg(target_os = "macos")]
        if Command::new("/usr/bin/xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(path)
            .output()
            .is_ok_and(|output| output.status.success())
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                Quarantined(path.to_owned()),
            ));
        }
        let output = Command::new(path).arg("-help").output().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not launch KindleGen at {}: {error}", path.display()),
            )
        })?;
        let banner = diagnostics(&output);
        let version = banner
            .lines()
            .find(|line| {
                let line = line.to_ascii_lowercase();
                line.contains("kindlegen") && line.contains("v2.")
            })
            .filter(|_| output.status.code().is_some_and(|code| code <= 2));
        let Some(version) = version else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Choose a compatible KindleGen 2 executable. Rejected: {}",
                    path.display()
                ),
            ));
        };
        Ok(Self {
            path: path.to_owned(),
            version: version.trim().to_owned(),
        })
    }

    pub fn version(&self) -> &str {
        &self.version
    }
}

fn previewer_roots() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        let mut roots = vec![PathBuf::from("/Applications/Kindle Previewer 3.app")];
        if let Some(home) = std::env::var_os("HOME") {
            roots.push(PathBuf::from(home).join("Applications/Kindle Previewer 3.app"));
        }
        roots
    } else if cfg!(windows) {
        ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(std::env::var_os)
            .flat_map(|root| {
                let root = PathBuf::from(root);
                [
                    root.join("Amazon/Kindle Previewer 3"),
                    root.join("Programs/Amazon/Kindle Previewer 3"),
                ]
            })
            .collect()
    } else {
        Vec::new()
    }
}

fn diagnostics(output: &std::process::Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!("{stdout}\n{stderr}").trim().to_owned()
}

pub(super) fn publish(
    format: CompileFormat,
    options: KindleOptions,
    selection: &KindleConverter,
    destination: &Path,
    prepare_source: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    if !format.is_kindle() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a Kindle Compile destination.",
        ));
    }
    let workspace =
        converter::Staging::create(&std::env::temp_dir(), "Kindle conversion workspace")?;
    let source = workspace.0.join("source");
    fs::create_dir(&source).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Could not prepare the Kindle conversion workspace: {error}"),
        )
    })?;
    prepare_source(&source)?;
    let inputs = workspace.0.join("conversion");
    fs::create_dir(&inputs)
        .and_then(|()| copy_source(&source, &inputs))
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not prepare the Kindle conversion workspace: {error}"),
            )
        })?;
    let converter = KindleConverter::check(&selection.path)?;
    let output = Command::new(&converter.path)
        .current_dir(&inputs)
        .args(["package.opf", "-o", "generated.mobi", "-dont_append_source"])
        .output()
        .map_err(|error| {
            io::Error::new(error.kind(), format!("Could not run KindleGen: {error}"))
        })?;
    let messages = diagnostics(&output);
    let generated = inputs.join("generated.mobi");
    let result = (|| {
        let warned_successfully = output.status.code() == Some(1)
            && messages
                .to_ascii_lowercase()
                .contains("mobi file built successfully");
        if !output.status.success() && !warned_successfully {
            return Err(io::Error::other(format!(
                "KindleGen conversion failed ({}).",
                output.status
            )));
        }
        let metadata = fs::symlink_metadata(&generated)
            .ok()
            .filter(|file| file.is_file() && file.len() > 0);
        if metadata.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "KindleGen did not generate an ebook.",
            ));
        }
        let book = workspace.0.join("book.mobi");
        if format == CompileFormat::LegacyMobi {
            fs::write(&book, legacy_records(fs::read(&generated)?)?)?;
        } else {
            use std::io::Read as _;
            let mut header = [0; 68];
            fs::File::open(&generated)?
                .read_exact(&mut header)
                .map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        "The generated Kindle ebook has an incomplete header.",
                    )
                })?;
            if &header[60..68] != b"BOOKMOBI" {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "The generated Kindle ebook has an invalid header.",
                ));
            }
            fs::rename(&generated, &book)?;
        }
        publish_artifacts(destination, &book, &source, options, &messages).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "Could not publish Kindle ebook at {}: {error}",
                    destination.display()
                ),
            )
        })
    })();
    if let Err(error) = result {
        let failure_log = if options.keep_log && !messages.is_empty() {
            retain_failure_log(destination, &messages)
                .map(|path| format!("\nKindleGen log: {}", path.display()))
                .unwrap_or_else(|error| format!("\nCould not retain KindleGen log: {error}"))
        } else {
            String::new()
        };
        return Err(io::Error::new(
            error.kind(),
            format!("{error}\n{messages}{failure_log}"),
        ));
    }
    Ok(())
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn copy_source(source: &Path, target: &Path) -> io::Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The Kindle source contains an unexpected entry.",
            ));
        }
        fs::copy(entry.path(), target.join(entry.file_name()))?;
    }
    Ok(())
}

fn publish_artifacts(
    destination: &Path,
    book: &Path,
    source: &Path,
    options: KindleOptions,
    messages: &str,
) -> io::Result<()> {
    let publication = converter::Staging::create(parent(destination), "kindle-publication")?;
    let staged_book = publication.0.join("book.mobi");
    fs::copy(book, &staged_book)?;
    fs::File::open(&staged_book)?.sync_all()?;
    let source_target = destination.with_extension("source");
    let log_target = destination.with_extension("log");
    let staged_source = publication.0.join("source");
    if options.keep_source {
        fs::create_dir(&staged_source)?;
        copy_source(source, &staged_source)?;
    }
    let mut source_created = false;
    let mut log_created = false;
    let result = (|| {
        if options.keep_source {
            match crate::interchange::export_directory::rename_exclusive(
                &staged_source,
                &source_target,
            ) {
                Ok(()) => source_created = true,
                Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                    fs::create_dir(&source_target)?;
                    source_created = true;
                    copy_source(source, &source_target)?;
                }
                Err(error) => return Err(error),
            }
        }
        if options.keep_log {
            let staged_log = publication.0.join("converter.log");
            fs::write(&staged_log, messages)?;
            fs::hard_link(staged_log, &log_target)?;
            log_created = true;
        }
        fs::rename(staged_book, destination)
    })();
    if result.is_err() {
        if source_created {
            if let Ok(entries) = fs::read_dir(source) {
                for entry in entries.flatten() {
                    let _ = fs::remove_file(source_target.join(entry.file_name()));
                }
            }
            let _ = fs::remove_dir(source_target);
        }
        if log_created {
            let _ = fs::remove_file(log_target);
        }
    }
    result
}

fn retain_failure_log(destination: &Path, messages: &str) -> io::Result<PathBuf> {
    let staging = converter::Staging::create(parent(destination), "kindle-failure-log")?;
    let log = staging.0.join("converter.log");
    fs::write(&log, messages)?;
    let target = destination.with_extension("failed.log");
    match fs::hard_link(&log, &target) {
        Ok(()) => Ok(target),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let unique = destination.with_extension(format!("{}.failed.log", uuid::Uuid::new_v4()));
            fs::hard_link(log, &unique)?;
            Ok(unique)
        }
        Err(error) => Err(error),
    }
}

// KindleGen can include a legacy MOBI header plus a second KF8 book. The first
// book's record numbers remain valid when removing the boundary and KF8 records.
fn legacy_records(mut book: Vec<u8>) -> io::Result<Vec<u8>> {
    const RECORDS: usize = 78;
    fn word(bytes: &[u8], offset: usize) -> Option<usize> {
        Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?) as usize)
    }
    fn parse(book: &mut Vec<u8>) -> Option<()> {
        if book.get(60..68)? != b"BOOKMOBI" {
            return None;
        }
        let count = u16::from_be_bytes(book.get(76..78)?.try_into().ok()?) as usize;
        let first = word(book, RECORDS)?;
        if count == 0 || first < RECORDS + 8 * count || first >= book.len() {
            return None;
        }
        let mobi = first + 16;
        if book.get(mobi..mobi + 4)? != b"MOBI" || word(book, mobi + 20)? > 6 {
            return None;
        }
        let header = word(book, mobi + 4)?;
        let exth = mobi.checked_add(header)?;
        if book.get(exth..exth.checked_add(4)?) != Some(b"EXTH") {
            return Some(());
        }
        let exth_end = exth.checked_add(word(book, exth + 4)?)?;
        if exth_end > book.len() || exth_end < exth + 12 {
            return None;
        }
        let entries = word(book, exth + 8)?;
        let mut entry = exth + 12;
        for _ in 0..entries {
            let kind = word(book, entry)?;
            let length = word(book, entry + 4)?;
            if length < 8 || entry.checked_add(length)? > exth_end {
                return None;
            }
            if kind == 121 && length == 12 {
                let boundary = word(book, entry + 8)?;
                if boundary == u32::MAX as usize {
                    return Some(());
                }
                // EXTH 121 identifies the secondary header, which follows BOUNDARY.
                let record = boundary.checked_sub(1)?;
                if record == 0 || boundary >= count {
                    return None;
                }
                let split = word(book, RECORDS + 8 * record)?;
                if split <= exth_end || book.get(split..split.checked_add(8)?)? != b"BOUNDARY" {
                    return None;
                }
                book[entry + 8..entry + 12].fill(0xff);
                book[76..78].copy_from_slice(&(record as u16).to_be_bytes());
                book[RECORDS + 8 * record..first].fill(0);
                book.truncate(split);
                return Some(());
            }
            entry += length;
        }
        Some(())
    }
    parse(&mut book).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "The generated Kindle ebook does not contain a usable legacy Mobi book.",
        )
    })?;
    Ok(book)
}

#[cfg(all(test, unix))]
mod tests;
