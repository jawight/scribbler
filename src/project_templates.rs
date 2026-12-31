use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::project::Project;

pub const EXTENSION: &str = "scribbler-template";
pub const CATEGORIES: [&str; 6] = [
    "All",
    "Blank",
    "Fiction",
    "Non-Fiction",
    "Scriptwriting",
    "Miscellaneous",
];
pub const GETTING_STARTED: &str = "Getting Started";

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum Choice {
    Blank,
    Essay,
    Fiction,
    Script,
    Miscellaneous,
    Tutorial,
    Custom(Uuid, String),
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct DefaultChoice {
    pub choice: Choice,
    pub from_all: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Metadata {
    pub title: String,
    pub category: String,
    pub icon: Option<Vec<u8>>,
    pub starter_styles: bool,
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            title: String::new(),
            category: "Miscellaneous".into(),
            icon: None,
            starter_styles: true,
        }
    }
}

#[derive(Deserialize, Serialize)]
pub struct Starter {
    pub id: Uuid,
    pub metadata: Metadata,
    pub project: Project,
}

impl Starter {
    pub fn choice(&self, path: &Path) -> Choice {
        Choice::Custom(
            self.id,
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
        )
    }
}

pub struct Entry {
    pub choice: Choice,
    pub title: String,
    pub category: String,
    pub icon: Option<Vec<u8>>,
    pub path: Option<PathBuf>,
}

pub fn catalog(directory: Option<&Path>, show_tutorial: bool) -> Vec<Entry> {
    let mut entries: Vec<_> = [
        (Choice::Blank, "Blank", "Blank"),
        (Choice::Essay, "Essay", "Non-Fiction"),
        (Choice::Fiction, "Story", "Fiction"),
        (Choice::Script, "Screenplay", "Scriptwriting"),
        (Choice::Miscellaneous, "Notebook", "Miscellaneous"),
    ]
    .into_iter()
    .map(|(choice, title, category)| Entry {
        choice,
        title: title.into(),
        category: category.into(),
        icon: None,
        path: None,
    })
    .collect();
    let mut custom = Vec::new();
    if let Some(directory) = directory
        && let Ok(files) = fs::read_dir(directory)
    {
        for file in files.flatten() {
            let path = file.path();
            if let Ok(starter) = read(&path) {
                let Some(filename) = file.file_name().into_string().ok() else {
                    continue;
                };
                custom.push(Entry {
                    choice: Choice::Custom(starter.id, filename),
                    title: starter.metadata.title,
                    category: starter.metadata.category,
                    icon: starter.metadata.icon,
                    path: Some(path),
                });
            }
        }
    }
    custom.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    entries.extend(custom);
    if show_tutorial {
        entries.push(Entry {
            choice: Choice::Tutorial,
            title: "Interactive Tutorial".into(),
            category: GETTING_STARTED.into(),
            icon: None,
            path: None,
        });
    }
    entries
}

pub fn eligible(entry: &Entry, category: &str) -> bool {
    entry.category == category || (category == "All" && entry.category != GETTING_STARTED)
}

pub fn initial_selection(entries: &[Entry], default: Option<&DefaultChoice>) -> (String, Choice) {
    if let Some(default) = default
        && let Some(entry) = entries.iter().find(|entry| entry.choice == default.choice)
    {
        let category = if default.from_all && eligible(entry, "All") {
            "All"
        } else {
            &entry.category
        };
        return (category.into(), entry.choice.clone());
    }
    ("All".into(), Choice::Blank)
}

pub fn read(path: &Path) -> io::Result<Starter> {
    Ok(read_with_bytes(path)?.0)
}

pub fn read_with_bytes(path: &Path) -> io::Result<(Starter, Vec<u8>)> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid("Choose a regular template file."));
    }
    let bytes = fs::read(path)?;
    let mut starter = match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case(EXTENSION) => {
            serde_json::from_slice::<Starter>(&bytes).map_err(io::Error::other)?
        }
        Some(ext) if ext.eq_ignore_ascii_case("scbr") => {
            let (project, _) =
                Project::read_document(bytes.as_slice()).map_err(io::Error::other)?;
            Starter {
                id: project.id,
                metadata: Metadata::default(),
                project,
            }
        }
        _ => return Err(invalid("Unsupported template format.")),
    };
    starter.project.validate().map_err(io::Error::other)?;
    if starter.metadata.title.trim().is_empty() {
        starter.metadata.title = stem(path).into();
    }
    starter.metadata.category = normalize_category(&starter.metadata.category)?;
    Ok((starter, bytes))
}

pub fn normalize_category(category: &str) -> io::Result<String> {
    let category = category.trim();
    if category.is_empty() {
        return Ok("Miscellaneous".into());
    }
    if ["All", "Getting Started"]
        .iter()
        .any(|name| name.eq_ignore_ascii_case(category))
        || category.chars().any(char::is_control)
    {
        return Err(invalid("Choose a valid category name."));
    }
    Ok(CATEGORIES
        .iter()
        .find(|name| name.eq_ignore_ascii_case(category))
        .map_or(category, |name| *name)
        .into())
}

