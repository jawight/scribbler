use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use eframe::egui;
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSData, NSString};
use scribbler::project::{Attachment, Item};
use uuid::Uuid;

use super::{MediaKind, MediaViewer, Source};
use crate::Workspace;

pub(super) fn available(source: Source<'_>) -> bool {
    MediaKind::from_name(source.name()).is_none() && source.linked_path().is_none_or(Path::is_file)
}

pub(super) fn open(source: Source<'_>) -> io::Result<()> {
    use crate::copyholders::external::macos::{quick_look, quick_look_retaining};

    match source {
        Source::Linked(path) => {
            let metadata = fs::metadata(path)?;
            if !metadata.is_file() {
                return Err(io::Error::other(
                    "Linked research source is not a regular file.",
                ));
            }
            File::open(path)?;
            quick_look(path)
        }
        Source::Embedded(attachment) => {
            let staged = StagedPreview::create(attachment)?;
            let path = staged.path.clone();
            quick_look_retaining(&path, staged)
        }
    }
}

struct StagedPreview {
    path: PathBuf,
    directory: PathBuf,
}

impl StagedPreview {
    fn create(attachment: &Attachment) -> io::Result<Self> {
        let directory = std::env::temp_dir().join(format!("Scribbler Preview {}", Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let name = Path::new(&attachment.name)
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("Research File"));
        let staged = Self {
            path: directory.join(name),
            directory,
        };
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o400)
            .open(&staged.path)?;
        super::write_attachment(attachment, &mut file)?;
        Ok(staged)
    }
}

impl Drop for StagedPreview {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.directory);
    }
}

pub(super) fn system_icon(ctx: &egui::Context, source: Source<'_>) -> Option<egui::TextureHandle> {
    let size = 24 * 1024 * 1024;
    let pixels = objc2::rc::autoreleasepool(|_| {
        // AppKit resolves its file icon before any content is decoded by Scribbler.
        unsafe {
            let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
            let image: Option<Retained<AnyObject>> = if let Some(path) = source.linked_path() {
                let path = NSString::from_str(path.to_str()?);
                msg_send![&*workspace, iconForFile: &*path]
            } else {
                let extension = Path::new(source.name())
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or("");
                let extension = NSString::from_str(extension);
                msg_send![&*workspace, iconForFileType: &*extension]
            };
            let image = image?;
            let tiff: Option<Retained<AnyObject>> = msg_send![&*image, TIFFRepresentation];
            let tiff = tiff?;
            let bitmap: Option<Retained<AnyObject>> =
                msg_send![class!(NSBitmapImageRep), imageRepWithData: &*tiff];
            let bitmap = bitmap?;
            let properties: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
            const PNG_FILE_TYPE: usize = 4;
            let png: Option<Retained<NSData>> = msg_send![
                &*bitmap, representationUsingType: PNG_FILE_TYPE, properties: &*properties
            ];
            let png = png?;
            if png.is_empty() || png.len() > size {
                return None;
            }
            crate::rich_view::decode_image_with_size(png.as_bytes_unchecked())
                .ok()
                .map(|(pixels, _)| pixels)
        }
    })?;
    Some(super::texture(ctx, source.name(), pixels))
}

impl MediaViewer {
    fn selected_quick_look_source<'a>(
        &self,
        item: &'a Item,
        secondary: bool,
    ) -> Option<Source<'a>> {
        if !super::can_open_in_external_editor(item) {
            return None;
        }
        if let Some(preview) = self.panes[usize::from(secondary)]
            .as_ref()
            .filter(|preview| preview.item == item.id)
            && let Some(attachment) = item.attachments.get(preview.selected)
        {
            return Some(Source::Embedded(attachment));
        }
        item.linked_media()
            .map(Source::Linked)
            .or_else(|| item.attachments.first().map(Source::Embedded))
    }
}

