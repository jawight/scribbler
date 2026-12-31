use crate::ui_language::tr;
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use eframe::egui::{self, ColorImage, TextureHandle};
use scribbler::print::ResearchPrintJob;
#[cfg(target_os = "macos")]
use scribbler::project::ResearchMediaKind;
use scribbler::project::{Attachment, Item};
use uuid::Uuid;

use crate::editor_zoom::{self, Command};

#[cfg(target_os = "macos")]
mod external_editor;
mod image_tools;
#[cfg(target_os = "macos")]
pub(crate) mod macos_types;
#[cfg(target_os = "macos")]
mod quick_look;
#[cfg(target_os = "macos")]
pub(super) use external_editor::eligible as can_open_in_external_editor;
pub(super) mod web_archive;

pub(super) fn web_archive_link_preference(ctx: &egui::Context, open_in_browser: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("web archive links"), open_in_browser));
}

#[cfg(target_os = "macos")]
pub(crate) mod pdf;
#[cfg(target_os = "macos")]
mod playback;
#[cfg(target_os = "macos")]
pub(super) use playback::Transport;

const MAX_MEDIA_BYTES: usize = 25 * 1024 * 1024;

#[derive(Clone, Copy)]
enum MediaKind {
    Image,
    WebArchive,
    #[cfg(target_os = "macos")]
    Pdf,
    #[cfg(target_os = "macos")]
    SystemImage,
    #[cfg(target_os = "macos")]
    Audiovisual,
    #[cfg(target_os = "macos")]
    Generic,
}

impl MediaKind {
    fn from_name(name: &str) -> Option<Self> {
        match Path::new(name)
            .extension()?
            .to_str()?
            .to_ascii_lowercase()
            .as_str()
        {
            "png" | "jpg" | "jpeg" => Some(Self::Image),
            "webarchive" => Some(Self::WebArchive),
            #[cfg(target_os = "macos")]
            "pdf" => Some(Self::Pdf),
            #[cfg(target_os = "macos")]
            extension
                if ResearchMediaKind::Audiovisual
                    .extensions()
                    .contains(&extension) =>
            {
                Some(Self::Audiovisual)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MediaZoom {
    Manual(f32),
    Width,
    Page,
    ShrinkWidth,
}

impl MediaZoom {
    fn scale(self, available: egui::Vec2, natural: egui::Vec2) -> f32 {
        let width = available.x.max(1.0) / natural.x;
        match self {
            Self::Manual(scale) => scale,
            Self::Width => width,
            Self::Page => width.min(available.y.max(1.0) / natural.y),
            Self::ShrinkWidth => width.min(1.0),
        }
    }
}

struct Magnification {
    mode: MediaZoom,
    persistent: bool,
    displayed: f32,
}

impl Magnification {
    fn new(kind: MediaKind) -> Self {
        #[cfg(target_os = "macos")]
        let pdf = matches!(kind, MediaKind::Pdf);
        #[cfg(not(target_os = "macos"))]
        let pdf = {
            let _ = kind;
            false
        };
        Self {
            mode: if pdf {
                MediaZoom::Width
            } else {
                MediaZoom::ShrinkWidth
            },
            persistent: false,
            displayed: 1.0,
        }
    }

    fn command(&mut self, command: Command, pdf: bool) {
        match command {
            Command::In | Command::Out if !self.persistent || pdf => {
                let current = match self.mode {
                    MediaZoom::Manual(scale) => scale,
                    _ => self.displayed,
                };
                let next = editor_zoom::step(current * 100.0, command == Command::In);
                self.mode = MediaZoom::Manual(next / 100.0);
            }
            Command::Width if pdf => self.mode = MediaZoom::Width,
            Command::Page if pdf => self.mode = MediaZoom::Page,
            _ => {}
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, id: egui::Id, pdf: bool) -> Option<MediaZoom> {
        for command in editor_zoom::take_commands(ui, id) {
            self.command(command, pdf);
        }
        let mut fit_once = None;
        egui::Panel::bottom(id.with("media zoom footer")).show_inside(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut percent = (self.displayed * 1000.0).round() / 10.0;
                if ui
                    .add_enabled(
                        !self.persistent,
                        egui::DragValue::new(&mut percent)
                            .range(1.0..=1600.0)
                            .suffix("%"),
                    )
                    .changed()
                {
                    self.mode = MediaZoom::Manual(percent / 100.0);
                }
                if pdf {
                    if ui.button(tr("Actual Size")).clicked() {
                        self.mode = MediaZoom::Manual(1.0);
                    }
                    ui.selectable_value(&mut self.mode, MediaZoom::Width, "Automatically Resize");
                    if ui.button(tr("Size to Fit")).clicked() {
                        fit_once = Some(MediaZoom::Width);
                    }
                } else {
                    fit_once = self.image_fit_controls(ui);
                }
            });
        });
        fit_once
    }

    fn image_fit_controls(&mut self, ui: &mut egui::Ui) -> Option<MediaZoom> {
        let fit_once = ui
            .add_enabled(!self.persistent, egui::Button::new("Fit"))
            .clicked()
            .then_some(MediaZoom::Page);
        if ui.checkbox(&mut self.persistent, "Scale to Fit").changed() {
            self.mode = if self.persistent {
                MediaZoom::Page
            } else {
                MediaZoom::Manual(self.displayed)
            };
        }
        fit_once
    }

    fn layout(
        &mut self,
        fit_once: Option<MediaZoom>,
        viewport: egui::Vec2,
        native: egui::Vec2,
    ) -> egui::Vec2 {
        if let Some(fit) = fit_once {
            self.mode = MediaZoom::Manual(fit.scale(viewport, native));
        }
        self.displayed = self.mode.scale(viewport, native);
        native * self.displayed
    }
}

enum Media {
    WebArchive(Box<web_archive::Viewer>),
    Image {
        texture: TextureHandle,
        bytes: Vec<u8>,
        native_size: egui::Vec2,
        tools: image_tools::ImageTools,
    },
    #[cfg(target_os = "macos")]
    Playback(playback::Player),
    #[cfg(target_os = "macos")]
    Generic {
        external: Option<playback::ManagedFile>,
        icon: Option<TextureHandle>,
    },
    #[cfg(target_os = "macos")]
    Pdf {
        document: pdf::Document,
        bytes: Vec<u8>,
        page: usize,
        texture: TextureHandle,
        activated: Option<scribbler::pdf_proof::Destination>,
        find: Option<pdf::Find>,
    },
}

impl Media {
    fn load(ctx: &egui::Context, name: &str, kind: MediaKind, bytes: Vec<u8>) -> io::Result<Self> {
        match kind {
            MediaKind::WebArchive => web_archive::Viewer::load(ctx, &bytes)
                .map(|viewer| Self::WebArchive(Box::new(viewer))),
            MediaKind::Image => {
                let (pixels, native_size) = crate::rich_view::decode_image_with_size(&bytes)?;
                Ok(Self::Image {
                    texture: texture(ctx, name, pixels),
                    bytes,
                    native_size,
                    tools: Default::default(),
                })
            }
            #[cfg(target_os = "macos")]
            MediaKind::Pdf => {
                let document = pdf::Document::open(&bytes)?;
                let pixels = document.render(0)?;
                Ok(Self::Pdf {
                    document,
                    bytes,
                    page: 0,
                    activated: None,
                    find: None,
                    texture: texture(ctx, name, pixels),
                })
            }
            #[cfg(target_os = "macos")]
            MediaKind::SystemImage | MediaKind::Audiovisual => {
                unreachable!("System media uses a file URL")
            }
            #[cfg(target_os = "macos")]
            MediaKind::Generic => Ok(Self::Generic {
                external: None,
                icon: None,
            }),
        }
    }

    fn draw(
        &mut self,
        ui: &mut egui::Ui,
        pane: bool,
        reference: bool,
        zoom_id: egui::Id,
        magnification: &mut Magnification,
        search: Option<&mut crate::find_view::FindView>,
    ) -> Option<egui::scroll_area::ScrollAreaOutput<egui::Vec2>> {
        let focus = zoom_id.with("preview content");
        #[cfg(target_os = "macos")]
        let mut highlight = None;
        #[cfg(target_os = "macos")]
        let mut scroll_to_match = false;
        let (texture, mut natural, error, pdf, mut image_tools) = match self {
            Self::WebArchive(viewer) => {
                let browser = ui
                    .data(|data| data.get_temp::<bool>(egui::Id::new("web archive links")))
                    .unwrap_or(true);
                viewer.draw_with_find(ui, zoom_id, browser, search);
                return None;
            }
            #[cfg(target_os = "macos")]
            Self::Playback(_) | Self::Generic { .. } => return None,
            Self::Image {
                texture,
                native_size,
                tools,
                ..
            } => (texture, *native_size, None::<io::Error>, false, Some(tools)),
            #[cfg(target_os = "macos")]
            Self::Pdf {
                document,
                page,
                texture,
                bytes,
                find,
                ..
            } => {
                let mut target = *page;
                let pages = document.pages();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(*page > 0, egui::Button::new(tr("Previous")))
                        .clicked()
                    {
                        target = page.saturating_sub(1);
                    }
                    ui.label(crate::ui_language::pdf_page(*page + 1, pages));
                    if ui
                        .add_enabled(*page + 1 < pages, egui::Button::new(tr("Next")))
                        .clicked()
                    {
                        target += 1;
                    }
                });
                if let Some(search) = search {
                    let find = find.get_or_insert_with(|| pdf::Find::new(bytes));
                    if find.eligible() {
                        let selected = find.selected_text().map(str::to_owned);
                        search.read_only(
                            ui,
                            focus,
                            selected.as_deref(),
                            |query, case, direction| {
                                if let Some(page) = find.navigate(query, case, direction, target) {
                                    target = page;
                                    scroll_to_match = true;
                                    true
                                } else {
                                    false
                                }
                            },
                        );
                        highlight = find.highlight(document, target);
                    }
                }
                let error = if target != *page {
                    match document.render(target) {
                        Ok(pixels) => {
                            texture.set(pixels, egui::TextureOptions::LINEAR);
                            *page = target;
                            None
                        }
                        Err(error) => Some(error),
                    }
                } else {
                    None
                };
                let natural = document
                    .page_size(*page)
                    .unwrap_or_else(|_| texture.size_vec2());
                (texture, natural, error, true, None)
            }
        };
        if let Some(error) = error {
            ui.label(format!("{} {error}", tr("Could not read page.")));
        }
        let previous = magnification.displayed;
        let mut fit_once = magnification.controls(ui, zoom_id, pdf);
        let scroll_namespace = if pdf { "research preview" } else { "research image" };
        let salt = (scroll_namespace, pane, zoom_id);
        if let Some(tools) = image_tools.as_deref_mut() {
            fit_once = tools.palette(ui, zoom_id, magnification).or(fit_once);
            natural = tools.natural_size(natural);
            tools.reset_scroll_on_first_draw(ui, salt);
        }
        editor_zoom::register(ui, zoom_id, focus, !magnification.persistent, pdf);
        let mut scroll = egui::ScrollArea::both().id_salt(salt);
        if reference {
            scroll = scroll.auto_shrink([false, false]);
        }
        let viewport = ui.available_size();
        let scaled = magnification.layout(fit_once, viewport, natural);
        if magnification.displayed != previous {
            ui.ctx().request_repaint();
        }
        let rendered = scroll.show(ui, |ui| {
            let rect = if let Some(tools) = image_tools.as_deref_mut() {
                let (rect, _) = ui.allocate_exact_size(scaled, egui::Sense::hover());
                tools.paint(ui, rect, texture.id());
                rect
            } else {
                ui.add(egui::Image::new((texture.id(), natural)).fit_to_exact_size(scaled))
                    .rect
            };
            let response = ui.interact(rect, focus, egui::Sense::click());
            if let Some(tools) = image_tools.as_deref_mut() {
                tools.open_palette(&response);
                if scaled.x > viewport.x || scaled.y > viewport.y {
                    response.clone().on_hover_cursor(egui::CursorIcon::Grab);
                }
            }
            if response.clicked() {
                response.request_focus();
            }
            #[cfg(target_os = "macos")]
            if let Some(highlight) = highlight {
                let at = |point: egui::Pos2| rect.min + point.to_vec2() * rect.size();
                let rect = egui::Rect::from_two_pos(at(highlight.min), at(highlight.max));
                ui.painter().rect_filled(
                    rect,
                    1.0,
                    ui.visuals().selection.bg_fill.gamma_multiply(0.55),
                );
                if scroll_to_match {
                    ui.scroll_to_rect(rect, Some(egui::Align::Center));
                }
            }
            let point = response
                .interact_pointer_pos()
                .filter(|_| response.clicked())
                .map(|point| {
                    let offset = point - rect.min;
                    (offset / rect.size()).to_pos2()
                });
            (scaled, point)
        });
        #[cfg(target_os = "macos")]
        if !reference
            && let Some(point) = rendered.inner.1
            && let Self::Pdf {
                document,
                page,
                activated,
                ..
            } = self
        {
            *activated = document.proof_link_at(*page, point);
        }
        Some(egui::scroll_area::ScrollAreaOutput {
            inner: rendered.inner.0,
            id: rendered.id,
            state: rendered.state,
            content_size: rendered.content_size,
            inner_rect: rendered.inner_rect,
        })
    }
}

