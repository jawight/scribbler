use std::{
    cell::RefCell,
    cmp::Ordering,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use objc2_foundation::{
    NSData, NSString, NSURL, NSURLBookmarkCreationOptions, NSURLBookmarkResolutionOptions,
};
use serde::{Deserialize, Serialize};

use crate::{Preferences, Workspace};

pub(super) const ADD: &str = "Add Project to Favorites";
pub(super) const REMOVE: &str = "Remove Project from Favorites";
pub(super) const MENU: &str = "Favorite Projects";
pub(super) const CLEAR: &str = "Clear Favorites";

thread_local! {
    static ACTIVE: RefCell<Option<(isize, PathBuf)>> = const { RefCell::new(None) };
}

pub(super) fn publish(workspace: &Workspace, ctx: &eframe::egui::Context) {
    let window = eframe::macos_window_number(ctx);
    let path = (!workspace.startup)
        .then_some(workspace.path.as_deref())
        .flatten();
    let current = window.zip(path);
    ACTIVE.with_borrow_mut(|active| {
        if active
            .as_ref()
            .map(|(window, path)| (*window, path.as_path()))
            != current
        {
            *active = current.map(|(window, path)| (window, path.to_owned()));
        }
    });
}

pub(super) fn active(window: isize) -> Option<PathBuf> {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .filter(|(owner, _)| *owner == window)
            .map(|(_, path)| path.clone())
    })
}

pub(super) fn storage() -> io::Result<PathBuf> {
    Preferences::local_path()
        .map(|path| path.with_file_name("favorite-projects.json"))
        .ok_or_else(|| io::Error::other("The local application support folder is unavailable."))
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Favorites(Vec<Vec<u8>>);

impl Favorites {
    pub(super) fn read(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(data) => serde_json::from_slice(&data).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        scribbler::writing::write_output(&serde_json::to_vec(self)?, path)
    }

    fn position(&self, path: &Path) -> Option<usize> {
        self.0.iter().position(|bookmark| {
            resolve(bookmark).is_some_and(|candidate| same_file(&candidate, path))
        })
    }

    pub(super) fn contains(&self, path: &Path) -> bool {
        self.position(path).is_some()
    }

    pub(super) fn toggle(mut self, path: &Path, storage: &Path) -> io::Result<()> {
        if let Some(position) = self.position(path) {
            self.0.remove(position);
        } else {
            // Check the source before creating a reference. An unsaved project has no path.
            fs::metadata(path)?;
            self.0.push(bookmark(path)?);
        }
        self.write(storage)
    }

    pub(super) fn refresh(mut self, storage: &Path) -> io::Result<Vec<PathBuf>> {
        let count = self.0.len();
        let mut available = Vec::new();
        self.0.retain(|bookmark| {
            let Some(path) = resolve(bookmark) else {
                return true;
            };
            match path.metadata() {
                Ok(_) => available.push(path),
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound && volume_available(&path) =>
                {
                    return false;
                }
                Err(_) => {}
            }
            true
        });
        if count != self.0.len() {
            self.write(storage)?;
        }
        available.sort_by(|left, right| compare_filename(left, right));
        Ok(available)
    }

    pub(super) fn clear(storage: &Path, confirm: impl FnOnce() -> bool) -> io::Result<()> {
        if confirm() {
            Self::default().write(storage)?;
        }
        Ok(())
    }
}

/// A normal Scribbler save publishes a replacement file with a new filesystem identity.
pub(super) struct PinnedSave {
    storage: PathBuf,
    before: Vec<u8>,
}

impl PinnedSave {
    pub(super) fn prepare(preferences: Option<&Path>, path: &Path) -> Option<Self> {
        let storage = preferences?.with_file_name("favorite-projects.json");
        let favorites = Favorites::read(&storage).ok()?;
        let before = favorites.0[favorites.position(path)?].clone();
        Some(Self { storage, before })
    }

    pub(super) fn published(self, path: &Path) -> io::Result<()> {
        let mut favorites = Favorites::read(&self.storage)?;
        if let Some(current) = favorites
            .0
            .iter_mut()
            .find(|current| **current == self.before)
        {
            *current = bookmark(path)?;
            favorites.write(&self.storage)?;
        }
        Ok(())
    }
}

fn bookmark(path: &Path) -> io::Result<Vec<u8>> {
    objc2::rc::autoreleasepool(|_| {
        let url = NSURL::from_file_path(path)
            .ok_or_else(|| io::Error::other("Could not create a file URL for this project."))?;
        url.bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
            NSURLBookmarkCreationOptions::empty(),
            None,
            None,
        )
        .map(|data| data.to_vec())
        .map_err(|error| io::Error::other(error.localizedDescription().to_string()))
    })
}

