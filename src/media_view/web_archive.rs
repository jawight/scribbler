use std::{
    collections::{HashMap, HashSet},
    io,
};

use eframe::egui::{self, RichText, TextureHandle};
use scraper::{ElementRef, Html, Node, Selector};
use scribbler::web_archive::{Archive, Resource, browser_url, resolve};
use url::Url;

use crate::editor_zoom::{self, Command};

#[derive(Debug)]
enum Part {
    Text {
        text: String,
        heading: bool,
        link: Option<Url>,
    },
    Image {
        url: Option<Url>,
        alt: String,
    },
    Break,
}

struct Page {
    parts: Vec<Part>,
    images: HashMap<Url, TextureHandle>,
}

pub(crate) struct Viewer {
    archive: Archive,
    page: Page,
    history: Vec<Option<Url>>,
    current: usize,
    zoom: f32,
    message: Option<String>,
    selection: Option<std::ops::Range<usize>>,
}

impl Viewer {
    pub(crate) fn load(ctx: &egui::Context, bytes: &[u8]) -> io::Result<Self> {
        Self::from_archive(ctx, Archive::parse(bytes)?)
    }

    pub(crate) fn from_archive(ctx: &egui::Context, archive: Archive) -> io::Result<Self> {
        let page = Page::load(ctx, &archive, &archive.main)?;
        Ok(Self {
            archive,
            page,
            history: vec![None],
            current: 0,
            zoom: 100.0,
            message: None,
            selection: None,
        })
    }