fn texture(ctx: &egui::Context, name: &str, pixels: ColorImage) -> TextureHandle {
    ctx.load_texture(name, pixels, egui::TextureOptions::LINEAR)
}

fn decode_attachment(attachment: &Attachment) -> io::Result<Vec<u8>> {
    let data = &attachment.data_base64;
    if data.len() > MAX_MEDIA_BYTES.div_ceil(3) * 4 {
        return Err(io::Error::other("Media exceeds the 25 MB preview limit."));
    }
    let bytes = STANDARD.decode(data).map_err(io::Error::other)?;
    if bytes.len() > MAX_MEDIA_BYTES {
        return Err(io::Error::other("Media exceeds the 25 MB preview limit."));
    }
    Ok(bytes)
}

#[derive(Clone, Copy)]
enum Source<'a> {
    Linked(&'a Path),
    Embedded(&'a Attachment),
}

fn card_image_source(item: &Item) -> Option<Source<'_>> {
    if item.kind != scribbler::project::Kind::Text || !item.text.is_empty() {
        return None;
    }
    item.linked_media()
        .map(Source::Linked)
        .into_iter()
        .chain(item.attachments.iter().map(Source::Embedded))
        .find(|source| matches!(MediaKind::from_name(source.name()), Some(MediaKind::Image)))
}

fn explicit_card_image(item: &Item) -> Option<&Attachment> {
    item.card_image.as_ref().filter(|_| item.show_card_image)
}

fn decode_explicit_card_image(name: &str, bytes: &[u8]) -> Option<ColorImage> {
    let format = match Path::new(name)
        .extension()?
        .to_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => image::ImageFormat::Png,
        "jpg" | "jpeg" => image::ImageFormat::Jpeg,
        _ => return None,
    };
    if image::guess_format(bytes).ok()? != format {
        return None;
    }
    crate::rich_view::decode_image(bytes).ok()
}

pub(super) fn card_image_bytes(item: &Item) -> Option<Vec<u8>> {
    if let Some(attachment) = explicit_card_image(item)
        && let Ok(bytes) = decode_attachment(attachment)
        && decode_explicit_card_image(&attachment.name, &bytes).is_some()
    {
        return Some(bytes);
    }
    card_image_source(item)?.bytes().ok()
}