fn resolve(bookmark: &[u8]) -> Option<PathBuf> {
    objc2::rc::autoreleasepool(|_| {
        let data = NSData::with_bytes(bookmark);
        // No relative base and no stale-status output are needed. A failed resolution
        // must leave the bookmark in storage for a later menu refresh.
        unsafe {
            NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
                &data,
                NSURLBookmarkResolutionOptions::WithoutUI
                    | NSURLBookmarkResolutionOptions::WithoutMounting,
                None,
                std::ptr::null_mut(),
            )
        }
        .ok()?
        .to_file_path()
    })
}

fn same_file(left: &Path, right: &Path) -> bool {
    left == right
        || left
            .metadata()
            .ok()
            .zip(right.metadata().ok())
            .is_some_and(|(left, right)| left.dev() == right.dev() && left.ino() == right.ino())
}

fn volume_available(path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix("/Volumes") else {
        return true;
    };
    relative
        .components()
        .next()
        .is_some_and(|volume| Path::new("/Volumes").join(volume.as_os_str()).is_dir())
}

fn compare_filename(left: &Path, right: &Path) -> Ordering {
    let name = |path: &Path| {
        NSString::from_str(
            &path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy(),
        )
    };
    (name(left).localizedCaseInsensitiveCompare(&name(right)) as isize).cmp(&0)
}

