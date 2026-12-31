use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
};

use eframe::egui;
use scribbler::{
    interchange::web_acquisition,
    organization::{ReferenceTarget, local_bookmark_file},
    project::{Item, Kind, Project, ResearchMediaKind},
    web_archive::Archive,
};
use url::Url;
use uuid::Uuid;

#[cfg(target_os = "macos")]
pub(crate) mod web;

use super::Target;
use crate::media_view::{MediaViewer, read_linked, web_archive::Viewer};

pub(crate) use crate::reference_panels::document_bookmarks::BookmarkDrag;

pub(crate) fn bookmark_url(address: &str) -> Option<Url> {
    let path = local_bookmark_file(address)?;
    let path = path.canonicalize().ok()?;
    (path.is_file() && file_kind(&path).eligible())
        .then(|| Url::from_file_path(path).ok())
        .flatten()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Html,
    Media,
    Text,
    Other,
}

impl FileKind {
    fn eligible(self) -> bool {
        matches!(self, Self::Html | Self::Media)
    }
}

fn file_kind(path: &Path) -> FileKind {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(extension.as_str(), "html" | "htm" | "xhtml" | "xht") {
        FileKind::Html
    } else if [
        ResearchMediaKind::Image,
        ResearchMediaKind::WebArchive,
        ResearchMediaKind::Audiovisual,
    ]
    .iter()
    .any(|kind| kind.extensions().contains(&extension.as_str()))
    {
        FileKind::Media
    } else if matches!(
        extension.as_str(),
        "txt" | "md" | "csv" | "log" | "json" | "xml"
    ) {
        FileKind::Text
    } else {
        #[cfg(target_os = "macos")]
        if let Some(kind) = crate::media_view::macos_types::file_kind(path) {
            use crate::media_view::macos_types::FileKind as Native;
            return match kind {
                Native::Image | Native::Audiovisual => FileKind::Media,
                Native::Text => FileKind::Text,
            };
        }
        FileKind::Other
    }
}

pub(super) fn title(ui: &mut egui::Ui, address: &str) {
    let file = Url::parse(address).is_ok_and(|url| url.scheme() == "file");
    ui.label(if file { "📄" } else { "🔗" })
        .on_hover_text(if file { "Local file" } else { "Web link" });
    let mut read_only = address;
    ui.add(egui::TextEdit::singleline(&mut read_only).desired_width(f32::INFINITY))
        .on_hover_text(address);
}

#[derive(Clone)]
pub(super) struct LinkProject {
    pub(super) project: Uuid,
    pub(super) path: Option<PathBuf>,
    pub(super) owner: egui::ViewportId,
}

impl LinkProject {
    fn matches(&self, other: &Self) -> bool {
        // Related copies can share a project UUID, so compare their open paths too.
        self.project == other.project
            && match (&self.path, &other.path) {
                (Some(left), Some(right)) => left == right,
                (None, None) => self.owner == other.owner,
                _ => false,
            }
    }
}

#[derive(Clone)]
pub(crate) struct DocumentLinkDrag {
    pub(super) source: LinkProject,
    pub(super) address: String,
}

impl DocumentLinkDrag {
    pub(crate) fn start(ctx: &egui::Context, item: Uuid) {
        if let Some(source) = link_project(ctx) {
            egui::DragAndDrop::set_payload(
                ctx,
                Self {
                    source,
                    address: format!("scrivlnk://{item}"),
                },
            );
        }
    }
}

pub(crate) fn register_project(
    ctx: &egui::Context,
    project: Uuid,
    path: Option<&Path>,
    owner: egui::ViewportId,
) {
    let id = egui::Id::new((ctx.viewport_id(), "copyholder link project"));
    let source = LinkProject {
        project,
        path: path.map(Path::to_owned),
        owner,
    };
    #[cfg(target_os = "macos")]
    macos::register_project(ctx, source.clone());
    ctx.data_mut(|data| data.insert_temp(id, source));
}

fn link_project(ctx: &egui::Context) -> Option<LinkProject> {
    let id = egui::Id::new((ctx.viewport_id(), "copyholder link project"));
    ctx.data(|data| data.get_temp(id))
}

pub(super) fn url_target(address: &str) -> Option<Target> {
    resolve_url(address, |_| false)
}

