use std::{
    fs, io,
    path::{Path, PathBuf},
};

use super::{Project, ProjectError};

pub struct SaveAsReplacement {
    destination: PathBuf,
    #[cfg(target_os = "macos")]
    revision: Revision,
}

impl SaveAsReplacement {
    pub fn capture(
        destination: &Path,
        source: Option<&Path>,
    ) -> Result<Option<Self>, ProjectError> {
        if let Some(source) = source
            && (destination == source
                || (destination.file_name() == source.file_name()
                    && same_parent(destination, source)))
        {
            return Err(ProjectError::Invalid(
                "the Save As destination is the source project",
            ));
        }
        match fs::symlink_metadata(destination) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
            Ok(metadata) if !metadata.is_file() => {
                return Err(ProjectError::Invalid(
                    "the Save As destination is not a regular file",
                ));
            }
            Ok(_) => {}
        }
        #[cfg(target_os = "macos")]
        {
            let revision = Revision::capture(destination)?;
            revision.check_source(source)?;
            Ok(Some(Self {
                destination: destination.to_owned(),
                revision,
            }))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = source;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Replacing an existing project is unavailable on this platform.",
            )
            .into())
        }
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    /// Publish a replacement only for the captured version, returning any retained displaced file.
    pub fn publish(
        self,
        project: &Project,
        source: Option<&Path>,
    ) -> Result<Option<PathBuf>, ProjectError> {
        #[cfg(target_os = "macos")]
        {
            self.publish_with(project, source, crate::file_exchange::exchange_files)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (project, source);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Replacing an existing project is unavailable on this platform.",
            )
            .into())
        }
    }

    #[cfg(target_os = "macos")]
    fn publish_with(
        self,
        project: &Project,
        source: Option<&Path>,
        exchange: impl FnMut(&Path, &Path) -> io::Result<()>,
    ) -> Result<Option<PathBuf>, ProjectError> {
        self.revision.check_source(source)?;
        project.stage_and_publish(&self.destination, true, |staged, retain_staged| {
            crate::file_exchange::replace_verified(
                staged,
                &self.destination,
                |path| {
                    self.revision.check_source(source)?;
                    self.revision.verify(path)
                },
                retain_staged,
                exchange,
            )?;
            // After this point the replacement is committed, even if cleanup fails.
            Ok(fs::remove_file(staged).err().map(|_| staged.to_owned()))
        })
    }
}

fn same_parent(first: &Path, second: &Path) -> bool {
    fn canonical_parent(path: &Path) -> io::Result<PathBuf> {
        path.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .canonicalize()
    }
    canonical_parent(first)
        .is_ok_and(|first| canonical_parent(second).is_ok_and(|second| first == second))
}

#[cfg(target_os = "macos")]
use {
    sha2::{Digest, Sha256},
    std::{
        fs::{File, Metadata, OpenOptions},
        io::{Read, Seek, SeekFrom},
        os::unix::fs::{MetadataExt, OpenOptionsExt},
        time::SystemTime,
    },
};

#[cfg(target_os = "macos")]
#[derive(PartialEq, Eq)]
struct Fingerprint {
    device: u64,
    inode: u64,
    modified: SystemTime,
    digest: [u8; 32],
}

#[cfg(target_os = "macos")]
struct Revision {
    // Keep the confirmed inode alive until publication completes.
    _file: File,
    fingerprint: Fingerprint,
}

#[cfg(target_os = "macos")]
impl Revision {
    fn capture(path: &Path) -> Result<Self, ProjectError> {
        let (mut file, fingerprint) = Self::read(path)?;
        file.seek(SeekFrom::Start(0))?;
        let (_, needs_upgrade) = Project::read_file(&file)?;
        if needs_upgrade {
            return Err(ProjectError::Invalid(
                "the Save As destination is not a current native project",
            ));
        }
        let revision = Self {
            _file: file,
            fingerprint,
        };
        revision.verify(path)?;
        Ok(revision)
    }

