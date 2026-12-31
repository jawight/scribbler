use super::{
    ScrivenerImport, export_directory, has_extension, invalid, member_exists, open_regular,
};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const LOCK: &str = "Files/user.lock";
const LOCK_LIMIT: u64 = 16 * 1024;

#[derive(Debug, Default)]
pub struct LocalScrivener {
    pub platform: &'static str,
    pub hosts: Vec<String>,
    pub users: Vec<String>,
    pub application: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum OwnershipWarning {
    Copied {
        source: PathBuf,
    },
    AlreadyOpen {
        owner: Option<String>,
        host: Option<String>,
        application: Option<String>,
        application_path: Option<String>,
        different_local_application: bool,
    },
}

pub fn warning(
    path: &Path,
    local: impl FnOnce() -> LocalScrivener,
) -> io::Result<Option<OwnershipWarning>> {
    let root = source_directory(path).canonicalize()?;
    let lock = root.join(LOCK);
    if !member_exists(&root, &lock)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    open_regular(&lock)?
        .take(LOCK_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    let record = match std::str::from_utf8(&bytes) {
        Ok(record) if bytes.len() as u64 <= LOCK_LIMIT => record,
        _ => "",
    };
    Ok(classify(&root, record, &local()))
}

pub fn source_directory(path: &Path) -> &Path {
    if has_extension(path, "scrivx") {
        path.parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        path
    }
}

fn classify(root: &Path, text: &str, local: &LocalScrivener) -> Option<OwnershipWarning> {
    let mut fields = BTreeMap::new();
    let mut complete = true;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        match line.split_once('=') {
            Some((key, value)) if fields.insert(key, value).is_none() => {}
            _ => complete = false,
        }
    }
    let field = |name| fields.get(name).copied().filter(|value| !value.is_empty());
    let host = field("host");
    let owner = field("user");
    let app = field("app");
    let recorded_path = field("project_path")
        .map(Path::new)
        .filter(|path| path.is_absolute());
    let application = field("app_path");
    let local_host = field("platform") == Some(local.platform)
        && host.is_some_and(|host| {
            local
                .hosts
                .iter()
                .any(|name| name.eq_ignore_ascii_case(host))
        });
    let local_user = fields.contains_key("user")
        && owner.is_none_or(|user| local.users.iter().any(|name| name == user));
    let identifiable = complete
        && fields.len() == 7
        && local_host
        && local_user
        && app == Some("Scrivener")
        && field("uuid").is_some_and(|value| Uuid::parse_str(value).is_ok());
    let same_application = match (application, &local.application) {
        (Some(recorded), Some(current)) => same_path(Path::new(recorded), current),
        _ => false,
    };
    if identifiable
        && same_application
        && let Some(recorded) = recorded_path
        && !same_path(recorded, root)
    {
        return Some(OwnershipWarning::Copied {
            source: recorded.into(),
        });
    }
    Some(OwnershipWarning::AlreadyOpen {
        owner: owner.map(display_field),
        host: host.map(display_field),
        application: app.map(display_field),
        application_path: application.map(display_field),
        different_local_application: identifiable && application.is_some() && !same_application,
    })
}

fn display_field(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect()
}

fn same_path(left: &Path, right: &Path) -> bool {
    left == right
        || match (left.canonicalize(), right.canonicalize()) {
            (Ok(left), Ok(right)) => left == right,
            _ => false,
        }
}

/// Create an independent package, then validate the duplicate before keeping it.
pub fn duplicate(
    selected: &Path,
    destination: &Path,
    validate: impl FnOnce(&Path) -> io::Result<ScrivenerImport>,
) -> io::Result<(PathBuf, ScrivenerImport)> {
    let source = source_directory(selected).canonicalize()?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let name = destination
        .file_name()
        .ok_or_else(|| invalid("Choose a new project name."))?;
    let destination = parent.join(name);
    if !has_extension(&destination, "scriv") {
        return Err(invalid("Choose a .scriv package name."));
    }
    if destination.starts_with(&source) {
        return Err(invalid(
            "Choose a destination outside the selected project package.",
        ));
    }

    let manifest = if has_extension(selected, "scrivx") {
        source.join(
            selected
                .file_name()
                .ok_or_else(|| invalid("Missing manifest name."))?,
        )
    } else {
        // Allow the same manifest recovery possibilities as ordinary Open.
        super::find_manifest(&source, true)?
    };
    let manifest_name = Path::new(name).with_extension("scrivx");
    let result = export_directory::publish(&destination, |staging| {
        copy_and_open(&source, &manifest, staging, &manifest_name, validate)
    })
    .map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            io::Error::new(error.kind(), "Choose a new project name.")
        } else {
            error
        }
    })?;
    Ok((destination, result))
}