    pub(crate) fn draw_with_find(
        &mut self,
        ui: &mut egui::Ui,
        id: egui::Id,
        open_in_browser: bool,
        find: Option<&mut crate::find_view::FindView>,
    ) {
        let focus = id.with("archived page");
        editor_zoom::register(ui, id, focus, true, false);
        for command in editor_zoom::take_commands(ui, id) {
            if matches!(command, Command::In | Command::Out) {
                self.zoom = editor_zoom::step(self.zoom, command == Command::In);
            }
        }
        ui.horizontal_wrapped(|ui| {
            let back = ui
                .add_enabled(self.current > 0, egui::Button::new("Back"))
                .clicked();
            let forward = ui
                .add_enabled(
                    self.current + 1 < self.history.len(),
                    egui::Button::new("Forward"),
                )
                .clicked();
            if back || forward {
                let target = if back {
                    self.current - 1
                } else {
                    self.current + 1
                };
                let url = self.history[target].clone();
                if self.show_page(ui.ctx(), url.as_ref()) {
                    self.current = target;
                }
            }
            ui.label(format!("{}%", self.zoom));
            if let Some(address) = self.archive.original_url()
                && let Ok(url) = Url::parse(address)
                && browser_url(&url)
            {
                if ui.button("Open Original").on_hover_text(address).clicked() {
                    open_url(ui, &url);
                }
                if ui.button("Copy Original URL").clicked() {
                    ui.ctx().copy_text(address.to_owned());
                }
            }
        });
        if let Some(message) = &self.message {
            ui.label(message);
        }
        let mut scroll_to_match = false;
        if let Some(find) = find {
            let mut plain = String::new();
            for part in &self.page.parts {
                match part {
                    Part::Text { text, .. } => plain.push_str(text),
                    Part::Break => plain.push('\n'),
                    Part::Image { .. } => {}
                }
            }
            if !plain.trim().is_empty() {
                let selected = self.selection.clone().and_then(|range| plain.get(range));
                let selection = &mut self.selection;
                let anchor = selection.clone();
                find.read_only(ui, focus, selected, |query, case_sensitive, direction| {
                    let found = scribbler::writing::document_find(
                        &plain,
                        query,
                        anchor,
                        direction,
                        None,
                        scribbler::writing::DocumentFindOptions {
                            case_sensitive,
                            whole_word: false,
                        },
                    );
                    if let Some(found) = found {
                        *selection = Some(found);
                        scroll_to_match = true;
                    }
                    scroll_to_match
                });
            }
        }
        let mut offset = 0;
        let response = egui::ScrollArea::vertical()
            .id_salt(id.with(self.current))
            .show(ui, |ui| {
                let mut clicked = None;
                for parts in self.page.parts.split(|part| matches!(part, Part::Break)) {
                    if parts.is_empty() {
                        offset += 1;
                        continue;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for part in parts {
                            match part {
                                Part::Text {
                                    text,
                                    heading,
                                    link,
                                } => {
                                    let base = if *heading { 23.0 } else { 16.0 };
                                    let size = base * self.zoom / 100.0;
                                    let segment = offset..offset + text.len();
                                    offset = segment.end;
                                    let selected = self.selection.as_ref().and_then(|range| {
                                        let start = range.start.max(segment.start);
                                        let end = range.end.min(segment.end);
                                        (start < end)
                                            .then(|| (start - segment.start)..(end - segment.start))
                                    });
                                    let color = link.as_ref().map(|_| ui.visuals().hyperlink_color);
                                    let mut job = egui::text::LayoutJob::default();
                                    let mut append = |text: &str, selected: bool| {
                                        let style = if *heading {
                                            egui::TextStyle::Heading
                                        } else {
                                            egui::TextStyle::Body
                                        };
                                        let mut font = style.resolve(ui.style());
                                        font.size = size;
                                        job.append(
                                            text,
                                            0.0,
                                            egui::TextFormat {
                                                font_id: font,
                                                color: color
                                                    .unwrap_or_else(|| ui.visuals().text_color()),
                                                background: if selected {
                                                    ui.visuals().selection.bg_fill
                                                } else {
                                                    egui::Color32::TRANSPARENT
                                                },
                                                ..Default::default()
                                            },
                                        );
                                    };
                                    if let Some(range) = &selected {
                                        append(&text[..range.start], false);
                                        append(&text[range.clone()], true);
                                        append(&text[range.end..], false);
                                    } else {
                                        append(text, false);
                                    }
                                    let response = if let Some(url) = link {
                                        let response = ui.link(job).on_hover_text(url.as_str());
                                        if response.clicked() {
                                            clicked = Some(url.clone());
                                        }
                                        response
                                    } else {
                                        ui.label(job)
                                    };
                                    if scroll_to_match && selected.is_some() {
                                        response.scroll_to_me(Some(egui::Align::Center));
                                    }
                                }
                                Part::Image { url, alt } => {
                                    if let Some(texture) =
                                        url.as_ref().and_then(|url| self.page.images.get(url))
                                    {
                                        let size = texture.size_vec2();
                                        ui.add(
                                            egui::Image::new((texture.id(), size))
                                                .max_width(ui.available_width().max(1.0)),
                                        );
                                    } else {
                                        let label = if alt.is_empty() {
                                            "Image unavailable in archive".to_owned()
                                        } else {
                                            format!("{alt} (image unavailable in archive)")
                                        };
                                        ui.label(RichText::new(label).weak());
                                    }
                                }
                                Part::Break => unreachable!("paragraphs exclude breaks"),
                            }
                        }
                    });
                    offset += 1;
                }
                clicked
            });
        if let Some(url) = response.inner {
            ui.ctx().request_repaint();
            if open_in_browser ^ ui.input(|input| input.modifiers.alt) {
                open_url(ui, &url);
            } else if self.show_page(ui.ctx(), Some(&url)) {
                self.history.truncate(self.current + 1);
                self.history.push(Some(url));
                if self.history.len() > 100 {
                    self.history.remove(0);
                } else {
                    self.current += 1;
                }
            }
        }
        let focus_response = ui.interact(
            response.inner_rect,
            focus,
            egui::Sense::focusable_noninteractive(),
        );
        if ui.is_enabled()
            && ui.input(|input| {
                input.pointer.primary_clicked()
                    && input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| focus_response.rect.contains(pos))
            })
        {
            focus_response.request_focus();
        }
    }

    fn show_page(&mut self, ctx: &egui::Context, url: Option<&Url>) -> bool {
        let page = match url {
            Some(url) => self.archive.resource(url),
            None => Some(&self.archive.main),
        }
        .ok_or_else(|| io::Error::other("This page was not captured in the archive."))
        .and_then(|resource| Page::load(ctx, &self.archive, resource));
        match page {
            Ok(page) => {
                self.page = page;
                self.selection = None;
                self.message = None;
                true
            }
            Err(error) => {
                self.message = Some(error.to_string());
                false
            }
        }
    }
}

fn open_url(ui: &egui::Ui, url: &Url) {
    if browser_url(url) {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url.as_str()));
    }
}

