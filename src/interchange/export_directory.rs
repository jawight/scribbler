use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) fn publish<T>(
    destination: &Path,
    populate: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    let name = destination.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "Export requires a folder name")
    })?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let destination = parent.join(name);

    match fs::symlink_metadata(&destination) {
        Ok(_) => return Err(destination_exists()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut staging = StagingDirectory::create(parent, name)?;
    let result = populate(&staging.path)?;
    rename_exclusive(&staging.path, &destination).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            destination_exists()
        } else {
            error
        }
    })?;
    staging.published = true;
    Ok(result)
}

fn destination_exists() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Choose a new export folder name.",
    )
}

struct StagingDirectory {
    path: PathBuf,
    published: bool,
}

impl StagingDirectory {
    fn create(parent: &Path, destination_name: &OsStr) -> io::Result<Self> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }

        loop {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let name = format!(".scribbler-export-{}-{id}", std::process::id());
            if destination_name
                .as_encoded_bytes()
                .eq_ignore_ascii_case(name.as_bytes())
            {
                continue;
            }
            let path = parent.join(name);
            match builder.create(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        published: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for StagingDirectory {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn rename_exclusive(source: &Path, destination: &Path) -> io::Result<()> {
    use std::ffi::{CString, c_char, c_int, c_uint};
    use std::os::unix::ffi::OsStrExt;

    const RENAME_EXCL: c_uint = 0x00000004;
    unsafe extern "C" {
        fn renamex_np(source: *const c_char, destination: *const c_char, flags: c_uint) -> c_int;
    }
    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    // Both path pointers refer to live, NUL-terminated strings.
    let result = unsafe { renamex_np(source.as_ptr(), destination.as_ptr(), RENAME_EXCL) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn rename_exclusive(source: &Path, destination: &Path) -> io::Result<()> {
    const RENAME_NOREPLACE: std::ffi::c_uint = 1;
    rename_directory(source, destination, RENAME_NOREPLACE)
}

#[cfg(target_os = "linux")]
pub(crate) fn exchange_directories(source: &Path, destination: &Path) -> io::Result<()> {
    const RENAME_EXCHANGE: std::ffi::c_uint = 2;
    rename_directory(source, destination, RENAME_EXCHANGE)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn exchange_directories(source: &Path, destination: &Path) -> io::Result<()> {
    crate::file_exchange::exchange_files(source, destination)
}

#[cfg(target_os = "linux")]
fn rename_directory(source: &Path, destination: &Path, flags: std::ffi::c_uint) -> io::Result<()> {
    use std::ffi::{CString, c_char, c_int, c_uint};
    use std::os::unix::ffi::OsStrExt;

    const AT_FDCWD: c_int = -100;
    unsafe extern "C" {
        fn renameat2(
            source_dir: c_int,
            source: *const c_char,
            destination_dir: c_int,
            destination: *const c_char,
            flags: c_uint,
        ) -> c_int;
    }
    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    // Both path pointers refer to live, NUL-terminated strings.
    let result = unsafe {
        renameat2(
            AT_FDCWD,
            source.as_ptr(),
            AT_FDCWD,
            destination.as_ptr(),
            flags,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn rename_exclusive(_source: &Path, _destination: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Atomic export folder publication is unavailable on this platform",
    ))
}

pub(super) fn safe_name(title: &str) -> String {
    let mut name = String::new();
    for ch in title.chars() {
        if name.len() + ch.len_utf8() > 180 {
            break;
        }
        name.push(if ch.is_control() || "/\\:<>|\"?*".contains(ch) {
            '_'
        } else {
            ch
        });
    }
    let name = name.trim_matches(|ch: char| ch.is_whitespace() || ch == '.');
    if name.is_empty() {
        "Untitled".into()
    } else {
        name.into()
    }
}

pub(super) fn with_suffix(base: &str, suffix: &str) -> String {
    if Path::new(base)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(suffix))
    {
        base.into()
    } else {
        format!("{base}.{suffix}")
    }
}

pub(super) fn available_path(
    directory: &Path,
    name: &str,
    names: &mut HashSet<String>,
    file: bool,
) -> io::Result<PathBuf> {
    for attempt in 1.. {
        let candidate = if attempt == 1 {
            name.to_owned()
        } else if file && let Some((stem, suffix)) = name.rsplit_once('.') {
            format!("{stem} ({attempt}).{suffix}")
        } else {
            format!("{name} ({attempt})")
        };
        if names.contains(&candidate.to_lowercase()) {
            continue;
        }
        let path = directory.join(&candidate);
        match fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                names.insert(candidate.to_lowercase());
                return Ok(path);
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;

    fn test_directory() -> io::Result<StagingDirectory> {
        StagingDirectory::create(&std::env::temp_dir(), OsStr::new(""))
    }

    #[test]
    fn publishes_only_after_population() -> io::Result<()> {
        let root = test_directory()?;
        let destination = root.path.join("Batch");
        publish(&destination, |staging| {
            assert!(!destination.exists());
            fs::write(staging.join("First.md"), "First")?;
            assert!(!destination.exists());
            fs::write(staging.join("Second.md"), "Second")
        })?;

        assert_eq!(fs::read_to_string(destination.join("First.md"))?, "First");
        assert_eq!(fs::read_to_string(destination.join("Second.md"))?, "Second");
        assert_eq!(fs::read_dir(&root.path)?.count(), 1);
        Ok(())
    }

    #[test]
    fn cleans_up_failed_population() -> io::Result<()> {
        let root = test_directory()?;
        let destination = root.path.join("Batch");
        let error = publish::<()>(&destination, |staging| {
            fs::write(staging.join("First.md"), "First")?;
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "test"))
        })
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_dir(&root.path)?.count(), 0);
        Ok(())
    }

    #[test]
    fn preserves_destination_created_during_population() -> io::Result<()> {
        use std::os::unix::fs::symlink;

        let root = test_directory()?;
        let directory = root.path.join("Directory");
        let file = root.path.join("File");
        let link = root.path.join("Link");

        for destination in [&directory, &file, &link] {
            let error = publish(destination, |staging| {
                fs::write(staging.join("First.md"), "First")?;
                if destination == &directory {
                    fs::create_dir(destination)
                } else if destination == &file {
                    fs::write(destination, "Existing")
                } else {
                    symlink("Missing", destination)
                }
            })
            .unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        }

        assert_eq!(fs::read_dir(directory)?.count(), 0);
        assert_eq!(fs::read_to_string(file)?, "Existing");
        assert_eq!(fs::read_link(link)?, Path::new("Missing"));
        assert_eq!(fs::read_dir(&root.path)?.count(), 3);
        Ok(())
    }
}
