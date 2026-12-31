use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Format {
    #[default]
    Rtfd,
    Rtf,
    Plain,
}

impl Format {
    pub(super) const ALL: [Self; 3] = [Self::Rtfd, Self::Rtf, Self::Plain];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Rtfd => "RTFD",
            Self::Rtf => "RTF",
            Self::Plain => "Plain Text",
        }
    }

    fn extension(self, settings: &Settings) -> &str {
        match self {
            Self::Rtfd => "rtfd",
            Self::Rtf => "rtf",
            Self::Plain => &settings.extension,
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    pub folder: Option<PathBuf>,
    pub format: Format,
    pub extension: String,
    pub previous_extensions: Vec<String>,
    pub shortcut: Option<super::Shortcut>,
    pub separator: Separator,
    pub custom_separator: String,
    pub position: Option<[f32; 2]>,
    pub size: [f32; 2],
    pub divider: f32,
    pub zoom: f32,
    pub selection: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folder: None,
            format: Format::Rtfd,
            extension: "txt".into(),
            previous_extensions: Vec::new(),
            shortcut: Some(super::Shortcut::default()),
            separator: Separator::BlankLine,
            custom_separator: String::new(),
            position: None,
            size: [620.0, 410.0],
            divider: 170.0,
            zoom: 100.0,
            selection: None,
        }
    }
}

impl Settings {
    pub fn read(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(
            path.parent()
                .ok_or_else(|| invalid("Missing settings folder."))?,
        )?;
        scribbler::writing::write_output(&serde_json::to_vec(self)?, path)
    }

    pub fn default_folder() -> Option<PathBuf> {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Documents/Scribbler Scratch Pad"))
    }