pub(super) fn show_clear_dialog(
    target: &mut Option<eframe::egui::ViewportId>,
    workspace: &mut Workspace,
    ctx: &eframe::egui::Context,
) {
    use eframe::egui::{Id, Modal};

    if *target != Some(ctx.viewport_id()) {
        return;
    }
    let dialog = Modal::new(Id::new("clear favorite projects")).show(ctx, |ui| {
        ui.heading("Clear Favorite Projects?");
        ui.label("Remove all pins from Favorite Projects?");
        ui.horizontal(|ui| {
            let cancel = ui.button("Cancel").clicked();
            let clear = ui.button("Clear Favorites").clicked();
            (cancel, clear)
        }).inner
    });
    let (cancel, clear) = dialog.inner;
    if cancel || clear || dialog.should_close() {
        *target = None;
    }
    if clear && let Err(error) = storage().and_then(|location| Favorites::clear(&location, || true)) {
        workspace.problem = Some(format!("Could not clear Favorite Projects. {error}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> io::Result<Self> {
            let root =
                std::env::temp_dir().join(format!("scribbler-favorites-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root)?;
            Ok(Self(root.canonicalize()?))
        }

        fn storage(&self) -> PathBuf {
            self.0.join("favorite-projects.json")
        }

        fn project(&self, name: &str) -> io::Result<PathBuf> {
            let path = self.0.join(name);
            fs::write(&path, name)?;
            Ok(path)
        }

        fn pin(&self, path: &Path) -> io::Result<()> {
            Favorites::read(&self.storage())?.toggle(path, &self.storage())
        }

        fn visible(&self) -> io::Result<Vec<PathBuf>> {
            Favorites::read(&self.storage())?.refresh(&self.storage())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn favorites_survive_reloading_and_clearing_recents_and_sort_by_filename() -> io::Result<()> {
        let fixture = Fixture::new()?;
        let first = fixture.project("zeta.scbr")?;
        let second = fixture.project("Alpha.scbr")?;
        fixture.pin(&first)?;
        fixture.pin(&second)?;

        let preferences_path = fixture.0.join("preferences.json");
        let mut preferences = Preferences::default();
        preferences.visit_project(&first);
        preferences.visit_project(&second);
        preferences.write(&preferences_path)?;
        let mut reopened = Preferences::read(&preferences_path)?;
        reopened.recent_projects.clear();
        reopened.write(&preferences_path)?;

        assert_eq!(fixture.visible()?, [second.clone(), first.clone()]);
        assert!(Favorites::read(&fixture.storage())?.contains(&second));
        fixture.pin(&second)?;
        assert_eq!(fixture.visible()?, [first]);
        assert_eq!(fs::read_to_string(second)?, "Alpha.scbr");
        Ok(())
    }

    #[test]
    fn favorite_follows_a_project_replaced_by_save_then_moved_before_refresh() -> io::Result<()> {
        let fixture = Fixture::new()?;
        let path = fixture.project("Original.scbr")?;
        fixture.pin(&path)?;
        let prepared =
            PinnedSave::prepare(Some(&fixture.0.join("preferences.json")), &path).unwrap();
        let inode = fs::metadata(&path)?.ino();
        scribbler::writing::write_output(b"Saved edits", &path)?;
        assert_ne!(fs::metadata(&path)?.ino(), inode);
        prepared.published(&path)?;
        let moved = fixture.0.join("Moved.scbr");
        fs::rename(path, &moved)?;
        assert_eq!(fixture.visible()?, [moved.clone()]);
        assert_eq!(fs::read(moved)?, b"Saved edits");
        Ok(())
    }

    #[test]
    fn favorite_resolves_project_after_rename_and_move() -> io::Result<()> {
        let fixture = Fixture::new()?;
        let source = fixture.project("Old.scbr")?;
        fixture.pin(&source)?;
        let parent = fixture.0.join("Elsewhere");
        fs::create_dir(&parent)?;
        let destination = parent.join("New.scbr");
        fs::rename(source, &destination)?;
        assert_eq!(fixture.visible()?, [destination.clone()]);
        assert!(Favorites::read(&fixture.storage())?.contains(&destination));
        fixture.pin(&destination)?;
        assert!(fixture.visible()?.is_empty());
        assert_eq!(fs::read_to_string(destination)?, "Old.scbr");
        Ok(())
    }

    #[test]
    fn clear_requires_confirmation_and_preserves_projects_and_unresolved_pins_until_confirmed()
    -> io::Result<()> {
        let fixture = Fixture::new()?;
        let path = fixture.project("Available.scbr")?;
        let unresolved = vec![1, 2, 3];
        let storage = fixture.storage();
        Favorites(vec![bookmark(&path)?, unresolved.clone()]).write(&storage)?;
        assert_eq!(fixture.visible()?, [path.clone()]);
        assert_eq!(Favorites::read(&storage)?.0[1], unresolved);
        Favorites::clear(&storage, || false)?;
        assert_eq!(Favorites::read(&storage)?.0.len(), 2);
        Favorites::clear(&storage, || true)?;
        assert!(fixture.visible()?.is_empty());
        assert_eq!(fs::read_to_string(path)?, "Available.scbr");
        Ok(())
    }

    #[test]
    fn refresh_removes_only_references_that_resolve_to_a_missing_location() -> io::Result<()> {
        let fixture = Fixture::new()?;
        let source = fixture.project("Missing.scbr")?;
        let bookmark = bookmark(&source)?;
        let unresolved = vec![1, 2, 3];
        let storage = fixture.storage();
        Favorites(vec![bookmark.clone(), unresolved.clone()]).write(&storage)?;
        fs::remove_file(&source)?;
        let resolved = resolve(&bookmark);
        assert!(fixture.visible()?.is_empty());
        let stored = Favorites::read(&storage)?.0;
        assert!(stored.contains(&unresolved));
        assert_eq!(stored.contains(&bookmark), resolved.is_none());
        Ok(())
    }
}