fn resolve_url(address: &str, allow_document: impl FnOnce(Uuid) -> bool) -> Option<Target> {
    let address = address.trim();
    let url = Url::parse(address).ok()?;
    match url.scheme() {
        "scrivlnk" => {
            let id = Uuid::parse_str(address.split_once("://")?.1).ok()?;
            allow_document(id).then_some(Target::Binder(id))
        }
        "scrivcmt"
        | "scrivener"
        | "scribbler"
        | "x-scrivener-item"
        | "x-scrivener-comment"
        | "x-scrivener-footnote" => None,
        "file" => local_bookmark_file(url.as_str()).map(|_| Target::External(url.into())),
        "http" | "https" => Some(Target::External(address.to_owned())),
        _ => Some(Target::External(url.into())),
    }
}

fn resolve_document(project: &Project, local: bool, address: &str) -> Option<Target> {
    resolve_url(address, |id| local && binder_target(project, id).is_some())
}

fn binder_target(project: &Project, id: Uuid) -> Option<Target> {
    super::reference_panels::eligible(project, id).then_some(Target::Binder(id))
}

pub(super) fn drop_target(
    ui: &egui::Ui,
    rect: egui::Rect,
    project: &Project,
    _pane: Uuid,
) -> Option<Target> {
    let hit = ui.interact(rect, ui.id().with("copyholder drop"), egui::Sense::hover());
    if !ui.is_enabled() {
        return None;
    }
    if hit.contains_pointer()
        && let Some(payload) = egui::DragAndDrop::payload::<DocumentLinkDrag>(ui.ctx())
    {
        let local =
            link_project(ui.ctx()).is_some_and(|receiver| receiver.matches(&payload.source));
        let target = resolve_document(project, local, &payload.address);
        if ui.input(|input| input.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(ui.ctx());
            return target;
        }
        if target.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
        } else {
            ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
        }
    }
    if hit.contains_pointer() && ui.input(|input| input.pointer.any_released()) {
        let ctx = ui.ctx();
        if let Some(payload) = egui::DragAndDrop::payload::<BookmarkDrag>(ctx)
            && payload.project == project.id
        {
            egui::DragAndDrop::clear_payload(ctx);
            return match &payload.row.target {
                ReferenceTarget::Item(id) => binder_target(project, *id),
                ReferenceTarget::External(url) => url_target(url),
            };
        }
        if let Some(payload) = egui::DragAndDrop::payload::<crate::BinderDrag>(ctx)
            && payload.source == ctx.viewport_id()
            && let [id] = payload.ids.as_slice()
            && let Some(target) = binder_target(project, *id)
        {
            egui::DragAndDrop::clear_payload(ctx);
            return Some(target);
        }
    }
    #[cfg(target_os = "macos")]
    if let Some((address, source)) = macos::take_url(ui.ctx(), _pane, rect, project) {
        let local = source.is_some_and(|source| {
            link_project(ui.ctx()).is_some_and(|receiver| receiver.matches(&source))
        });
        return resolve_document(project, local, &address);
    }
    let has_files = ui.input(|input| !input.raw.dropped_files.is_empty());
    if !has_files {
        return None;
    }
    let in_header = super::NativePointer::read()
        .and_then(|pointer| pointer.position_in_owner(ui.ctx()))
        .map_or_else(|| hit.contains_pointer(), |point| rect.contains(point));
    if !in_header {
        return None;
    }
    ui.input_mut(|input| {
        let path = input
            .raw
            .dropped_files
            .iter()
            .find_map(|file| file.path.as_ref())?;
        let url = Url::from_file_path(path).ok()?;
        input.raw.dropped_files.clear();
        Some(Target::External(url.into()))
    })
}

#[derive(Default)]
pub(crate) struct ExternalPreview {
    content: Option<Content>,
    #[cfg(target_os = "macos")]
    web: Option<web::View>,
}

enum Content {
    Media(Box<Item>),
    Page(Box<Viewer>),
    Loading(WebRequest),
    Text(String),
    Error(String),
}

struct WebRequest {
    response: Receiver<std::io::Result<Vec<u8>>>,
    canceled: Arc<AtomicBool>,
}

impl Drop for WebRequest {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Relaxed);
    }
}

impl WebRequest {
    fn start(ctx: &egui::Context, address: String) -> std::io::Result<Self> {
        let (sender, response) = mpsc::channel();
        let viewport = ctx.viewport_id();
        let ctx = ctx.clone();
        let canceled = Arc::new(AtomicBool::new(false));
        let worker_canceled = canceled.clone();
        std::thread::Builder::new()
            .name("copyholder web preview".into())
            .spawn(move || {
                let result = web_acquisition::acquire_preview(&address, &worker_canceled);
                let _ = sender.send(result);
                ctx.request_repaint_of(viewport);
            })?;
        Ok(Self { response, canceled })
    }
}

impl ExternalPreview {
    #[cfg(target_os = "macos")]
    pub(crate) fn web_commands(&self, ui: &mut egui::Ui) {
        if let Some(view) = &self.web {
            ui.separator();
            view.commands(ui);
        }
    }

