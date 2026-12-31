use crate::ui_language::tr;
use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use block2::RcBlock;
use eframe::egui;
use objc2::{runtime::NSObjectProtocol, sel};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSError, NSString, NSURL};
use scribbler::project::{Attachment, Item, Kind, Project};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::Source;

pub(crate) fn eligible(item: &Item) -> bool {
    item.kind == Kind::Text
        && item.children.is_empty()
        && item.text.is_empty()
        && item.script.is_none()
        && (item.has_linked_media() || !item.attachments.is_empty())
}

#[derive(Debug, Eq, PartialEq)]
struct Stamp {
    inode: u64,
    size: u64,
    modified: SystemTime,
    changed: (i64, i64),
}

impl Stamp {
    fn at(path: &Path) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file() {
            return Err(io::Error::other("Expected a regular research file."));
        }
        Ok(Self {
            inode: metadata.ino(),
            size: metadata.len(),
            modified: metadata.modified()?,
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

struct Stage {
    directory: PathBuf,
    file: PathBuf,
    name: String,
    base: [u8; 32],
    observed: Option<Stamp>,
    declined: Option<Stamp>,
}

impl Stage {
    fn create(attachment: &Attachment) -> io::Result<Self> {
        let directory = std::env::temp_dir().join(format!("Scribbler Research {}", Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let name = Path::new(&attachment.name)
            .file_name()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| std::ffi::OsStr::new("Research File"));
        let file = directory.join(name);
        let result = (|| {
            let mut output = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&file)?;
            io::copy(
                &mut base64::read::DecoderReader::new(attachment.data_base64.as_bytes(), &STANDARD),
                &mut output,
            )?;
            let observed = Stamp::at(&file)?;
            Ok(Self {
                directory: directory.clone(),
                file,
                name: attachment.name.clone(),
                base: Sha256::digest(attachment.data_base64.as_bytes()).into(),
                observed: Some(observed),
                declined: None,
            })
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&directory);
        }
        result
    }

    fn matches(&self, attachment: &Attachment) -> bool {
        self.name == attachment.name
            && self.base == <[u8; 32]>::from(Sha256::digest(attachment.data_base64.as_bytes()))
    }

    fn synchronize(
        &mut self,
        item: Option<&mut Item>,
        index: usize,
        confirm_map_replacement: Option<impl FnOnce() -> bool>,
    ) -> io::Result<bool> {
        let stamp = Stamp::at(&self.file)?;
        if self.observed.as_ref() == Some(&stamp) || self.declined.as_ref() == Some(&stamp) {
            return Ok(false);
        }
        let item = item
            .filter(|item| eligible(item) && !item.has_linked_media())
            .ok_or_else(|| io::Error::other("The research item changed or was removed."))?;
        let attachment = item
            .attachments
            .get(index)
            .filter(|attachment| self.matches(attachment))
            .ok_or_else(|| io::Error::other("The project attachment changed separately."))?;
        let bytes = if confirm_map_replacement.is_some() {
            scribbler::rich_text::read_image_file(&self.file)?
        } else {
            fs::read(&self.file)?
        };
        if Stamp::at(&self.file)? != stamp {
            return Ok(false);
        }
        let attachment_name = Path::new(&attachment.name);
        let kind_valid = if confirm_map_replacement.is_some() {
            scribbler::rich_text::validate_image_data(&bytes)
                .ok()
                .is_some_and(|(format, _, _)| {
                    attachment_name
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| {
                            format
                                .extensions_str()
                                .iter()
                                .any(|supported| extension.eq_ignore_ascii_case(supported))
                        })
                })
        } else {
            scribbler::project::ResearchMediaKind::valid_external_edit(attachment_name, &bytes)
        };
        let is_pdf = matches!(
            super::MediaKind::from_name(&attachment.name),
            Some(super::MediaKind::Pdf)
        );
        if !kind_valid || (is_pdf && super::pdf::Document::open(&bytes).is_err()) {
            return Err(io::Error::other(
                "The saved file does not match its media format.",
            ));
        }
        let encoded = STANDARD.encode(bytes);
        let changed = encoded != attachment.data_base64;
        if changed {
            if let Some(confirm) = confirm_map_replacement {
                if !confirm() {
                    self.declined = Some(stamp);
                    return Err(io::Error::other(tr(
                        "The project image was kept. The edited copy remains at the path above.",
                    )));
                }
                // An editor can save again while the warning is displayed.
                if Stamp::at(&self.file)? != stamp {
                    return Ok(false);
                }
            }
            item.attachments[index].data_base64 = encoded;
            item.mark_modified();
        }
        self.base = Sha256::digest(item.attachments[index].data_base64.as_bytes()).into();
        self.observed = Some(stamp);
        self.declined = None;
        Ok(changed)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // Leave uncollected editor changes reachable at the path reported to the user.
        if Stamp::at(&self.file).ok() == self.observed {
            let _ = fs::remove_file(&self.file);
            let _ = fs::remove_dir(&self.directory);
        }
    }
}

#[derive(Default)]
pub(super) struct ExternalEditors {
    stages: BTreeMap<(Uuid, usize), Stage>,
    next_check: Option<Instant>,
    error: Option<String>,
    last_collection_error: Option<String>,
    default_error: Arc<Mutex<Option<String>>>,
}

impl ExternalEditors {
    pub(super) fn synchronize(&mut self, project: &mut Project, force: bool) -> Vec<Uuid> {
        if self.stages.is_empty() {
            return Vec::new();
        }
        let now = Instant::now();
        if !force && self.next_check.is_some_and(|next| now < next) {
            return Vec::new();
        }
        self.next_check = Some(now + Duration::from_secs(1));
        let mut changed = Vec::new();
        let mut collection_error = None;
        for (&(item, index), stage) in &mut self.stages {
            let is_background_attachment = super::MediaKind::from_name(&stage.name)
                .is_some_and(|kind| matches!(kind, super::MediaKind::Image));
            let maps: Vec<_> = project
                .maps
                .iter()
                .filter(|map| is_background_attachment && map.background == item)
                .map(|map| map.title.as_str())
                .collect();
            let confirm = (!maps.is_empty()).then(|| {
                let names = maps.join(", ");
                move || {
                    rfd::MessageDialog::new()
                        .set_level(rfd::MessageLevel::Warning)
                        .set_title(tr("Replace Map Image"))
                        .set_description(format!(
                            "{}\n\n{}",
                            tr("Existing pins may no longer line up. Their positions and links will be kept for review."),
                            names
                        ))
                        .set_buttons(rfd::MessageButtons::YesNo)
                        .show()
                        == rfd::MessageDialogResult::Yes
                }
            });
            match stage.synchronize(project.get_mut(item), index, confirm) {
                Ok(true) => {
                    if is_background_attachment {
                        project.mark_map_background_changed(item);
                    }
                    changed.push(item);
                }
                Ok(false) => {}
                Err(error) => {
                    collection_error = Some(format!(
                        "Could not collect external changes from {}. {error}",
                        stage.file.display()
                    ))
                }
            }
        }
        if collection_error != self.last_collection_error {
            self.error = collection_error.clone().or(self.error.take());
            self.last_collection_error = collection_error;
        }
        changed
    }

    pub(super) fn request_refresh(&mut self) {
        self.next_check = None;
        for stage in self.stages.values_mut() {
            stage.declined = None;
        }
    }

    pub(super) fn unavailable_link(&mut self) {
        self.error = Some(
            "The linked source is unavailable. Relink the research file before opening it.".into(),
        );
    }

    pub(super) fn has_stages(&self) -> bool {
        !self.stages.is_empty()
    }

    pub(super) fn take_error(&mut self) -> Option<String> {
        self.error
            .take()
            .or_else(|| self.default_error.lock().unwrap().take())
    }

    fn path(&mut self, item: Uuid, index: usize, source: Source<'_>) -> io::Result<PathBuf> {
        match source {
            Source::Linked(path) => {
                if !path.metadata()?.is_file() {
                    return Err(io::Error::other("Expected a regular linked file."));
                }
                Ok(path.to_owned())
            }
            Source::Embedded(attachment) => {
                let entry = self.stages.entry((item, index));
                use std::collections::btree_map::Entry;
                let stage = match entry {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(Stage::create(attachment)?),
                };
                if !stage.matches(attachment) {
                    return Err(io::Error::other(format!(
                        "The attached file changed separately. The external copy remains at {}.",
                        stage.file.display()
                    )));
                }
                Ok(stage.file.clone())
            }
        }
    }

    pub(super) fn open(&mut self, item: Uuid, index: usize, source: Source<'_>) {
        let result = self
            .path(item, index, source)
            .and_then(|path| launch(&path, None));
        if let Err(error) = result {
            self.error = Some(format!(
                "{} {error}",
                tr("Could not open this research file.")
            ));
        }
    }

    pub(super) fn other_applications(
        &mut self,
        ui: &mut egui::Ui,
        item: Uuid,
        index: usize,
        source: Source<'_>,
        make_default: bool,
    ) {
        let path = match self.path(item, index, source) {
            Ok(path) => path,
            Err(error) => {
                ui.label(error.to_string());
                return;
            }
        };
        let Some(url) = file_url(&path) else {
            ui.label(tr("Could not identify the research file type."));
            return;
        };
        let workspace = NSWorkspace::sharedWorkspace();
        let apps = workspace.URLsForApplicationsToOpenURL(&url);
        if apps.is_empty() {
            ui.label(tr("No applications registered for this file."));
            return;
        }
        if make_default
            && !workspace.respondsToSelector(sel!(
                setDefaultApplicationAtURL:toOpenContentTypeOfFileAtURL:completionHandler:
            ))
        {
            ui.label(tr(
                "This version of macOS cannot set the default application here.",
            ));
            return;
        }
        for app in apps.iter() {
            let Some(application) = app.path().map(|path| PathBuf::from(path.to_string())) else {
                continue;
            };
            let name = application
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            if ui
                .button(name)
                .on_hover_text(application.display().to_string())
                .clicked()
            {
                match launch(&path, Some(&application)) {
                    Ok(()) if make_default => {
                        let error_target = self.default_error.clone();
                        let ctx = ui.ctx().clone();
                        let message = tr("Could not change the default application.");
                        let completion = RcBlock::new(move |error: *mut NSError| {
                            if let Some(error) = unsafe { error.as_ref() } {
                                *error_target.lock().unwrap() =
                                    Some(format!("{message} {}", error.localizedDescription()));
                                ctx.request_repaint();
                            }
                        });
                        workspace.setDefaultApplicationAtURL_toOpenContentTypeOfFileAtURL_completionHandler(
                            &app, &url, Some(&completion),
                        );
                    }
                    Ok(()) => {}
                    Err(error) => {
                        self.error = Some(format!(
                            "{} {error}",
                            tr("Could not open this research file.")
                        ))
                    }
                }
                ui.close();
            }
        }
    }
}

fn file_url(path: &Path) -> Option<objc2::rc::Retained<NSURL>> {
    Some(NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?)))
}

