use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use plist::{Dictionary, Value};
use scraper::{ElementRef, Html, Node, Selector};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::{
    organization::ReferenceTarget,
    project::{Item, Project, ResearchMediaKind},
    rich_text::{
        CharacterFormat, FormatSpan, IMAGE_MARKER, ListDefinition, ListKind, ListMarkerStyle,
        ListPrefix, RichText,
    },
    web_archive::{self, Archive},
};

use super::{Engine, STANDARD, attachment, creation_timestamp, invalid, plain_text};

use crate::web_archive::{MAX_BYTES as MAX_ARCHIVE_BYTES, MAX_HTML_BYTES};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HtmlImportMode {
    #[default]
    WebArchives,
    Text,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct WebImportOptions {
    pub html: HtmlImportMode,
    pub convert_archives_to_text: bool,
    pub plain_text_extensions: String,
}

impl WebImportOptions {
    pub(crate) fn import_as_plain_text(&self, extension: &str) -> bool {
        !extension.is_empty()
            && self
                .plain_text_extensions
                .split(|ch: char| ch.is_ascii_whitespace() || ch == ',' || ch == ';')
                .any(|part| part.trim_start_matches('.').eq_ignore_ascii_case(extension))
    }
}

pub(super) fn import(
    path: &Path,
    extension: &str,
    options: &WebImportOptions,
    mut item: Item,
) -> io::Result<Item> {
    if !path.metadata()?.is_file() {
        return Err(invalid("Choose a regular web file."));
    }
    let file = File::open(path)?;
    item.created_at = creation_timestamp(&file);
    if extension == "webarchive" {
        let bytes = web_archive::read_file(file)?;
        if options.convert_archives_to_text {
            editable_archive(&Archive::parse(&bytes)?, &mut item)?;
        } else {
            item.attachments.push(attachment(path, &bytes));
            item.included = false;
        }
        return Ok(item);
    }

    let mut bytes = Vec::new();
    file.take(MAX_HTML_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_HTML_BYTES {
        return Err(invalid("HTML exceeds the 4 MB limit."));
    }
    let html = plain_text(&bytes)?;
    if options.import_as_plain_text(extension) {
        item.text = html;
    } else {
        let base = Url::from_file_path(path.canonicalize()?).ok();
        match options.html {
            HtmlImportMode::Text => {
                (item.text, item.rich_text) = editable_html(&html, base.as_ref(), None)?;
            }
            HtmlImportMode::WebArchives => {
                let archive = archive_html(html, base.as_ref())?;
                item.attachments
                    .push(attachment(&path.with_extension("webarchive"), &archive));
                item.included = false;
            }
        }
    }
    Ok(item)
}

fn archive_html(html: String, base: Option<&Url>) -> io::Result<Vec<u8>> {
    let bytes = encode_archive(
        archive_resource(html.into_bytes(), "text/html", Some("UTF-8"), base),
        Vec::new(),
        None,
    )?;
    Archive::parse(&bytes)?;
    Ok(bytes)
}

pub(super) fn archive_resource(
    bytes: Vec<u8>,
    mime: &str,
    encoding: Option<&str>,
    url: Option<&Url>,
) -> Dictionary {
    let mut record = Dictionary::new();
    record.insert("WebResourceData".into(), Value::Data(bytes));
    record.insert("WebResourceMIMEType".into(), mime.into());
    if let Some(encoding) = encoding {
        record.insert("WebResourceTextEncodingName".into(), encoding.into());
    }
    if let Some(url) = url {
        record.insert("WebResourceURL".into(), url.as_str().into());
    }
    record
}

pub(super) fn encode_archive(
    main: Dictionary,
    subresources: Vec<Value>,
    original: Option<&str>,
) -> io::Result<Vec<u8>> {
    let mut root = Dictionary::new();
    root.insert("WebMainResource".into(), Value::Dictionary(main));
    if !subresources.is_empty() {
        root.insert("WebSubresources".into(), Value::Array(subresources));
    }
    if let Some(original) = original {
        root.insert("ScribblerOriginalURL".into(), original.into());
    }
    let mut bytes = Vec::new();
    Value::Dictionary(root)
        .to_writer_binary(&mut bytes)
        .map_err(io::Error::other)?;
    Ok(bytes)
}

pub fn convert_managed_web_archive(project: &mut Project, id: Uuid) -> io::Result<bool> {
    let Some(item) = project.get_mut(id) else {
        return Ok(false);
    };
    let Some((index, ResearchMediaKind::WebArchive)) = item.managed_media() else {
        return Ok(false);
    };
    let data = &item.attachments[index].data_base64;
    if data.len() > MAX_ARCHIVE_BYTES.div_ceil(3) * 4 {
        return Err(invalid("WebArchive exceeds the 25 MB limit."));
    }
    let bytes = STANDARD.decode(data).map_err(io::Error::other)?;
    let archive = Archive::parse(&bytes)?;
    editable_archive(&archive, item)?;
    item.attachments.remove(index);
    item.mark_modified();

    if let Some(url) = archive.original_url() {
        let target = ReferenceTarget::External(url.into());
        if target.validate().is_err() {
            return Ok(true);
        }
        let organization = project
            .organization_state
            .get_or_insert_with(Default::default);
        if !organization
            .bookmarks_for(Some(id))
            .any(|bookmark| bookmark.target == target)
        {
            let _ = organization.add_bookmark(Some(id), "Original URL", target);
        }
    }
    Ok(true)
}

pub(super) fn editable_archive(archive: &Archive, item: &mut Item) -> io::Result<()> {
    (item.text, item.rich_text) = editable_html(
        &archive.main.html()?,
        archive.main.url.as_ref(),
        Some(archive),
    )?;
    Ok(())
}

fn editable_html(
    html: &str,
    base: Option<&Url>,
    archive: Option<&Archive>,
) -> io::Result<(String, Option<RichText>)> {
    let document = Html::parse_document(html);
    let base_selector = Selector::parse("head base[href]").expect("valid base selector");
    let override_base = document
        .select(&base_selector)
        .next()
        .and_then(|element| element.attr("href"))
        .and_then(|href| web_archive::resolve(base, href));
    let mut output = Body::default();
    if let Some(body) = document
        .select(&Selector::parse("body").expect("valid body selector"))
        .next()
    {
        output.element(
            body,
            override_base.as_ref().or(base),
            archive,
            CharacterFormat::default(),
            None,
            0,
        );
    }
    output.finish()
}

#[derive(Default)]
struct Body {
    text: String,
    spans: Vec<FormatSpan>,
    links: Vec<(std::ops::Range<usize>, ReferenceTarget)>,
    lists: Vec<ListPrefix>,
    list_stack: Vec<HtmlList>,
    list_count: u128,
    images: Vec<(usize, String, String)>,
    image_bytes: usize,
    space: bool,
    line_break: bool,
}

struct HtmlList {
    definition: ListDefinition,
    next_number: Option<usize>,
}

impl Body {
    fn finish(self) -> io::Result<(String, Option<RichText>)> {
        if self.text.trim().is_empty() {
            return Err(invalid("The web page has no editable content."));
        }
        let mut rich = RichText::from_spans(&self.text, self.spans);
        for (range, target) in self.links {
            rich.set_link(&self.text, range, target);
        }
        for prefix in self.lists {
            rich.set_list_prefix(&self.text, prefix);
        }
        for (anchor, name, data) in self.images {
            rich.register_embedded_image(&self.text, anchor, name, data);
        }
        let formatting = (rich != RichText::default()).then_some(rich);
        Ok((self.text, formatting))
    }

    fn element(
        &mut self,
        element: ElementRef<'_>,
        base: Option<&Url>,
        archive: Option<&Archive>,
        mut format: CharacterFormat,
        inherited_link: Option<&ReferenceTarget>,
        depth: usize,
    ) {
        let tag = element.value().name();
        if depth > 96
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
        let heading = matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
        format.bold |= heading || matches!(tag, "b" | "strong" | "th");
        format.italic |= matches!(tag, "i" | "em");
        format.underline |= tag == "u";
        format.strikethrough |= matches!(tag, "s" | "strike" | "del");

        let link = element
            .attr("href")
            .and_then(|href| web_archive::resolve(base, href))
            .filter(|url| url.as_str().len() <= 4096 && web_archive::browser_url(url))
            .map(|url| ReferenceTarget::External(url.into()));
        let link = if tag == "a" {
            link.as_ref()
        } else {
            inherited_link
        };
        let list = matches!(tag, "ol" | "ul");
        let block = heading
            || list
            || matches!(
                tag,
                "article"
                    | "aside"
                    | "blockquote"
                    | "br"
                    | "dd"
                    | "div"
                    | "dt"
                    | "figure"
                    | "figcaption"
                    | "footer"
                    | "header"
                    | "hr"
                    | "li"
                    | "main"
                    | "nav"
                    | "p"
                    | "pre"
                    | "section"
                    | "table"
                    | "tr"
            );
        if block {
            self.break_line();
        }
        if list {
            let start = element
                .attr("start")
                .and_then(|value| value.parse().ok())
                .unwrap_or(1);
            let ordered = tag == "ol";
            let style = if ordered {
                ListMarkerStyle::Decimal {
                    prefix: String::new(),
                    suffix: ".".into(),
                }
            } else {
                ListMarkerStyle::Bullet("•".into())
            };
            self.list_count += 1;
            self.list_stack.push(HtmlList {
                definition: ListDefinition {
                    id: Uuid::from_u128(self.list_count),
                    start,
                    style,
                },
                next_number: ordered.then_some(start),
            });
        }
        if tag == "li" {
            self.list_prefix();
        }
        if tag == "img" {
            let alt = element.attr("alt").unwrap_or_default();
            let resource = archive.and_then(|archive| {
                let url = web_archive::resolve(base, element.attr("src")?)?;
                archive.resource(&url)
            });
            if let Some(resource) = resource.filter(|resource| {
                self.images.len() < 100
                    && resource.bytes.len() <= MAX_HTML_BYTES.saturating_sub(self.image_bytes)
                    && image::guess_format(&resource.bytes).is_ok()
            }) {
                self.flush_space();
                let anchor = self.text.len();
                self.text.push(IMAGE_MARKER);
                self.image_bytes += resource.bytes.len();
                self.images.push((
                    anchor,
                    if alt.is_empty() { "Image" } else { alt }.into(),
                    STANDARD.encode(&resource.bytes),
                ));
            } else {
                self.run(alt, format, link);
            }
        }
        for child in element.children() {
            match child.value() {
                Node::Text(text) => self.run(text, format, link),
                Node::Element(_) => {
                    if let Some(child) = ElementRef::wrap(child) {
                        self.element(child, base, archive, format, link, depth + 1);
                    }
                }
                _ => {}
            }
        }
        if list {
            self.list_stack.pop();
        }
        if block {
            self.break_line();
        }
    }

    fn break_line(&mut self) {
        self.space = false;
        self.line_break = !self.text.is_empty();
    }

    fn flush_space(&mut self) {
        if std::mem::take(&mut self.line_break) {
            self.text.push('\n');
        } else if std::mem::take(&mut self.space) && !self.text.ends_with(char::is_whitespace) {
            self.text.push(' ');
        }
        self.space = false;
    }

    fn list_prefix(&mut self) {
        self.flush_space();
        let start = self.text.len();
        let depth = self.list_stack.len().saturating_sub(1);
        self.text.push_str(&"    ".repeat(depth));
        let kind = if let Some(number) = self
            .list_stack
            .last_mut()
            .and_then(|list| list.next_number.as_mut())
        {
            self.text.push_str(&format!("{number}. "));
            let kind = ListKind::Numbered(*number);
            *number = number.saturating_add(1);
            kind
        } else {
            self.text.push_str("• ");
            ListKind::Bullet
        };
        self.lists.push(ListPrefix {
            range: start..self.text.len(),
            depth,
            kind,
            list: self.list_stack.last().map(|list| list.definition.clone()),
        });
    }

    fn run(&mut self, text: &str, format: CharacterFormat, link: Option<&ReferenceTarget>) {
        let mut start = None;
        for ch in text.chars() {
            if matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{c}') {
                self.space = !self.line_break && !self.text.is_empty();
            } else {
                self.flush_space();
                start.get_or_insert(self.text.len());
                self.text
                    .push(if ch == IMAGE_MARKER { '\u{fffd}' } else { ch });
            }
        }
        if let Some(start) = start {
            let range = start..self.text.len();
            if format != CharacterFormat::default() {
                self.spans.push(FormatSpan {
                    range: range.clone(),
                    format,
                });
            }
            if let Some(target) = link.filter(|_| self.links.len() < 4096) {
                self.links.push((range, target.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_html_preserves_list_identity_and_rendered_prefixes() {
        let (text, rich) = editable_html(
            "<ol start='5'><li>Outer<ul><li>Nested</li></ul></li><li>Next</li></ol>             <ol start='5'><li>Adjacent</li></ol>",
            None,
            None,
        )
        .unwrap();
        let rich = rich.unwrap();
        let lists = rich.list_prefixes();
        assert_eq!(text, "5. Outer\n    • Nested\n6. Next\n5. Adjacent");
        assert_eq!(
            lists
                .iter()
                .map(|prefix| &text[prefix.range.clone()])
                .collect::<Vec<_>>(),
            ["5. ", "    • ", "6. ", "5. "]
        );

        let outer = lists[0].list.as_ref().unwrap();
        let inner = lists[1].list.as_ref().unwrap();
        let next_outer = lists[2].list.as_ref().unwrap();
        let adjacent = lists[3].list.as_ref().unwrap();
        assert_eq!(outer.start, 5);
        assert_eq!(adjacent.start, 5);
        assert_eq!(outer.id, next_outer.id);
        assert_ne!(outer.id, adjacent.id);
        assert_ne!(outer.id, inner.id);
        assert_eq!(inner.style, ListMarkerStyle::Bullet("•".into()));
        assert_eq!(lists[1].depth, 1);
    }
}