pub(super) fn card_thumbnail(ui: &egui::Ui, item: &Item) -> Option<TextureHandle> {
    if let Some(attachment) = explicit_card_image(item)
        && let Some(thumbnail) = cached_card_thumbnail(
            ui,
            egui::Id::new(("explicit board thumbnail", item.id)),
            Source::Embedded(attachment),
            |bytes| decode_explicit_card_image(&attachment.name, bytes),
        )
    {
        return Some(thumbnail);
    }
    cached_card_thumbnail(
        ui,
        egui::Id::new(("board thumbnail", item.id)),
        card_image_source(item)?,
        |bytes| crate::rich_view::decode_image(bytes).ok(),
    )
}

fn cached_card_thumbnail(
    ui: &egui::Ui,
    key: egui::Id,
    source: Source<'_>,
    decode: impl FnOnce(&[u8]) -> Option<ColorImage>,
) -> Option<TextureHandle> {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut stamp = DefaultHasher::new();
    match source {
        Source::Embedded(attachment) => {
            attachment.name.hash(&mut stamp);
            attachment.data_base64.hash(&mut stamp);
        }
        Source::Linked(path) => {
            let metadata = path.metadata().ok()?;
            path.hash(&mut stamp);
            metadata.len().hash(&mut stamp);
            metadata.modified().ok()?.hash(&mut stamp);
        }
    }
    let stamp = stamp.finish();
    if let Some((previous, thumbnail)) =
        ui.data_mut(|data| data.get_temp::<(u64, Option<TextureHandle>)>(key))
        && previous == stamp
    {
        return thumbnail;
    }
    let thumbnail = source
        .bytes()
        .ok()
        .and_then(|bytes| decode(&bytes))
        .map(|pixels| texture(ui.ctx(), source.name(), pixels));
    ui.data_mut(|data| data.insert_temp(key, (stamp, thumbnail.clone())));
    thumbnail
}

impl Source<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Linked(path) => path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Linked media"),
            Self::Embedded(attachment) => &attachment.name,
        }
    }

    fn linked_path(&self) -> Option<&Path> {
        match self {
            Self::Linked(path) => Some(path),
            Self::Embedded(_) => None,
        }
    }

    fn load(&self, ctx: &egui::Context, kind: MediaKind, _seconds: f64) -> io::Result<Media> {
        #[cfg(target_os = "macos")]
        match kind {
            MediaKind::Audiovisual => return self.load_playback(_seconds).map(Media::Playback),
            MediaKind::SystemImage => {
                let path = self
                    .linked_path()
                    .ok_or_else(|| io::Error::other("Expected a local image."))?;
                let output = playback::ManagedFile::create("png", |_| Ok(()))?;
                let errors = std::process::Command::new("/usr/bin/sips")
                    .args(["-s", "format", "png", "-Z", "4096"])
                    .arg(path)
                    .arg("--out")
                    .arg(output.path())
                    .output()?;
                if !errors.status.success() {
                    return Err(io::Error::other("The system could not decode this image."));
                }
                return Media::load(
                    ctx,
                    self.name(),
                    MediaKind::Image,
                    read_linked(output.path())?,
                );
            }
            MediaKind::Generic => {
                return Ok(Media::Generic {
                    external: None,
                    icon: quick_look::system_icon(ctx, *self),
                });
            }
            _ => {}
        }
        let bytes = self.bytes()?;
        Media::load(ctx, self.name(), kind, bytes)
    }

    fn bytes(&self) -> io::Result<Vec<u8>> {
        match self {
            Self::Embedded(attachment) => decode_attachment(attachment),
            Self::Linked(path) => read_linked(path),
        }
    }

    #[cfg(target_os = "macos")]
    fn load_playback(&self, seconds: f64) -> io::Result<playback::Player> {
        match self {
            Self::Embedded(attachment) => {
                let file = materialize_attachment(attachment)?;
                playback::Player::open_managed(file, seconds)
            }
            Self::Linked(path) => playback::Player::open_linked(path, seconds),
        }
    }
}

#[cfg(target_os = "macos")]
fn materialize_attachment(attachment: &Attachment) -> io::Result<playback::ManagedFile> {
    let extension = Path::new(&attachment.name)
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| {
            !extension.is_empty()
                && extension.len() <= 16
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
        .unwrap_or("bin");
    playback::ManagedFile::create(extension, |file| write_attachment(attachment, file))
}

#[cfg(target_os = "macos")]
fn write_attachment(attachment: &Attachment, file: &mut File) -> io::Result<()> {
    io::copy(
        &mut base64::read::DecoderReader::new(attachment.data_base64.as_bytes(), &STANDARD),
        file,
    )?;
    Ok(())
}

pub(super) fn read_linked(path: &Path) -> io::Result<Vec<u8>> {
    let metadata = path.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("Linked media is not a regular file."));
    }
    if metadata.len() > MAX_MEDIA_BYTES as u64 {
        return Err(io::Error::other("Media exceeds the 25 MB preview limit."));
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Linked media is not a regular file."));
    }
    let mut bytes = Vec::new();
    file.take(MAX_MEDIA_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_MEDIA_BYTES {
        return Err(io::Error::other("Media exceeds the 25 MB preview limit."));
    }
    Ok(bytes)
}

#[derive(Default)]
pub(super) struct MediaViewer {
    panes: [Option<Preview>; 2],
    #[cfg(target_os = "macos")]
    external_editors: external_editor::ExternalEditors,
    #[cfg(target_os = "macos")]
    quick_look_error: Option<(Uuid, usize, String)>,
    #[cfg(target_os = "macos")]
    pub(super) reference_zoom: Option<eframe::ViewportZoom>,
    #[cfg(target_os = "macos")]
    positions: std::collections::BTreeMap<Uuid, u64>,
    #[cfg(target_os = "macos")]
    playback_rewind_on_pause: [bool; 2],
    #[cfg(target_os = "macos")]
    playback_rewind_seconds: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewMode {
    Editor,
    Reference,
    External,
}

struct Preview {
    item: Uuid,
    selected: usize,
    linked_path: Option<PathBuf>,
    media: io::Result<Media>,
    magnification: Magnification,
    #[cfg(target_os = "macos")]
    needs_reload: bool,
}

impl Preview {
    fn available_media(&self) -> Option<&Media> {
        let media = self.media.as_ref().ok()?;
        self.linked_path
            .as_deref()
            .is_none_or(Path::is_file)
            .then_some(media)
    }
}

pub(super) fn has_editor_preview(item: &Item) -> bool {
    item.has_linked_media()
        || item.attachments.iter().any(|attachment| {
            cfg!(target_os = "macos") || MediaKind::from_name(&attachment.name).is_some()
        })
}

impl MediaViewer {
    pub(super) fn print_job(&self, item: &Item, secondary: bool) -> Option<ResearchPrintJob<'_>> {
        let preview = self.panes[usize::from(secondary)].as_ref()?;
        if preview.item != item.id
            || preview
                .linked_path
                .as_deref()
                .is_some_and(|path| item.external_media.as_deref() != Some(path))
        {
            return None;
        }
        match preview.available_media()? {
            Media::WebArchive(_) => None,
            Media::Image { bytes, .. } => Some(ResearchPrintJob::Image(bytes)),
            #[cfg(target_os = "macos")]
            Media::Pdf {
                document, bytes, ..
            } => Some(ResearchPrintJob::Pdf {
                bytes,
                first_page_size: document.first_page_media_size()?,
            }),
            #[cfg(target_os = "macos")]
            Media::Playback(_) | Media::Generic { .. } => None,
        }
    }

    pub(super) fn playback_seconds(&self, _secondary: bool) -> Option<f64> {
        #[cfg(target_os = "macos")]
        return self
            .player(usize::from(_secondary))
            .and_then(playback::Player::timestamp_seconds);
        #[cfg(not(target_os = "macos"))]
        None
    }