    pub(crate) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        address: &str,
        media: &mut MediaViewer,
        instance: Uuid,
        zoom: egui::Id,
        allow_limited_navigation: bool,
    ) {
        self.draw_with_find(
            ui,
            address,
            media,
            (instance, zoom),
            allow_limited_navigation,
            None,
        );
    }

    pub(crate) fn draw_with_find(
        &mut self,
        ui: &mut egui::Ui,
        address: &str,
        media: &mut MediaViewer,
        (instance, zoom): (Uuid, egui::Id),
        _allow_limited_navigation: bool,
        find: Option<&mut crate::find_view::FindView>,
    ) {
        let Ok(url) = Url::parse(address) else {
            ui.label("Unresolved Link");
            return;
        };
        let path = if url.scheme() == "file" {
            let Some(path) = local_bookmark_file(address) else {
                ui.label("Unresolved Link");
                return;
            };
            match path.metadata() {
                Ok(info) if info.is_file() => (),
                Ok(_) => {
                    media.clear();
                    self.content = None;
                    ui.label("File Not Found");
                    return;
                }
                Err(error) => {
                    media.clear();
                    self.content = None;
                    if error.kind() == std::io::ErrorKind::NotFound {
                        ui.label("File Not Found");
                    } else {
                        ui.label(format!("Could not open file. {error}"));
                    }
                    return;
                }
            }
            Some(path)
        } else if matches!(url.scheme(), "http" | "https") {
            #[cfg(target_os = "macos")]
            {
                if self.web.is_none() {
                    self.web = web::View::new(ui.ctx(), &url, _allow_limited_navigation);
                }
                if let Some(view) = &self.web {
                    view.draw(ui, _allow_limited_navigation);
                    if let Some(find) = find {
                        view.find(ui, zoom, find);
                    }
                    return;
                }
            }
            None
        } else {
            ui.label("External Link");
            return;
        };
        let content = self.content.get_or_insert_with(|| {
            let result = if let Some(path) = path.as_deref() {
                file_content(ui.ctx(), path, &url, instance)
            } else {
                WebRequest::start(ui.ctx(), url.into()).map(Content::Loading)
            };
            result.unwrap_or_else(|error| {
                Content::Error(if path.is_some() {
                    error.to_string()
                } else {
                    web_load_failed().to_owned()
                })
            })
        });
        match content {
            Content::Media(item) => {
                media.draw_external(ui, item, zoom, find);
            }
            Content::Page(view) => view.draw_with_find(ui, zoom, true, find),
            Content::Loading(request) => {
                let result = match request.response.try_recv() {
                    Ok(result) => Some(result),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => {
                        Some(Err(std::io::Error::other("Request ended unexpectedly.")))
                    }
                };
                if let Some(result) = result {
                    *content = result
                        .and_then(|bytes| Viewer::load(ui.ctx(), &bytes))
                        .map(|view| Content::Page(Box::new(view)))
                        .unwrap_or_else(|_| Content::Error(web_load_failed().to_owned()));
                    ui.ctx().request_repaint();
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Loading…");
                    });
                }
            }
            Content::Text(text) => {
                if let Some(_path) = path.as_deref() {
                    #[cfg(target_os = "macos")]
                    if ui.button("Quick Look").clicked()
                        && let Err(error) = macos::quick_look(_path)
                    {
                        ui.label(error.to_string());
                    }
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    crate::editor_zoom::selectable_text(ui, zoom, text);
                });
            }
            Content::Error(message) => {
                ui.label(message.as_str());
                if path.is_some() && ui.button("Retry Preview").clicked() {
                    self.content = None;
                }
            }
        }
    }
}

fn web_load_failed() -> &'static str {
    "Failed to Load Web Archive"
}

fn file_content(
    ctx: &egui::Context,
    path: &Path,
    url: &Url,
    instance: Uuid,
) -> std::io::Result<Content> {
    match file_kind(path) {
        FileKind::Html => {
            let archive = Archive::local_html(url.clone(), read_linked(path)?);
            Viewer::from_archive(ctx, archive).map(|viewer| Content::Page(Box::new(viewer)))
        }
        FileKind::Media => {
            let mut item = Item::new("", Kind::Text);
            item.id = instance;
            item.external_media = Some(path.into());
            Ok(Content::Media(Box::new(item)))
        }
        FileKind::Text => {
            let bytes = read_linked(path)?;
            Ok(Content::Text(String::from_utf8_lossy(&bytes).into_owned()))
        }
        FileKind::Other => Err(std::io::Error::other("This file has no built-in preview.")),
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod macos;