    fn check_source(&self, source: Option<&Path>) -> io::Result<()> {
        if let Some(path) = source
            && let Ok(metadata) = fs::metadata(path)
            && self.same_file(&metadata)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The Save As destination is the source project.",
            ));
        }
        Ok(())
    }

    fn same_file(&self, metadata: &Metadata) -> bool {
        metadata.dev() == self.fingerprint.device && metadata.ino() == self.fingerprint.inode
    }

    fn read(path: &Path) -> io::Result<(File, Fingerprint)> {
        // macOS SDK sys/fcntl.h. Reject symlinks and avoid waiting on a raced-in FIFO.
        const O_NOFOLLOW: i32 = 0x100;
        const O_NONBLOCK: i32 = 0x0004;
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(O_NOFOLLOW | O_NONBLOCK)
            .open(path)?;
        let before = file.metadata()?;
        if !before.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The Save As destination is not a regular file.",
            ));
        }
        let mut hash = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        let after = fs::symlink_metadata(path)?;
        let modified = before.modified()?;
        if !after.is_file()
            || after.dev() != before.dev()
            || after.ino() != before.ino()
            || after.len() != before.len()
            || after.modified()? != modified
        {
            return Err(Self::changed());
        }
        Ok((
            file,
            Fingerprint {
                device: before.dev(),
                inode: before.ino(),
                modified,
                digest: hash.finalize().into(),
            },
        ))
    }

    fn verify(&self, path: &Path) -> io::Result<()> {
        if Self::read(path).is_ok_and(|(_, fingerprint)| fingerprint == self.fingerprint) {
            Ok(())
        } else {
            Err(Self::changed())
        }
    }

    fn changed() -> io::Error {
        io::Error::other("The Save As destination changed. Choose it again before replacing it.")
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn save_as_refuses_unsupported_sources_and_a_changed_approved_destination() {
        let root = std::env::temp_dir().join(format!("scribbler-save-as-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("Source.scbr");
        let destination = root.join("Destination.scbr");
        let a = Project::new("A");
        let b = Project::new("B");
        a.write(&source).unwrap();
        fs::write(&destination, "Unrelated").unwrap();
        assert!(SaveAsReplacement::capture(&destination, Some(&source)).is_err());
        assert_eq!(fs::read_to_string(&destination).unwrap(), "Unrelated");
        fs::remove_file(&destination).unwrap();
        fs::hard_link(&source, &destination).unwrap();
        assert!(SaveAsReplacement::capture(&destination, Some(&source)).is_err());

        b.write(&destination).unwrap();
        let approved = SaveAsReplacement::capture(&destination, Some(&source))
            .unwrap()
            .unwrap();
        let changed = Project::new("Independently changed");
        changed.write(&destination).unwrap();
        assert!(approved.publish(&a, Some(&source)).is_err());
        assert_eq!(Project::read(&source).unwrap(), a);
        assert_eq!(Project::read(&destination).unwrap(), changed);

        for symbolic in [true, false] {
            b.write(&destination).unwrap();
            let approved = SaveAsReplacement::capture(&destination, Some(&source))
                .unwrap()
                .unwrap();
            fs::remove_file(&destination).unwrap();
            if symbolic {
                std::os::unix::fs::symlink(&source, &destination).unwrap();
            } else {
                fs::hard_link(&source, &destination).unwrap();
            }
            assert!(approved.publish(&a, Some(&source)).is_err());
            assert_eq!(Project::read(&source).unwrap(), a);
            assert_eq!(Project::read(&destination).unwrap(), a);
            fs::remove_file(&destination).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn save_as_recovers_both_copies_when_change_races_with_exchange() {
        for rollback in [true, false] {
            let root = std::env::temp_dir().join(format!("scribbler-save-race-{}", Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let source = root.join("Source.scbr");
            let destination = root.join("Destination.scbr");
            let a = Project::new("A");
            let b = Project::new("B");
            let changed = Project::new("Racing edit to B");
            a.write(&source).unwrap();
            b.write(&destination).unwrap();
            let approved = SaveAsReplacement::capture(&destination, Some(&source))
                .unwrap()
                .unwrap();
            let mut staged_path = None;
            let mut attempts = 0;
            let error = approved
                .publish_with(&a, Some(&source), |staged, target| {
                    attempts += 1;
                    staged_path = Some(staged.to_owned());
                    if attempts == 1 {
                        changed.write(target).unwrap();
                    } else if !rollback {
                        return Err(io::Error::other("Rollback unavailable"));
                    }
                    crate::file_exchange::exchange_files(staged, target)
                })
                .unwrap_err();
            let staged = staged_path.unwrap();
            assert_eq!(attempts, 2);
            assert!(error.to_string().contains(&staged.display().to_string()));
            assert_eq!(Project::read(&source).unwrap(), a);
            let active = Project::read(&destination).unwrap();
            let retained = Project::read(&staged).unwrap();
            assert_eq!(
                (active, retained),
                if rollback { (changed, a) } else { (a, changed) }
            );
            fs::remove_dir_all(root).unwrap();
        }
    }
}