impl Workspace {
    fn quick_look_source(&self) -> Option<Source<'_>> {
        let pane = self.active_secondary;
        let location = self.pane_location(pane)?;
        if location.selection.len() > 1 {
            return None;
        }
        self.media_viewer
            .selected_quick_look_source(self.project.get(location.primary)?, pane)
            .filter(|&source| available(source))
    }

    pub(crate) fn research_quick_look_menu(&mut self, ui: &mut egui::Ui) {
        let source = self.quick_look_source();
        if ui
            .add_enabled(source.is_some(), egui::Button::new("in Quick Look"))
            .clicked()
            && let Some(source) = source
        {
            if let Err(error) = open(source) {
                self.problem = Some(format!("Could not open Quick Look. {error}"));
            }
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use scribbler::project::Kind;

    use super::*;
    use crate::media_view::{Magnification, Preview};

    fn attachment(name: &str) -> Attachment {
        Attachment {
            name: name.into(),
            data_base64: "AAEC/w==".into(),
        }
    }

    #[test]
    fn stages_original_bytes_under_original_basename_until_dropped() {
        let staged = StagedPreview::create(&attachment("../Research.pages")).unwrap();
        let directory = staged.directory.clone();
        assert_eq!(staged.path, directory.join("Research.pages"));
        assert_eq!(fs::read(&staged.path).unwrap(), [0, 1, 2, 255]);
        assert_eq!(
            fs::metadata(&staged.path).unwrap().permissions().mode() & 0o777,
            0o400
        );
        assert_eq!(
            fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(staged);
        assert!(!directory.exists());
    }

    #[test]
    fn restricts_quick_look_to_unsupported_research_for_the_active_pane() {
        let mut item = Item::new("Research", Kind::Text);
        item.attachments = vec![attachment("Research.pages"), attachment("Appendix.pdf")];
        let mut viewer = MediaViewer::default();
        viewer.panes[1] = Some(Preview {
            item: item.id,
            selected: 1,
            linked_path: None,
            media: Err(io::Error::other("Viewer unavailable")),
            magnification: Magnification::new(MediaKind::Pdf),
            needs_reload: false,
        });
        assert!(available(
            viewer.selected_quick_look_source(&item, false).unwrap()
        ));
        assert!(!available(
            viewer.selected_quick_look_source(&item, true).unwrap()
        ));

        item.text = "Manuscript".into();
        assert!(viewer.selected_quick_look_source(&item, false).is_none());
        item.text.clear();
        item.kind = Kind::Folder;
        assert!(viewer.selected_quick_look_source(&item, false).is_none());
    }

    #[test]
    fn menu_uses_the_active_editor_and_rejects_ambiguous_selection() {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let first_item = workspace.project.get_mut(first).unwrap();
        first_item.text.clear();
        first_item.attachments.push(attachment("Primary.pages"));
        let mut second_item = Item::new("Research", Kind::Text);
        second_item
            .attachments
            .push(attachment("Secondary.numbers"));
        let second = second_item.id;
        workspace
            .project
            .add_relative(second_item, Some(first))
            .unwrap();

        assert_eq!(
            workspace.quick_look_source().unwrap().name(),
            "Primary.pages"
        );
        workspace.binder_selection = vec![first, second];
        assert!(workspace.quick_look_source().is_none());
        workspace.secondary = Some(second);
        workspace.active_secondary = true;
        assert_eq!(
            workspace.quick_look_source().unwrap().name(),
            "Secondary.numbers"
        );
    }

    #[test]
    fn linked_research_recovers_after_the_file_returns() {
        let staged = StagedPreview::create(&attachment("Research.pages")).unwrap();
        let path = staged.path.clone();
        fs::remove_file(&path).unwrap();
        let mut item = Item::new("Research", Kind::Text);
        item.external_media = Some(path.clone());
        let viewer = MediaViewer::default();
        let source = viewer.selected_quick_look_source(&item, false).unwrap();
        assert_eq!(source.linked_path(), Some(path.as_path()));
        assert!(!available(source));
        assert_eq!(open(source).unwrap_err().kind(), io::ErrorKind::NotFound);
        fs::write(&path, b"Research").unwrap();
        assert!(available(source));
        assert_eq!(fs::read(&path).unwrap(), b"Research");
    }
}