impl Page {
    fn load(ctx: &egui::Context, archive: &Archive, resource: &Resource) -> io::Result<Self> {
        let html = Html::parse_document(&resource.html()?);
        let selector = Selector::parse("body").expect("valid body selector");
        let mut parts = Vec::new();
        if let Some(body) = html.select(&selector).next() {
            let base = Selector::parse("head base[href]").expect("valid base selector");
            let base = html
                .select(&base)
                .next()
                .and_then(|element| element.attr("href"))
                .and_then(|href| resolve(resource.url.as_ref(), href));
            content(
                body,
                base.as_ref().or(resource.url.as_ref()),
                None,
                false,
                0,
                &mut parts,
            );
        }
        if !parts.iter().any(|part| !matches!(part, Part::Break)) {
            return Err(io::Error::other(
                "Archived page has no displayable content.",
            ));
        }
        let mut images = HashMap::new();
        let mut remaining = 6_000_000;
        let mut attempted = HashSet::new();
        for part in &parts {
            let Part::Image { url: Some(url), .. } = part else {
                continue;
            };
            if remaining < 345_600 || attempted.len() >= 100 {
                break;
            }
            if !attempted.insert(url) {
                continue;
            }
            // Every byte comes from the capture, including resources whose keys are file URLs.
            if let Some(image) = archive.resource(url)
                && let Ok(pixels) = crate::rich_view::decode_image(&image.bytes)
            {
                remaining -= pixels.size[0] * pixels.size[1];
                images.insert(
                    url.clone(),
                    ctx.load_texture(url.as_str(), pixels, egui::TextureOptions::LINEAR),
                );
            }
        }
        Ok(Self { parts, images })
    }
}

fn content(
    element: ElementRef<'_>,
    base: Option<&Url>,
    parent_link: Option<&Url>,
    heading: bool,
    depth: usize,
    parts: &mut Vec<Part>,
) {
    // Static rendering only. Skip active content and bound nesting of untrusted documents.
    let tag = element.value().name();
    if depth > 96
        || parts.len() >= 20_000
        || element.attr("hidden").is_some()
        || matches!(
            tag,
            "script"
                | "style"
                | "iframe"
                | "object"
                | "embed"
                | "template"
                | "svg"
                | "math"
                | "form"
                | "noscript"
        )
    {
        return;
    }
    let heading_tag = matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
    let heading = heading || heading_tag;
    let block = matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "br"
            | "div"
            | "dl"
            | "dt"
            | "dd"
            | "figure"
            | "figcaption"
            | "footer"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "table"
            | "tr"
            | "ul"
    ) || heading_tag;
    if block {
        line_break(parts);
    }
    if tag == "img" {
        let url = element
            .attr("src")
            .and_then(|src| resolve(base, src))
            .map(|mut url| {
                url.set_fragment(None);
                url
            });
        parts.push(Part::Image {
            url,
            alt: element.attr("alt").unwrap_or_default().into(),
        });
    }
    let link = element
        .attr("href")
        .filter(|_| tag == "a")
        .and_then(|href| resolve(base, href))
        .filter(browser_url);
    let link = link.as_ref().or(parent_link);
    for child in element.children() {
        if parts.len() >= 20_000 {
            break;
        }
        if let Some(child) = ElementRef::wrap(child) {
            content(child, base, link, heading, depth + 1, parts);
        } else if let Node::Text(text) = child.value() {
            let text = collapse_space(text);
            if text.trim().is_empty() && !matches!(parts.last(), Some(Part::Text { .. })) {
                continue;
            }
            if let Some(Part::Text {
                text: previous,
                heading: previous_heading,
                link: previous_link,
            }) = parts.last_mut()
                && *previous_heading == heading
                && previous_link.as_ref() == link
            {
                let next = if previous.ends_with(' ') {
                    text.trim_start()
                } else {
                    &text
                };
                previous.push_str(next);
            } else {
                parts.push(Part::Text {
                    text,
                    heading,
                    link: link.cloned(),
                });
            }
        }
    }
    if block {
        line_break(parts);
    }
}

fn line_break(parts: &mut Vec<Part>) {
    if parts
        .last()
        .is_some_and(|part| !matches!(part, Part::Break))
    {
        parts.push(Part::Break);
    }
}

fn collapse_space(text: &str) -> String {
    let mut result = String::new();
    let mut last_space = false;
    for ch in text.chars() {
        let space = matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{000c}');
        if !space || !last_space {
            result.push(if space { ' ' } else { ch });
        }
        last_space = space;
    }
    result
}