fn copy_and_open(
    source: &Path,
    manifest: &Path,
    staging: &Path,
    manifest_name: &Path,
    validate: impl FnOnce(&Path) -> io::Result<ScrivenerImport>,
) -> io::Result<ScrivenerImport> {
    let members = inventory(source)?;
    for (relative, state) in &members {
        let input = source.join(relative);
        if relative.as_os_str().is_empty() || input == manifest {
            continue;
        }
        let output = staging.join(relative);
        if state.directory {
            fs::create_dir(output)?;
        } else {
            copy_file(&input, &output)?;
        }
    }
    let duplicate_manifest = staging.join(manifest_name);
    if member_exists(source, manifest)? {
        copy_file(manifest, &duplicate_manifest)?;
    }
    let converted = validate(&duplicate_manifest)?;
    if inventory(source)? != members {
        return Err(invalid(
            "The source changed during copying. Wait for the writer to finish and retry.",
        ));
    }
    Ok(converted)
}

#[derive(PartialEq, Eq)]
struct MemberState {
    directory: bool,
    bytes: u64,
    modified: std::time::SystemTime,
}

fn inventory(source: &Path) -> io::Result<BTreeMap<PathBuf, MemberState>> {
    let mut members = BTreeMap::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        if relative == Path::new(LOCK) {
            continue;
        }
        let path = source.join(&relative);
        let metadata = fs::symlink_metadata(&path)?;
        let directory = metadata.is_dir();
        if directory {
            for entry in fs::read_dir(path)? {
                pending.push(relative.join(entry?.file_name()));
            }
        } else if !metadata.is_file() {
            return Err(invalid(
                "The source contains a member that is not a regular file.",
            ));
        }
        members.insert(
            relative,
            MemberState {
                directory,
                bytes: metadata.len(),
                modified: metadata.modified()?,
            },
        );
    }
    Ok(members)
}

fn copy_file(source: &Path, destination: &Path) -> io::Result<()> {
    let mut contents = open_regular(source)?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    io::copy(&mut contents, &mut output)?;
    output.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local() -> LocalScrivener {
        LocalScrivener {
            platform: "mac",
            hosts: vec!["local-host".into()],
            users: vec!["Local Writer".into()],
            application: Some("/Applications/Scrivener.app".into()),
        }
    }

    const RECORD: &str = "platform=mac\nhost=local-host\nuser=\nuuid=dd10e542-06a7-4d72-af54-3f59a83788f3\napp=Scrivener\nproject_path=/projects/Source.scriv\napp_path=/Applications/Scrivener.app";

    #[test]
    fn project_ownership_classifies_copied_local_records_and_warns_for_same_path_writers() {
        let local = local();
        assert_eq!(
            classify(Path::new("/projects/Copied.scriv"), RECORD, &local),
            Some(OwnershipWarning::Copied {
                source: "/projects/Source.scriv".into()
            })
        );
        assert!(matches!(
            classify(Path::new("/projects/Source.scriv"), RECORD, &local),
            Some(OwnershipWarning::AlreadyOpen {
                different_local_application: false,
                ..
            })
        ));
        assert!(matches!(
            classify(
                Path::new("/projects/Copied.scriv"),
                &RECORD.replace("/Applications/Scrivener.app", "/Other/Scrivener.app"),
                &local,
            ),
            Some(OwnershipWarning::AlreadyOpen {
                different_local_application: true,
                ..
            })
        ));
        assert!(matches!(
            classify(
                Path::new("/projects/Copied.scriv"),
                &RECORD.replace("local-host", "different-host").replace("user=", "user=Other Writer"),
                &local,
            ),
            Some(OwnershipWarning::AlreadyOpen { owner: Some(owner), host: Some(host), .. })
                if owner == "Other Writer" && host == "different-host"
        ));
        assert!(matches!(
            classify(Path::new("/projects/Copied.scriv"), "host=local-host\napp=Another App", &local),
            Some(OwnershipWarning::AlreadyOpen { application: Some(app), .. }) if app == "Another App"
        ));
    }
}