fn launch(path: &Path, application: Option<&Path>) -> io::Result<()> {
    let mut command = Command::new("/usr/bin/open");
    if let Some(application) = application {
        command.arg("-a").arg(application);
    }
    let absolute = std::path::absolute(path)?;
    // Launch Services can accept a request even when the handler cannot read the file.
    fs::File::open(&absolute).map_err(|error| {
        io::Error::new(error.kind(), format!("{}: {error}", absolute.display()))
    })?;
    let result = command.arg(absolute).output()?;
    if result.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&result.stderr);
    Err(io::Error::other(if error.trim().is_empty() {
        "The system could not launch an application."
    } else {
        error.trim()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(red: u8) -> Vec<u8> {
        let mut output = io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([red, 0, 0, 255]),
        ))
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
        output.into_inner()
    }

    #[test]
    fn map_image_external_replacement_waits_for_consent_and_preserves_declined_edit() {
        let original = image(10);
        let edited = image(30);
        let (mut project, id) = managed("Map.png", &original);
        let mut stage = Stage::create(&project.get(id).unwrap().attachments[0]).unwrap();
        fs::write(&stage.file, &edited).unwrap();

        assert!(
            stage
                .synchronize(project.get_mut(id), 0, Some(|| false))
                .is_err()
        );
        assert_eq!(project.binder_image_bytes(id).unwrap(), original);
        assert_eq!(fs::read(&stage.file).unwrap(), edited);
        assert!(
            !stage
                .synchronize(project.get_mut(id), 0, Some(|| panic!("already declined")))
                .unwrap()
        );

        stage.declined = None;
        assert!(
            stage
                .synchronize(project.get_mut(id), 0, Some(|| true))
                .unwrap()
        );
        assert_eq!(project.binder_image_bytes(id).unwrap(), edited);
    }

    fn managed(name: &str, bytes: &[u8]) -> (Project, Uuid) {
        let mut project = Project::new("Research Edit Test");
        let mut item = Item::new("Research File", Kind::Text);
        let id = item.id;
        item.attachments.push(Attachment {
            name: name.into(),
            data_base64: STANDARD.encode(bytes),
        });
        project.items[1].children.push(item);
        (project, id)
    }

    fn attachment(project: &Project, id: Uuid) -> &Attachment {
        &project.get(id).unwrap().attachments[0]
    }

    #[test]
    fn ree_03_managed_external_edits_reuse_the_same_file_and_persist_on_reopen() {
        let initial = image(10);
        let (mut project, id) = managed("Research image.png", &initial);
        let mut editors = ExternalEditors::default();
        let source = Source::Embedded(attachment(&project, id));
        let path = editors.path(id, 0, source).unwrap();
        assert_eq!(path.file_name().unwrap(), "Research image.png");
        assert_eq!(fs::read(&path).unwrap(), initial);
        assert_eq!(editors.path(id, 0, source).unwrap(), path);
        assert!(editors.synchronize(&mut project, true).is_empty());

        let edited = image(200);
        // Editors often save by replacing the file with a new inode.
        let replacement = path.with_extension("new");
        fs::write(&replacement, &edited).unwrap();
        fs::rename(replacement, &path).unwrap();
        assert_eq!(editors.synchronize(&mut project, true), [id]);
        assert!(editors.take_error().is_none());
        assert_eq!(
            editors
                .path(id, 0, Source::Embedded(attachment(&project, id)))
                .unwrap(),
            path
        );
        assert!(editors.synchronize(&mut project, true).is_empty());

        let project_path = path.with_extension("scbr");
        project.write(&project_path).unwrap();
        let reopened = Project::read(&project_path).unwrap();
        fs::remove_file(project_path).unwrap();
        assert_eq!(
            STANDARD
                .decode(&attachment(&reopened, id).data_base64)
                .unwrap(),
            edited
        );
        drop(editors);
        assert!(!path.exists());
    }

    #[test]
    fn ree_03_pdf_writeback_and_preview_reload_use_the_edited_payload() -> io::Result<()> {
        let make_pdf = |name: &str| {
            let path = std::env::temp_dir().join(format!("scribbler-ree-{}.pdf", Uuid::new_v4()));
            let result = scribbler::print::write_compiled_pdf(
                &[name],
                &[],
                &scribbler::print::PageLayout::default(),
                &|_| None,
                &path,
            )
            .and_then(|()| fs::read(&path));
            let _ = fs::remove_file(path);
            result
        };
        let initial = make_pdf("Initial PDF page")?;
        let edited = make_pdf("Edited PDF page")?;
        assert_ne!(initial, edited);
        let (mut project, id) = managed("Research.pdf", &initial);
        let ctx = egui::Context::default();
        let mut viewer = super::super::MediaViewer::default();
        let path =
            viewer
                .external_editors
                .path(id, 0, Source::Embedded(attachment(&project, id)))?;
        let render = |viewer: &mut super::super::MediaViewer, project: &Project| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    assert!(viewer.draw(ui, project.get(id).unwrap(), false));
                },
            )
        };
        fn presents(shape: &egui::Shape, text: &str) -> bool {
            match shape {
                egui::Shape::Text(shape) => shape.galley.text() == text,
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| presents(shape, text)),
                _ => false,
            }
        }
        let first = render(&mut viewer, &project);
        let rendered = render(&mut viewer, &project);
        assert!(
            rendered
                .shapes
                .iter()
                .chain(&first.shapes)
                .any(|shape| presents(&shape.shape, "Reload Media"))
        );
        assert!(matches!(
            viewer.print_job(project.get(id).unwrap(), false),
            Some(scribbler::print::ResearchPrintJob::Pdf { bytes, .. }) if bytes == initial
        ));

        fs::write(&path, &edited)?;
        assert_eq!(
            viewer.collect_external_edits(&mut project, None),
            (true, None)
        );
        render(&mut viewer, &project);
        assert!(matches!(
            viewer.print_job(project.get(id).unwrap(), false),
            Some(scribbler::print::ResearchPrintJob::Pdf { bytes, .. }) if bytes == edited
        ));

        let broken = project.get_mut(id).unwrap();
        broken.attachments[0].data_base64 = STANDARD.encode(b"bad PDF");
        viewer.invalidate_item(id);
        let failed = render(&mut viewer, &project);
        assert!(
            failed
                .shapes
                .iter()
                .any(|shape| presents(&shape.shape, "Retry Preview"))
        );
        assert!(
            !failed
                .shapes
                .iter()
                .any(|shape| presents(&shape.shape, "Reload Media"))
        );
        Ok(())
    }

    #[test]
    fn ree_04_invalid_write_can_retry_and_a_conflict_preserves_both_versions() {
        let initial = image(10);
        let (mut project, id) = managed("Research image.png", &initial);
        let mut editors = ExternalEditors::default();
        let path = editors
            .path(id, 0, Source::Embedded(attachment(&project, id)))
            .unwrap();
        fs::write(&path, b"interrupted edit").unwrap();
        assert!(editors.synchronize(&mut project, true).is_empty());
        assert!(
            editors
                .take_error()
                .unwrap()
                .contains("does not match its media format")
        );
        assert_eq!(
            STANDARD
                .decode(&attachment(&project, id).data_base64)
                .unwrap(),
            initial
        );

        let first_edit = image(20);
        fs::write(&path, &first_edit).unwrap();
        assert_eq!(editors.synchronize(&mut project, true), [id]);
        assert_eq!(
            STANDARD
                .decode(&attachment(&project, id).data_base64)
                .unwrap(),
            first_edit
        );

        let external_edit = image(30);
        fs::write(&path, &external_edit).unwrap();
        let independent_edit = image(40);
        project.get_mut(id).unwrap().attachments[0].data_base64 =
            STANDARD.encode(&independent_edit);
        assert!(editors.synchronize(&mut project, true).is_empty());
        assert!(editors.take_error().unwrap().contains("changed separately"));
        assert_eq!(
            STANDARD
                .decode(&attachment(&project, id).data_base64)
                .unwrap(),
            independent_edit
        );
        drop(editors);
        assert_eq!(fs::read(&path).unwrap(), external_edit);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn ree_04_unreadable_link_reports_permission_error_and_preserves_project() {
        use std::os::unix::fs::PermissionsExt;

        let (mut project, id) = managed("Research.png", &image(10));
        let mut editors = ExternalEditors::default();
        let staged = editors
            .path(id, 0, Source::Embedded(attachment(&project, id)))
            .unwrap();
        let linked = staged.with_file_name("Denied research.png");
        let bytes = image(20);
        fs::write(&linked, &bytes).unwrap();
        fs::set_permissions(&linked, fs::Permissions::from_mode(0o000)).unwrap();

        let mut item = Item::new("Denied link", Kind::Text);
        item.external_media = Some(linked.clone());
        let linked_id = item.id;
        project.items[1].children.push(item);
        let before = project.clone();

        assert!(linked.metadata().unwrap().is_file());
        if fs::File::open(&linked).is_ok() {
            // A privileged test runner can read mode-000 files.
            fs::remove_file(linked).unwrap();
            return;
        }
        assert_eq!(
            launch(&linked, None).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        editors.open(linked_id, 0, Source::Linked(&linked));
        let error = editors.take_error().unwrap();
        assert!(error.contains("Could not open this research file"));
        assert!(error.contains("Denied research.png"));
        assert_eq!(project, before);

        fs::set_permissions(&linked, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read(&linked).unwrap(), bytes);
        fs::remove_file(linked).unwrap();
    }

    #[test]
    fn ree_01_and_04_linked_and_unsupported_targets_and_failure_preserve_project() {
        let (mut project, id) = managed("Research.custom-type", b"original");
        let mut editors = ExternalEditors::default();
        let item = project.get(id).unwrap();
        assert!(eligible(item));
        let staged = editors
            .path(id, 0, Source::Embedded(attachment(&project, id)))
            .unwrap();
        let linked = staged.with_file_name("Linked.custom-type");
        fs::write(&linked, b"separate linked file").unwrap();
        let before = project.clone();
        assert_eq!(
            editors.path(id, 1, Source::Linked(&linked)).unwrap(),
            linked
        );
        fs::write(&linked, b"externally saved").unwrap();
        assert!(editors.synchronize(&mut project, true).is_empty());
        assert_eq!(project, before);
        fs::remove_file(&linked).unwrap();
        editors.open(id, 1, Source::Linked(&linked));
        assert!(
            editors
                .take_error()
                .unwrap()
                .contains("Could not open this research file")
        );
        assert_eq!(project, before);
        assert!(!eligible(&Item::new("Folder", Kind::Folder)));
        let item = project.get_mut(id).unwrap();
        item.text = "Manuscript text".into();
        assert!(!eligible(item));
    }
}