    #[cfg(target_os = "macos")]
    fn player(&self, index: usize) -> Option<&playback::Player> {
        let entry = self.panes[index].as_ref()?;
        let Media::Playback(player) = entry.available_media()? else {
            return None;
        };
        Some(player)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn open_in_external_editor(&mut self, item: &Item, secondary: bool) {
        if !can_open_in_external_editor(item) {
            return;
        }
        let selected = self.panes[usize::from(secondary)]
            .as_ref()
            .filter(|preview| preview.item == item.id)
            .map(|preview| preview.selected);
        if let Some(attachment) = selected.and_then(|index| item.attachments.get(index).map(|attachment| (index, attachment))) {
            self.external_editors.open(item.id, attachment.0, Source::Embedded(attachment.1));
        } else if let Some(path) = item.linked_media() {
            self.external_editors.open(item.id, item.attachments.len(), Source::Linked(path));
        } else if !item.has_linked_media() {
            let (index, attachment) = item.attachments.iter().enumerate()
                .find(|(_, attachment)| MediaKind::from_name(&attachment.name).is_some())
                .unwrap_or((0, &item.attachments[0]));
            self.external_editors.open(item.id, index, Source::Embedded(attachment));
        } else {
            self.external_editors.unavailable_link();
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn collect_external_edits(
        &mut self,
        project: &mut scribbler::project::Project,
        ctx: Option<&egui::Context>,
    ) -> (bool, Option<String>) {
        let changed = self.external_editors.synchronize(project, ctx.is_none());
        for preview in self.panes.iter_mut().flatten() {
            if changed.contains(&preview.item) {
                preview.needs_reload = true;
            }
        }
        if self.external_editors.has_stages() && let Some(ctx) = ctx {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        (!changed.is_empty(), self.external_editors.take_error())
    }

    pub(super) fn clear(&mut self) {
        self.leave_pane(false);
        self.leave_pane(true);
        #[cfg(target_os = "macos")]
        {
            self.external_editors = Default::default();
            self.quick_look_error = None;
        }
    }

    pub(super) fn leave_pane(&mut self, secondary: bool) {
        let previous = self.panes[usize::from(secondary)].take();
        #[cfg(target_os = "macos")]
        if let Some(entry) = previous
            && let Ok(Media::Playback(player)) = &entry.media
            && player.ready()
        {
            self.positions
                .insert(entry.item, milliseconds(player.position()));
        }
        #[cfg(not(target_os = "macos"))]
        drop(previous);
    }

    #[cfg(target_os = "macos")]
    pub(super) fn load_project(&mut self, project: &scribbler::project::Project) {
        self.positions.clone_from(&project.playback_positions_ms);
        self.playback_rewind_on_pause = project.playback_rewind_on_pause;
    }

    #[cfg(target_os = "macos")]
    pub(super) fn rewind_on_pause(&self) -> [bool; 2] {
        self.playback_rewind_on_pause
    }

    #[cfg(target_os = "macos")]
    pub(super) fn set_rewind_seconds(&mut self, seconds: u32) {
        self.playback_rewind_seconds = seconds;
    }

    #[cfg(target_os = "macos")]
    fn playback_settings(&self, pane: usize) -> playback::Settings {
        playback::Settings {
            rewind_on_pause: self.playback_rewind_on_pause[pane],
            rewind_seconds: if self.playback_rewind_seconds == 0 {
                scribbler::preferences::DEFAULT_PLAYBACK_REWIND_SECONDS
            } else {
                self.playback_rewind_seconds
            },
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn positions(
        &self,
        active_secondary: bool,
    ) -> std::collections::BTreeMap<Uuid, u64> {
        let mut positions = self.positions.clone();
        for secondary in [!active_secondary, active_secondary] {
            if let Some(entry) = &self.panes[usize::from(secondary)]
                && let Ok(Media::Playback(player)) = &entry.media
                && player.ready()
            {
                positions.insert(entry.item, milliseconds(player.position()));
            }
        }
        positions.retain(|_, position| *position != 0);
        positions
    }

    #[cfg(target_os = "macos")]
    fn command_target(&self, active_secondary: bool) -> Option<usize> {
        preferred_playback_pane(active_secondary, |index| {
            self.player(index).is_some_and(playback::Player::ready)
        })
    }

    #[cfg(target_os = "macos")]
    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context, active_secondary: bool) {
        if let Some(index) = self.command_target(active_secondary) {
            dispatch_playback_shortcuts(ctx, |action| self.send_command(index, action));
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn can_command(&self, active_secondary: bool) -> bool {
        self.command_target(active_secondary).is_some()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn command(&mut self, active_secondary: bool, command: Transport) {
        if let Some(index) = self.command_target(active_secondary) {
            self.send_command(index, command);
        }
    }

    #[cfg(target_os = "macos")]
    fn send_command(&mut self, index: usize, command: Transport) {
        let settings = self.playback_settings(index);
        if let Some(entry) = &mut self.panes[index]
            && let Ok(Media::Playback(player)) = &mut entry.media
        {
            player.command(command, settings);
        }
    }

    pub(super) fn invalidate_item(&mut self, id: Uuid) {
        for secondary in [false, true] {
            if self.panes[usize::from(secondary)]
                .as_ref()
                .is_some_and(|entry| entry.item == id)
            {
                self.leave_pane(secondary);
            }
        }
    }

    pub(super) fn reset_item(&mut self, id: Uuid) {
        self.invalidate_item(id);
        #[cfg(target_os = "macos")]
        self.positions.remove(&id);
    }

    #[cfg(target_os = "macos")]
    pub(super) fn take_pdf_proof_link(
        &mut self,
        secondary: bool,
    ) -> Option<scribbler::pdf_proof::Destination> {
        let preview = self.panes[usize::from(secondary)].as_mut()?;
        match &mut preview.media {
            Ok(Media::Pdf { activated, .. }) => activated.take(),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, item: &Item, secondary: bool) -> bool {
        self.draw_in(ui, item, secondary, editor_zoom::pane(ui, secondary, false))
    }

    pub(super) fn draw_with_find(
        &mut self,
        ui: &mut egui::Ui,
        item: &Item,
        secondary: bool,
        find: &mut crate::find_view::FindView,
    ) -> bool {
        self.draw_preview(
            ui,
            item,
            secondary,
            PreviewMode::Editor,
            editor_zoom::pane(ui, secondary, false),
            Some(find),
        )
    }

    pub(super) fn draw_in(
        &mut self,
        ui: &mut egui::Ui,
        item: &Item,
        secondary: bool,
        zoom_id: egui::Id,
    ) -> bool {
        self.draw_preview(ui, item, secondary, PreviewMode::Editor, zoom_id, None)
    }

    pub(super) fn draw_reference(
        &mut self,
        ui: &mut egui::Ui,
        item: &Item,
        zoom_id: egui::Id,
    ) -> bool {
        self.draw_preview(ui, item, false, PreviewMode::Reference, zoom_id, None)
    }

    pub(super) fn draw_reference_with_find(
        &mut self,
        ui: &mut egui::Ui,
        item: &Item,
        zoom_id: egui::Id,
        find: &mut crate::find_view::FindView,
    ) -> bool {
        self.draw_preview(ui, item, false, PreviewMode::Reference, zoom_id, Some(find))
    }

    pub(super) fn draw_external(
        &mut self,
        ui: &mut egui::Ui,
        item: &Item,
        zoom_id: egui::Id,
        find: Option<&mut crate::find_view::FindView>,
    ) -> bool {
        self.draw_preview(ui, item, false, PreviewMode::External, zoom_id, find)
    }

    fn draw_preview(
        &mut self,
        ui: &mut egui::Ui,
        item: &Item,
        secondary: bool,
        mode: PreviewMode,
        zoom_id: egui::Id,
        find: Option<&mut crate::find_view::FindView>,
    ) -> bool {
        let reference = mode == PreviewMode::Reference;
        let pane = usize::from(secondary);
        #[cfg(target_os = "macos")]
        let external_controls = mode == PreviewMode::Editor && can_open_in_external_editor(item);
        let mut supported = Vec::new();
        if item.external_media_requires_relink {
            ui.label(tr("Linked source unavailable. Relink this research file to view it."));
        }
        if let Some(path) = item.linked_media() {
            let source = Source::Linked(path);
            let kind = MediaKind::from_name(source.name());
            #[cfg(target_os = "macos")]
            let kind = kind.or_else(|| {
                if mode != PreviewMode::External {
                    return None;
                }
                use macos_types::FileKind;
                match macos_types::file_kind(path)? {
                    FileKind::Image => Some(MediaKind::SystemImage),
                    FileKind::Audiovisual => Some(MediaKind::Audiovisual),
                    FileKind::Text => None,
                }
            });
            #[cfg(target_os = "macos")]
            let kind = kind.or(external_controls.then_some(MediaKind::Generic));
            if let Some(kind) = kind {
                supported.push((item.attachments.len(), source, kind));
            } else {
                ui.label(tr("This linked file has no built-in preview."));
                if ui.button(tr("Open Externally")).clicked()
                    && let Err(error) = open_external(path)
                {
                    ui.label(format!("{} {error}", tr("Could not open the linked file.")));
                }
                if let Err(error) = path.metadata() {
                    ui.label(format!("{} {error}", tr("Linked source unavailable.")));
                }
            }
        }
        supported.extend(
            item.attachments
                .iter()
                .enumerate()
                .filter_map(|(index, attachment)| {
                    let kind = MediaKind::from_name(&attachment.name);
                    #[cfg(target_os = "macos")]
                    let kind = kind.or(external_controls.then_some(MediaKind::Generic));
                    Some((index, Source::Embedded(attachment), kind?))
                }),
        );
        #[cfg(target_os = "macos")]
        if supported.is_empty()
            && !item.has_linked_media()
            && let Some(attachment) = item.attachments.first()
        {
            supported.push((0, Source::Embedded(attachment), MediaKind::Generic));
        }
        if supported.is_empty() {
            self.leave_pane(secondary);
            return item.has_linked_media();
        }
        let current = self.panes[pane]
            .as_ref()
            .filter(|entry| entry.item == item.id);
        let mut selected = current.map_or(supported[0].0, |entry| entry.selected);
        let index = supported
            .iter()
            .position(|(index, _, _)| *index == selected)
            .unwrap_or(0);
        if supported.len() > 1 {
            egui::ComboBox::from_id_salt(("attachment", secondary, item.id))
                .selected_text(supported[index].1.name())
                .show_ui(ui, |ui| {
                    for (index, source, _) in &supported {
                        ui.selectable_value(&mut selected, *index, source.name());
                    }
                });
        }
        let &(index, source, kind) = supported
            .iter()
            .find(|(index, _, _)| *index == selected)
            .unwrap_or(&supported[0]);
        let linked_path = source.linked_path();
        #[cfg(target_os = "macos")]
        let can_reload = !matches!(kind, MediaKind::Generic)
            && (external_controls || linked_path.is_some() || matches!(kind, MediaKind::Audiovisual));
        #[cfg(not(target_os = "macos"))]
        let can_reload = linked_path.is_some();
        let reload_label = if matches!(kind, MediaKind::WebArchive) {
            "Refresh Archive"
        } else {
            "Reload Media"
        };
        let displayed = current.is_some_and(|entry| entry.selected == index && entry.media.is_ok());
        #[cfg(target_os = "macos")]
        let (reload, open_generic) = if external_controls {
            let clicked = egui::Panel::bottom(zoom_id.with("research external editor"))
                .show_inside(ui, |ui| {
                    ui.horizontal(|ui| {
                        let open = ui.button(tr("Open Externally"));
                        if open.clicked() {
                            self.external_editors.open(item.id, index, source);
                            ui.ctx().request_repaint();
                        }
                        open.context_menu(|ui| {
                            for (label, make_default) in [
                                ("Open With", false),
                                ("Open With and Set Default for This Type", true),
                            ] {
                                ui.menu_button(tr(label), |ui| {
                                    self.external_editors.other_applications(
                                        ui, item.id, index, source, make_default,
                                    );
                                });
                            }
                        });
                        if matches!(kind, MediaKind::Generic)
                            && ui
                                .add_enabled(
                                    quick_look::available(source),
                                    egui::Button::new(tr("Quick Look")),
                                )
                                .clicked()
                        {
                            self.quick_look_error = quick_look::open(source)
                                .err()
                                .map(|error| (item.id, index, error.to_string()));
                        }
                        displayed && can_reload && ui.button(tr(reload_label)).clicked()
                    })
                    .inner
                })
                .inner;
            (clicked, matches!(kind, MediaKind::Generic))
        } else {
            (
                can_reload && displayed && ui.button(tr(reload_label)).clicked(),
                false,
            )
        };
        #[cfg(not(target_os = "macos"))]
        let reload = can_reload && displayed && ui.button(tr(reload_label)).clicked();
        #[cfg(target_os = "macos")]
        if reload && external_controls {
            self.external_editors.request_refresh();
            ui.ctx().request_repaint();
        }
        let linked_unavailable = linked_path.is_some_and(|path| !path.is_file());
        #[cfg(target_os = "macos")]
        let reload = reload || current.is_some_and(|preview| preview.needs_reload);
        if reload
            || current.is_some_and(|entry| entry.media.is_ok() && linked_unavailable)
            || current.is_none_or(|entry| {
                entry.selected != index || entry.linked_path.as_deref() != linked_path
            })
        {
            self.leave_pane(secondary);
            #[cfg(target_os = "macos")]
            let seconds = self
                .positions
                .get(&item.id)
                .map_or(0.0, |position| *position as f64 / 1000.0);
            #[cfg(not(target_os = "macos"))]
            let seconds = 0.0;
            self.panes[pane] = Some(Preview {
                item: item.id,
                selected: index,
                linked_path: linked_path.map(Path::to_owned),
                media: source.load(ui.ctx(), kind, seconds),
                magnification: Magnification::new(kind),
                #[cfg(target_os = "macos")]
                needs_reload: false,
            });
        }
        #[cfg(target_os = "macos")]
        let mut playback_settings = self.playback_settings(pane);
        let Some(preview) = self.panes[pane].as_mut() else {
            return false;
        };
        #[cfg(target_os = "macos")]
        let external_path = match &preview.media {
            Ok(Media::Playback(player)) => player.source_path(linked_path),
            _ => linked_path,
        };
        #[cfg(not(target_os = "macos"))]
        let external_path = linked_path;
        #[cfg(target_os = "macos")]
        let external_path = if external_controls { None } else { external_path };
        if let Some(path) = external_path
            && !matches!(kind, MediaKind::WebArchive)
            && ui.button(tr("Open Externally")).clicked()
            && let Err(error) = open_external(path)
        {
            ui.label(format!("{} {error}", tr("Could not open this file.")));
        }
        match &mut preview.media {
            #[cfg(target_os = "macos")]
            Ok(Media::Playback(player)) => {
                player.draw(ui, &mut playback_settings);
                self.playback_rewind_on_pause[pane] = playback_settings.rewind_on_pause;
            }
            #[cfg(target_os = "macos")]
            Ok(Media::Generic { external, icon }) => {
                if let Some((_, _, error)) = self
                    .quick_look_error
                    .as_ref()
                    .filter(|(owner, selection, _)| *owner == item.id && *selection == index)
                {
                    ui.label(format!("{} {error}", tr("Could not open Quick Look.")));
                }
                if linked_unavailable {
                    ui.label(tr("Linked source unavailable. Relink this research file to preview it."));
                }
                if open_generic {
                    let size = egui::vec2(48.0, 48.0);
                    let button = icon.as_ref().map_or_else(
                        || egui::Button::new("▤").min_size(size),
                        |icon| egui::Button::image(egui::Image::new((icon.id(), size))),
                    );
                    let icon = ui
                        .add(button)
                        .on_hover_text(tr("Double-click to open this research file"));
                    if icon.double_clicked() {
                        self.external_editors.open(item.id, index, source);
                        ui.ctx().request_repaint();
                    }
                } else if let Some(icon) = icon {
                    ui.image((icon.id(), egui::vec2(48.0, 48.0)));
                }
                ui.label(source.name());
                ui.label(tr("This research file has no built-in preview."));
                if !external_controls
                    && ui.button(tr("Open Externally")).clicked()
                    && let Source::Embedded(attachment) = source
                {
                    let result = match external {
                        Some(file) => open_external(file.path()),
                        None => materialize_attachment(attachment).and_then(|staged| {
                            open_external(staged.path())?;
                            *external = Some(staged);
                            Ok(())
                        }),
                    };
                    if let Err(error) = result {
                        ui.label(format!("{} {error}", tr("Could not open this file.")));
                    }
                }
            }
            Ok(media) => {
                let _rendered = media.draw(
                    ui,
                    secondary,
                    reference,
                    zoom_id,
                    &mut preview.magnification,
                    find,
                );
                #[cfg(target_os = "macos")]
                if let Some(rendered) = _rendered.filter(|_| reference) {
                    let zoom = f64::from(ui.ctx().zoom_factor());
                    self.reference_zoom = match media {
                        Media::Image { .. } => Some(eframe::ViewportZoom::Image {
                            width: f64::from(rendered.inner.x) * zoom,
                            height: f64::from(rendered.inner.y) * zoom,
                            scroll_height: f64::from(rendered.inner_rect.height()) * zoom,
                        }),
                        Media::Pdf { .. } => {
                            let scroll = &ui.spacing().scroll;
                            let vertical_scroller =
                                if rendered.content_size.y > rendered.inner_rect.height() {
                                    scroll.allocated_width().max(scroll.floating_width)
                                } else {
                                    0.0
                                };
                            Some(eframe::ViewportZoom::DocumentWidth(
                                f64::from(rendered.inner.x + vertical_scroller) * zoom,
                            ))
                        }
                        Media::WebArchive(_) | Media::Playback(_) | Media::Generic { .. } => None,
                    };
                }
            }
            Err(error) => {
                let message = if matches!(kind, MediaKind::WebArchive) && !linked_unavailable {
                    "Could not display WebArchive"
                } else if linked_path.is_some() {
                    "Linked source unavailable"
                } else {
                    "Could not load media"
                };
                ui.label(format!("{}. {error}", tr(message)));
                if ui.button(tr("Retry Preview")).clicked() {
                    #[cfg(target_os = "macos")]
                    if external_controls {
                        self.external_editors.request_refresh();
                        ui.ctx().request_repaint();
                    }
                    preview.media = source.load(ui.ctx(), kind, 0.0);
                }
            }
        }
        true
    }
}

#[cfg(target_os = "macos")]
fn preferred_playback_pane(
    active_secondary: bool,
    mut playable: impl FnMut(usize) -> bool,
) -> Option<usize> {
    [active_secondary, !active_secondary]
        .into_iter()
        .map(usize::from)
        .find(|&pane| playable(pane))
}

#[cfg(target_os = "macos")]
fn dispatch_playback_shortcuts(ctx: &egui::Context, mut deliver: impl FnMut(Transport)) {
    // Consume only mapped chords. The physical bracket key survives Option and Shift
    // even when the keyboard reports a typographic punctuation character.
    let actions: Vec<_> = ctx.input_mut(|input| {
        input
            .events
            .extract_if(.., |event| playback_shortcut(event).is_some())
            .filter(|event| !matches!(event, egui::Event::Key { repeat: true, .. }))
            .filter_map(|event| playback_shortcut(&event))
            .collect()
    });
    for action in actions {
        deliver(action);
    }
}

#[cfg(target_os = "macos")]
fn playback_shortcut(event: &egui::Event) -> Option<Transport> {
    let egui::Event::Key {
        key,
        physical_key,
        pressed: true,
        modifiers,
        ..
    } = event
    else {
        return None;
    };
    if !modifiers.command || modifiers.ctrl {
        return None;
    }
    match (*key, modifiers.alt, modifiers.shift) {
        (egui::Key::Enter, false, false) => Some(Transport::Toggle),
        (_, true, true) => match physical_key.unwrap_or(*key) {
            egui::Key::OpenBracket => Some(Transport::Jump(-2.0)),
            egui::Key::CloseBracket => Some(Transport::Jump(2.0)),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn milliseconds(seconds: f64) -> u64 {
    (seconds * 1000.0).round() as u64
}

fn open_external(path: &Path) -> io::Result<()> {
    let command = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(command)
        .arg(path)
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_card_images_override_only_when_visible_and_decodable() {
        fn png(width: u32) -> Vec<u8> {
            let mut bytes = io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgba8(width, 2)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            bytes.into_inner()
        }

        let mut item = Item::new("Card", scribbler::project::Kind::Text);
        let ordinary = png(3);
        let explicit = png(5);
        item.attachments.push(Attachment {
            name: "ordinary.png".into(),
            data_base64: STANDARD.encode(&ordinary),
        });
        item.card_image = Some(Attachment {
            name: "explicit.PNG".into(),
            data_base64: STANDARD.encode(&explicit),
        });
        let ctx = egui::Context::default();
        let check = |item: &Item, expected: Option<(&[u8], usize)>| {
            assert_eq!(
                card_image_bytes(item).as_deref(),
                expected.map(|(bytes, _)| bytes)
            );
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert_eq!(
                    card_thumbnail(ui, item).map(|thumbnail| thumbnail.size()),
                    expected.map(|(_, width)| [width, 2])
                );
            });
        };

        item.text = "Manuscript text".into();
        item.show_card_image = true;
        check(&item, Some((&explicit, 5)));
        item.show_card_image = false;
        check(&item, None);

        item.text.clear();
        check(&item, Some((&ordinary, 3)));
        item.show_card_image = true;
        for name in ["explicit.jpg", "explicit.gif"] {
            item.card_image.as_mut().unwrap().name = name.into();
            check(&item, Some((&ordinary, 3)));
        }
        item.card_image.as_mut().unwrap().name = "explicit.png".into();
        item.card_image.as_mut().unwrap().data_base64 = STANDARD.encode(&explicit[..12]);
        check(&item, Some((&ordinary, 3)));
        item.card_image = None;
        check(&item, Some((&ordinary, 3)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn playback_shortcuts_dispatch_to_active_or_available_split() {
        use egui::{Event, Key, Modifiers};
        let command = Modifiers::COMMAND | Modifiers::MAC_CMD;
        let jump = command | Modifiers::SHIFT | Modifiers::ALT;
        let key = |logical, physical_key, modifiers| Event::Key {
            key: logical,
            physical_key,
            pressed: true,
            repeat: false,
            modifiers,
        };

        for (active_secondary, playable, expected) in [
            (false, [true, true], Some(0)),
            (true, [true, true], Some(1)),
            (false, [false, true], Some(1)),
            (true, [true, false], Some(0)),
            (false, [false, false], None),
        ] {
            let context = egui::Context::default();
            let input = egui::RawInput {
                events: vec![
                    key(Key::Enter, None, command),
                    key(Key::OpenCurlyBracket, Some(Key::OpenBracket), jump),
                    key(Key::CloseBracket, None, jump),
                    key(Key::Enter, None, command | Modifiers::ALT),
                ],
                ..Default::default()
            };
            let mut delivered = Vec::new();
            let _ = context.run_ui(input, |ui| {
                if let Some(pane) =
                    preferred_playback_pane(active_secondary, |index| playable[index])
                {
                    dispatch_playback_shortcuts(ui.ctx(), |action| delivered.push((pane, action)));
                }
                assert_eq!(
                    ui.input(|input| input.events.len()),
                    if expected.is_some() { 1 } else { 4 }
                );
            });
            assert_eq!(
                delivered,
                expected.map_or_else(Vec::new, |pane| {
                    vec![
                        (pane, Transport::Toggle),
                        (pane, Transport::Jump(-2.0)),
                        (pane, Transport::Jump(2.0)),
                    ]
                })
            );
        }
        assert_eq!(Transport::Rate(-1).modified(false), Transport::Rate(-1));
        assert_eq!(Transport::Rate(-1).modified(true), Transport::Step(-1));
        assert_eq!(Transport::Rate(1).modified(true), Transport::Step(1));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn playback_rewind_delay_stays_global_and_toggles_load_per_project_and_split() {
        use scribbler::{preferences::Preferences, project::Project};
        let mut first = Project::new("First");
        first.playback_rewind_on_pause = [true, false];
        let mut second = Project::new("Second");
        second.playback_rewind_on_pause = [false, true];
        let mut viewer = MediaViewer::default();
        let mut preferences = Preferences::default();

        let first = serde_json::from_slice(&serde_json::to_vec(&first).unwrap()).unwrap();
        for (project, toggles) in [(&first, [true, false]), (&second, [false, true])] {
            viewer.load_project(project);
            viewer.set_rewind_seconds(preferences.playback_rewind_seconds);
            assert_eq!(viewer.rewind_on_pause(), toggles);
            assert_eq!(
                viewer
                    .playback_settings(usize::from(toggles[1]))
                    .rewind_seconds,
                3
            );
        }
        preferences.playback_rewind_seconds = 5;
        viewer.set_rewind_seconds(preferences.playback_rewind_seconds);
        for (project, toggles) in [(&second, [false, true]), (&first, [true, false])] {
            viewer.load_project(project);
            assert_eq!(viewer.rewind_on_pause(), toggles);
            for (pane, enabled) in toggles.into_iter().enumerate() {
                let settings = viewer.playback_settings(pane);
                assert_eq!(settings.rewind_on_pause, enabled);
                assert_eq!(settings.rewind_seconds, 5);
            }
        }

        let legacy: Project =
            serde_json::from_value(serde_json::to_value(Project::new("Legacy")).unwrap()).unwrap();
        assert_eq!(legacy.playback_rewind_on_pause, [false; 2]);
        for json in ["{}", r#"{"playback_rewind_seconds":0}"#] {
            let prefs: Preferences = serde_json::from_str(json).unwrap();
            assert_eq!(prefs.playback_rewind_seconds, 3);
        }
        let reopened_prefs: Preferences =
            serde_json::from_value(serde_json::to_value(preferences).unwrap()).unwrap();
        assert_eq!(reopened_prefs.playback_rewind_seconds, 5);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cached_preview_requires_linked_source_before_redraw() -> io::Result<()> {
        let source = playback::ManagedFile::create("wav", |_| Ok(()))?;
        let mut preview = Preview {
            item: Uuid::new_v4(),
            selected: 0,
            linked_path: Some(source.path().to_owned()),
            media: Ok(Media::Generic {
                external: None,
                icon: None,
            }),
            magnification: Magnification::new(MediaKind::Generic),
            needs_reload: false,
        };
        assert!(preview.available_media().is_some());

        std::fs::remove_file(source.path())?;
        assert!(preview.available_media().is_none());

        preview.linked_path = None;
        assert!(preview.available_media().is_some());
        Ok(())
    }

    #[test]
    fn linked_media_rejects_directories_missing_files_and_oversized_files() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("scribbler-preview-{}", Uuid::new_v4()));
        std::fs::create_dir(&root)?;
        let path = root.join("Source.PNG");
        assert_eq!(
            read_linked(&path).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(read_linked(&root).is_err());
        std::fs::write(&path, b"media")?;
        assert_eq!(read_linked(&path)?, b"media");
        File::options()
            .write(true)
            .open(&path)?
            .set_len(MAX_MEDIA_BYTES as u64 + 1)?;
        assert!(read_linked(&path).is_err());
        std::fs::remove_dir_all(root)
    }

    #[test]
    fn viewer_draws_relinked_media_beside_an_independent_writing_widget() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("scribbler-media-panes-{}", Uuid::new_v4()));
        std::fs::create_dir(&root)?;
        let original = root.join("original.png");
        let relinked = root.join("relinked.png");
        image::RgbaImage::from_pixel(5, 3, image::Rgba([35, 128, 64, 255]))
            .save(&relinked)
            .map_err(io::Error::other)?;

        let mut item = Item::new("Photo", scribbler::project::Kind::Text);
        let mut writing = String::from("Editable manuscript");
        let mut viewer = MediaViewer::default();
        let ctx = egui::Context::default();
        item.external_media = Some(original);
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.columns(2, |panes| {
                panes[0].text_edit_multiline(&mut writing);
                assert!(viewer.draw(&mut panes[1], &item, true));
            });
        });
        assert!(viewer.panes[0].is_none());
        assert!(viewer.panes[1].as_ref().unwrap().media.is_err());

        item.external_media = Some(relinked);
        let output = ctx.run_ui(Default::default(), |ui| {
            ui.columns(2, |panes| {
                panes[0].text_edit_multiline(&mut writing);
                assert!(viewer.draw(&mut panes[1], &item, true));
            });
        });
        let session = viewer.panes[1].as_ref().unwrap();
        let Media::Image { texture: image, .. } = session.media.as_ref().unwrap() else {
            panic!("expected relinked image");
        };
        assert!(
            output
                .textures_delta
                .set
                .iter()
                .any(|(id, _)| *id == image.id())
        );
        assert_eq!(writing, "Editable manuscript");
        assert!(viewer.print_job(&item, false).is_none());
        assert!(matches!(
            viewer.print_job(&item, true),
            Some(ResearchPrintJob::Image(_))
        ));

        std::fs::remove_dir_all(root)?;
        assert!(viewer.print_job(&item, true).is_none());
        Ok(())
    }

    #[test]
    fn image_attachments_load_in_a_gpu_texture_and_damaged_bytes_report_an_error() {
        use image::{DynamicImage, ImageFormat, RgbaImage};
        let mut output = io::Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(3, 2, image::Rgba([180, 40, 18, 255])))
            .write_to(&mut output, ImageFormat::Png)
            .unwrap();
        let mut attachment = Attachment {
            name: "Source.PNG".into(),
            data_base64: STANDARD.encode(output.into_inner()),
        };
        let kind = MediaKind::from_name(&attachment.name).unwrap();
        match Source::Embedded(&attachment)
            .load(&egui::Context::default(), kind, 0.0)
            .unwrap()
        {
            Media::Image { texture, .. } => assert_eq!(texture.size(), [3, 2]),
            _ => panic!("expected an image"),
        }
        attachment.data_base64 = "invalid%".into();
        assert!(
            Source::Embedded(&attachment)
                .load(&egui::Context::default(), kind, 0.0)
                .is_err()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn editor_magnification_a03_pdf_fit_geometry_and_resize_policy() -> io::Result<()> {
        let path =
            std::env::temp_dir().join(format!("scribbler-zoom-fixture-{}.pdf", Uuid::new_v4()));
        scribbler::print::write_compiled_pdf(
            &["Page with native dimensions"],
            &[],
            &scribbler::print::PageLayout::default(),
            &|_| None,
            &path,
        )?;
        let bytes = std::fs::read(&path)?;
        std::fs::remove_file(path)?;
        let document = pdf::Document::open(&bytes)?;
        let native = document.page_size(0)?;
        let raster = document.render(0)?;
        assert!(native.x > 400.0 && native.y > 400.0);
        assert_ne!([native.x as usize, native.y as usize], raster.size);

        let mut zoom = Magnification::new(MediaKind::Pdf);
        let first = egui::vec2(300.0, 200.0);
        let resized = egui::vec2(430.0, 320.0);
        zoom.command(Command::Width, true);
        assert!((zoom.layout(None, first, native).x - first.x).abs() < 0.01);
        assert!((zoom.layout(None, resized, native).x - resized.x).abs() < 0.01);
        zoom.command(Command::Page, true);
        let page = zoom.layout(None, first, native);
        assert!(page.x < first.x);
        assert!((page.y - first.y).abs() < 0.01);
        assert!((zoom.layout(None, resized, native).y - resized.y).abs() < 0.01);

        zoom.mode = MediaZoom::Manual(1.0);
        assert_eq!(zoom.layout(None, first, native), native);
        assert_eq!(zoom.layout(None, resized, native), native);
        let once = zoom.layout(Some(MediaZoom::Width), first, native);
        assert!((once.x - first.x).abs() < 0.01);
        assert_eq!(zoom.layout(None, resized, native), once);
        Ok(())
    }

    #[test]
    fn editor_magnification_a04_image_fit_manual_and_window_measurements() -> io::Result<()> {
        let mut bytes = io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(960, 560)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(io::Error::other)?;
        let mut item = Item::new("Photo", scribbler::project::Kind::Text);
        item.attachments.push(Attachment {
            name: "Photo.png".to_owned(),
            data_base64: STANDARD.encode(bytes.into_inner()),
        });
        let ctx = egui::Context::default();
        let id = egui::Id::new("image reference");
        let mut viewer = MediaViewer::default();
        let draw = |viewer: &mut MediaViewer, frame_size| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, frame_size)),
                    ..Default::default()
                },
                |ui| {
                    assert!(viewer.draw_reference(ui, &item, id));
                },
            );
        };
        let frame = egui::vec2(480.0, 300.0);
        draw(&mut viewer, frame);
        let preview = viewer.panes[0].as_mut().unwrap();
        preview.magnification.mode = MediaZoom::Manual(1.25);
        draw(&mut viewer, frame);
        assert_eq!(
            viewer.panes[0].as_ref().unwrap().magnification.displayed,
            1.25
        );

        #[cfg(target_os = "macos")]
        {
            let Some(eframe::ViewportZoom::Image {
                width,
                height,
                scroll_height,
            }) = viewer.reference_zoom
            else {
                panic!("expected native Window Zoom measurement for image");
            };
            let native_points = f64::from(ctx.zoom_factor());
            assert_eq!(
                (width, height),
                (1200.0 * native_points, 700.0 * native_points)
            );
            assert!(scroll_height < height);
        }

        let fit = &mut viewer.panes[0].as_mut().unwrap().magnification;
        let native = egui::vec2(960.0, 560.0);
        let once = fit.layout(Some(MediaZoom::Page), frame, native);
        assert_eq!(once, egui::vec2(480.0, 280.0));
        let larger = egui::vec2(640.0, 320.0);
        assert_eq!(fit.layout(None, larger, native), once);
        fit.persistent = true;
        fit.mode = MediaZoom::Page;
        fit.command(Command::In, false);
        assert_eq!(fit.mode, MediaZoom::Page);
        assert!(fit.layout(None, larger, native).x > once.x);
        let previous = fit.displayed;
        fit.persistent = false;
        fit.mode = MediaZoom::Manual(previous);
        fit.command(Command::In, false);
        assert!(fit.layout(None, frame, native).x > native.x * previous);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pdfp_t02_preview_click_activates_only_the_label_on_the_current_page() -> io::Result<()> {
        use scribbler::{
            pdf_proof::Destination,
            print::{PdfBody, PdfProofLink},
        };
        let root = std::env::temp_dir();
        let pdf = root.join(format!("scribbler-proof-click-{}.pdf", Uuid::new_v4()));
        let sources = [Uuid::new_v4(), Uuid::new_v4()];
        let project = Uuid::new_v4();
        let path = root.join("Example.scbr");
        let text = "Open in Scribbler\nFirst\u{c}Open in Scribbler\nSecond";
        let links = text
            .match_indices("Open in Scribbler")
            .zip(sources)
            .map(|((start, _), item)| PdfProofLink {
                start,
                destination: Destination {
                    path: path.clone(),
                    project,
                    item,
                },
            })
            .collect::<Vec<_>>();
        scribbler::print::write_compiled_pdf_with_body(
            &[text],
            PdfBody {
                proof_links: &links,
                ..PdfBody::default()
            },
            &scribbler::print::PageLayout::default(),
            &|_| None,
            &pdf,
        )?;
        let bytes = std::fs::read(&pdf)?;
        std::fs::remove_file(&pdf)?;

        let ctx = egui::Context::default();
        let mut media = Media::load(&ctx, "proof click test", MediaKind::Pdf, bytes)?;
        let mut magnification = Magnification::new(MediaKind::Pdf);
        magnification.mode = MediaZoom::Page;
        let mut draw = |media: &mut Media, events| {
            let mut image = None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(730.0, 800.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let output = media
                    .draw(
                        ui,
                        false,
                        false,
                        egui::Id::new("proof click"),
                        &mut magnification,
                        None,
                    )
                    .unwrap();
                image = Some(egui::Rect::from_min_size(
                    output.inner_rect.min,
                    output.inner,
                ));
            });
            image.unwrap()
        };

        for (index, source) in sources.into_iter().enumerate() {
            let Media::Pdf {
                document,
                page,
                texture,
                ..
            } = &mut media
            else {
                panic!("Expected PDF")
            };
            *page = index;
            texture.set(document.render(index)?, egui::TextureOptions::LINEAR);
            let target = document.proof_rects(index)[0].0.center();
            let image = draw(&mut media, Vec::new());
            for (normalized, expected) in
                [(target, Some(source)), (egui::pos2(0.9, target.y), None)]
            {
                let pos = image.min + image.size() * normalized.to_vec2();
                for pressed in [true, false] {
                    draw(
                        &mut media,
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                }
                let Media::Pdf {
                    page, activated, ..
                } = &mut media
                else {
                    panic!("Expected PDF")
                };
                assert_eq!(
                    activated.take().map(|destination| destination.item),
                    expected
                );
                assert_eq!(*page, index);
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pdf_print_job_keeps_all_original_pages_when_preview_shows_page_two() -> io::Result<()> {
        let path =
            std::env::temp_dir().join(format!("scribbler-research-print-{}.pdf", Uuid::new_v4()));
        scribbler::print::write_compiled_pdf(
            &["FIRST\u{c}SECOND\u{c}THIRD"],
            &[],
            &scribbler::print::PageLayout::default(),
            &|_| None,
            &path,
        )?;
        let bytes = std::fs::read(&path)?;
        let mut item = Item::new("Linked PDF", scribbler::project::Kind::Text);
        item.external_media = Some(path.clone());
        let mut viewer = MediaViewer::default();
        let ctx = egui::Context::default();
        let draw = |viewer: &mut MediaViewer, item: &Item| {
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert!(viewer.draw(ui, item, true));
            });
        };
        draw(&mut viewer, &item);
        let preview = viewer.panes[1].as_mut().unwrap();
        let Media::Pdf {
            page,
            document,
            texture,
            ..
        } = preview.media.as_mut().unwrap()
        else {
            panic!("Expected PDF preview");
        };
        assert_eq!(document.pages(), 3);
        *page = 1;
        texture.set(document.render(*page)?, egui::TextureOptions::LINEAR);
        let Some(ResearchPrintJob::Pdf {
            bytes: job_bytes,
            first_page_size,
        }) = viewer.print_job(&item, true)
        else {
            panic!("Expected PDF print job");
        };
        assert_eq!(first_page_size, (612.0, 792.0));
        assert_eq!(job_bytes, bytes);

        let moved = path.with_extension("relinked.pdf");
        std::fs::rename(&path, &moved)?;
        assert!(viewer.print_job(&item, true).is_none());
        draw(&mut viewer, &item);
        item.external_media = Some(moved.clone());
        draw(&mut viewer, &item);
        let restored = viewer.print_job(&item, true).is_some();
        std::fs::remove_file(moved)?;
        assert!(restored);
        Ok(())
    }
}