    pub fn scan(&self) -> io::Result<Vec<Note>> {
        let folder = self
            .folder
            .as_deref()
            .ok_or_else(|| invalid("Choose a notes folder."))?;
        ensure_folder(folder)?;
        let mut notes = Vec::new();
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if let Some(format) = self.classify(&path, entry.file_type()?) {
                notes.push(Note { path, format });
            }
        }
        notes.sort_by_key(|note| (note.title().to_lowercase(), note.path.clone()));
        Ok(notes)
    }

    fn classify(&self, path: &Path, kind: fs::FileType) -> Option<Format> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "rtfd" if kind.is_dir() => Some(Format::Rtfd),
            "rtf" if kind.is_file() => Some(Format::Rtf),
            extension
                if kind.is_file()
                    && (extension == "txt"
                        || extension.eq_ignore_ascii_case(&self.extension)
                        || self
                            .previous_extensions
                            .iter()
                            .any(|previous| extension.eq_ignore_ascii_case(previous))) =>
            {
                Some(Format::Plain)
            }
            _ => None,
        }
    }

    pub fn set_extension(&mut self, extension: String) -> io::Result<()> {
        let extension = extension.trim().trim_start_matches('.');
        validate_component(extension)?;
        if extension.contains('.')
            || extension.eq_ignore_ascii_case("rtf")
            || extension.eq_ignore_ascii_case("rtfd")
        {
            return Err(invalid(
                "Use a single plain-text extension other than rtf or rtfd.",
            ));
        }
        if !self.extension.eq_ignore_ascii_case(extension) {
            self.previous_extensions
                .push(std::mem::replace(&mut self.extension, extension.into()));
        }
        Ok(())
    }

    pub fn change_folder(&mut self, destination: &Path, migration: Migration) -> io::Result<()> {
        ensure_folder(destination)
            .map_err(|error| contextual("Cannot access the destination folder", error))?;
        let destination = destination.canonicalize()?;
        let probe = destination.join(format!(".scratch-pad-{}", Uuid::new_v4()));
        create_file(&probe, &[])
            .and_then(|()| fs::remove_file(&probe))
            .map_err(|error| contextual("Cannot write to the destination folder", error))?;
        if let Some(source) = &self.folder
            && !matches!(migration, Migration::Switch)
        {
            if source.canonicalize()? == destination {
                return Ok(());
            }
            let notes = self.scan()?;
            if notes.iter().any(|note| destination.starts_with(&note.path)) {
                return Err(invalid("Choose a folder outside a note package."));
            }
            for note in notes {
                let target = destination.join(note.path.file_name().expect("note file name"));
                if let Err(error) = copy_note(&note.path, &target).and_then(|()| {
                    if matches!(migration, Migration::Move) {
                        if note.format == Format::Rtfd {
                            fs::remove_dir_all(&note.path)
                        } else {
                            fs::remove_file(&note.path)
                        }
                    } else {
                        Ok(())
                    }
                }) {
                    return Err(contextual(
                        "Folder transfer stopped. Inspect both folders",
                        error,
                    ));
                }
            }
        }
        self.folder = Some(destination);
        self.selection = None;
        Ok(())
    }

    pub fn create(&self) -> io::Result<Note> {
        let folder = self
            .folder
            .as_deref()
            .ok_or_else(|| invalid("Choose a notes folder."))?;
        let format = self.format;
        let extension = format.extension(self);
        validate_component(extension)?;
        if format == Format::Plain
            && (extension.eq_ignore_ascii_case("rtf") || extension.eq_ignore_ascii_case("rtfd"))
        {
            return Err(invalid(
                "Use a plain-text extension other than rtf or rtfd.",
            ));
        }
        let bytes = Body::default().encode(format)?;
        for number in 1.. {
            let title = if number == 1 {
                "Untitled Note".into()
            } else {
                format!("Untitled Note {number}")
            };
            let path = folder.join(format!("{title}.{extension}"));
            match create_note(&path, format, &bytes) {
                Ok(()) => return Ok(Note { path, format }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        unreachable!()
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Separator {
    Return,
    #[default]
    BlankLine,
    Custom,
}

impl Separator {
    pub const ALL: [Self; 3] = [Self::Return, Self::BlankLine, Self::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Return => "Single Return",
            Self::BlankLine => "Empty Line",
            Self::Custom => "Custom",
        }
    }

    pub fn text(self, custom: &str) -> &str {
        match self {
            Self::Return => "\n",
            Self::BlankLine => "\n\n",
            Self::Custom => custom,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Migration {
    Switch,
    Copy,
    Move,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Note {
    pub path: PathBuf,
    pub format: Format,
}

#[derive(Clone, Default)]
pub(super) struct Body {
    pub text: String,
    pub rich: Option<scribbler::rich_text::RichText>,
}

impl Body {
    fn encode(&self, format: Format) -> io::Result<Vec<u8>> {
        if format == Format::Plain {
            return Ok(self.text.as_bytes().to_vec());
        }
        scribbler::compile::encode_sync_rtf(&self.text, self.rich.as_ref(), None, true)
    }
}

impl Note {
    pub fn title(&self) -> String {
        self.path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    fn payload(&self) -> PathBuf {
        if self.format == Format::Rtfd {
            self.path.join("TXT.rtf")
        } else {
            self.path.clone()
        }
    }

    pub fn read(&self) -> io::Result<Body> {
        let payload = self.payload();
        if !payload.symlink_metadata()?.file_type().is_file() {
            return Err(invalid("The note payload must be a regular file."));
        }
        let bytes = fs::read(payload)?;
        if self.format == Format::Plain {
            return String::from_utf8(bytes)
                .map(|text| Body { text, rich: None })
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
        }
        #[cfg(target_os = "macos")]
        {
            let (text, rich) = scribbler::interchange::decode_rtf_text(&bytes)?;
            Ok(Body { text, rich })
        }
        #[cfg(not(target_os = "macos"))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Rich text Scratch Pad notes require macOS.",
        ))
    }

    pub fn save(&self, body: &Body) -> io::Result<()> {
        let payload = self.payload();
        if !payload.symlink_metadata()?.file_type().is_file() {
            return Err(invalid("The note payload must be a regular file."));
        }
        scribbler::writing::write_output(&body.encode(self.format)?, &payload)
    }

    pub fn rename(&self, title: &str) -> io::Result<Self> {
        let title = title.trim();
        validate_component(title)?;
        let extension = self
            .path
            .extension()
            .ok_or_else(|| invalid("The note has no file extension."))?;
        let mut name = std::ffi::OsString::from(title);
        name.push(".");
        name.push(extension);
        let target = self.path.with_file_name(name);
        if target != self.path {
            rename_without_replacing(&self.path, &target)?;
        }
        Ok(Self {
            path: target,
            format: self.format,
        })
    }
}

fn create_note(path: &Path, format: Format, bytes: &[u8]) -> io::Result<()> {
    if format != Format::Rtfd {
        return create_file(path, bytes);
    }
    fs::create_dir(path)?;
    if let Err(error) = create_file(&path.join("TXT.rtf"), bytes) {
        let _ = fs::remove_dir(path);
        return Err(error);
    }
    Ok(())
}

fn create_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

fn copy_note(source: &Path, destination: &Path) -> io::Result<()> {
    let staging = destination.with_file_name(format!(".scratch-pad-{}", Uuid::new_v4()));
    copy_regular_tree(source, &staging)
        .and_then(|()| rename_without_replacing(&staging, destination))
        .inspect_err(|_| {
            if staging.is_dir() {
                let _ = fs::remove_dir_all(&staging);
            } else {
                let _ = fs::remove_file(&staging);
            }
        })
}

fn copy_regular_tree(source: &Path, destination: &Path) -> io::Result<()> {
    let kind = source.symlink_metadata()?.file_type();
    if kind.is_file() {
        return create_file(destination, &fs::read(source)?);
    }
    if !kind.is_dir() {
        return Err(invalid(
            "Only regular files and note packages can be migrated.",
        ));
    }
    fs::create_dir(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        copy_regular_tree(&entry.path(), &destination.join(entry.file_name()))?;
    }
    Ok(())
}

fn rename_without_replacing(source: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::{
            ffi::{CString, c_char, c_int, c_uint},
            os::unix::ffi::OsStrExt,
        };
        unsafe extern "C" {
            fn renamex_np(
                source: *const c_char,
                destination: *const c_char,
                flags: c_uint,
            ) -> c_int;
        }
        const RENAME_EXCL: c_uint = 0x0000_0004;
        let source = CString::new(source.as_os_str().as_bytes())?;
        let destination = CString::new(destination.as_os_str().as_bytes())?;
        // Both strings are live, NUL-terminated filesystem paths.
        if unsafe { renamex_np(source.as_ptr(), destination.as_ptr(), RENAME_EXCL) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        if destination.try_exists()? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "This note name is taken.",
            ));
        }
        fs::rename(source, destination)
    }
}

fn ensure_folder(path: &Path) -> io::Result<()> {
    if !fs::metadata(path)?.is_dir() {
        return Err(invalid("The notes folder path must be a directory."));
    }
    Ok(())
}

fn validate_component(name: &str) -> io::Result<()> {
    if name.is_empty()
        || name.starts_with('.')
        || name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | ':'))
    {
        return Err(invalid(
            "Choose a nonempty name without leading dots, path separators, or control characters.",
        ));
    }
    Ok(())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn contextual(message: &str, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{message}: {error}"))
}