pub fn update_metadata(metadata: &mut Metadata) -> io::Result<String> {
    let title = metadata.title.trim();
    let filename: String = title
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => ch,
        })
        .collect();
    let filename = filename.trim_matches(['.', ' ']);
    if title.is_empty()
        || filename.is_empty()
        || filename.eq_ignore_ascii_case("Blank")
        || title.chars().any(char::is_control)
        || filename.len() > 200
    {
        return Err(invalid("Enter a valid template title. Blank is reserved."));
    }
    metadata.title = title.into();
    metadata.category = normalize_category(&metadata.category)?;
    Ok(filename.into())
}

pub fn native_path(directory: &Path, filename: &str) -> PathBuf {
    directory.join(format!("{filename}.{EXTENSION}"))
}

pub fn stem(path: &Path) -> &str {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Untitled")
}

pub fn keep_both(directory: &Path, filename: &str, starter: &mut Starter) -> io::Result<PathBuf> {
    for suffix in 2u32.. {
        let title = format!("{filename} {suffix}");
        let path = native_path(directory, &title);
        starter.metadata.title = title;
        match publish(&path, starter, false) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("template suffix space exhausted")
}

pub fn publish(path: &Path, starter: &Starter, overwrite: bool) -> io::Result<()> {
    publish_bytes(
        path,
        &serde_json::to_vec(starter).map_err(io::Error::other)?,
        overwrite,
    )
}

pub fn publish_bytes(path: &Path, bytes: &[u8], overwrite: bool) -> io::Result<()> {
    publish_with(path, bytes, overwrite, |_| Ok(()))
}

pub fn publish_with(
    path: &Path,
    bytes: &[u8],
    overwrite: bool,
    prepare: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    if overwrite && fs::symlink_metadata(path).is_ok_and(|file| !file.is_file()) {
        return Err(invalid("The destination is not a regular file."));
    }
    let directory = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(directory)?;
    let stage = directory.join(format!(".{}.tmp", Uuid::new_v4()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&stage)?;
    let result = (|| {
        file.write_all(bytes)?;
        prepare(&stage)?;
        file.sync_all()?;
        drop(file);
        if overwrite {
            fs::rename(&stage, path)
        } else {
            fs::hard_link(&stage, path)
        }
    })();
    let _ = fs::remove_file(stage);
    result
}

pub fn edit(path: &Path, mut metadata: Metadata) -> io::Result<PathBuf> {
    let mut starter = read(path)?;
    let filename = update_metadata(&mut metadata)?;
    let rename = metadata.title != starter.metadata.title;
    starter.metadata = metadata;
    let directory = path
        .parent()
        .ok_or_else(|| invalid("Template has no directory."))?;
    let destination = if rename || path.extension().and_then(|ext| ext.to_str()) != Some(EXTENSION)
    {
        native_path(directory, &filename)
    } else {
        path.to_owned()
    };
    if destination == path {
        publish(path, &starter, true)?;
    } else {
        publish(&destination, &starter, false)?;
        if let Err(error) = fs::remove_file(path) {
            return match fs::remove_file(&destination) {
                Ok(()) => Err(error),
                Err(cleanup) => Err(io::Error::other(format!(
                    "{error}. Could not remove {} after the failed rename. {cleanup}",
                    destination.display()
                ))),
            };
        }
    }
    Ok(destination)
}

pub fn rename_category(entries: &[Entry], old: &str, new: &str) -> io::Result<String> {
    let new = normalize_category(new)?;
    if new == old {
        return Ok(new);
    }
    if CATEGORIES.contains(&new.as_str()) || CATEGORIES.contains(&old) || old == GETTING_STARTED {
        return Err(invalid("Choose a custom category name."));
    }
    let mut failed = Vec::new();
    for entry in entries.iter().filter(|entry| entry.category == old) {
        let Some(path) = &entry.path else { continue };
        let result = read(path).and_then(|mut starter| {
            if starter.choice(path) != entry.choice || starter.metadata.category != old {
                return Err(invalid("The template changed after it was selected."));
            }
            starter.metadata.category.clone_from(&new);
            if path.extension().and_then(|ext| ext.to_str()) == Some(EXTENSION) {
                return publish(path, &starter, true);
            }
            edit(path, starter.metadata).map(|_| ())
        });
        if let Err(error) = result {
            failed.push(format!("{} ({error})", path.display()));
        }
    }
    if failed.is_empty() {
        Ok(new)
    } else {
        Err(io::Error::other(format!(
            "Some templates could not be moved to {new}. {}",
            failed.join(", ")
        )))
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
