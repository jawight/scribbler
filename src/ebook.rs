use crate::rich_text::FormatSpan;
use crate::scriptwriting::Element;

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EbookChapter<'a> {
    pub title: &'a str,
    pub text: &'a str,
}

/// A chapter whose body can contain images at object-replacement markers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EbookIllustratedChapter<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub images: &'a [EbookImage<'a>],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EbookImage<'a> {
    /// UTF-8 byte offset of the image marker in the chapter text.
    pub anchor: usize,
    pub alt: &'a str,
    pub bytes: &'a [u8],
}

#[derive(Default)]
pub(crate) struct EbookChapterMarkup<'a> {
    pub id: Option<uuid::Uuid>,
    pub heading_override: Option<&'a str>,
    pub heading_small_caps: &'a [std::ops::Range<usize>],
    pub separate_heading_lines: bool,
    pub preserve_heading_whitespace: bool,
    pub links: &'a [EbookLink],
    pub formats: &'a [FormatSpan],
    pub script: &'a [(usize, Element)],
    pub footnotes: &'a [EbookFootnote<'a>],
    pub equations: &'a [(usize, &'a str)],
    pub separator: EbookSeparatorRef<'a>,
    pub parent: Option<usize>,
}

impl ContentsOptions {
    pub(crate) fn title(&self) -> &str {
        default_if_blank(&self.title, "Contents")
    }
}

#[derive(Clone, Debug, Default, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EbookSeparator {
    #[default]
    SectionBreak,
    SingleReturn,
    EmptyLine,
    Custom(String),
}

impl EbookSeparator {
    pub(crate) fn as_join(&self) -> EbookSeparatorRef<'_> {
        match self {
            Self::SectionBreak => EbookSeparatorRef::NewSection,
            Self::SingleReturn => EbookSeparatorRef::Joined(None),
            Self::EmptyLine => EbookSeparatorRef::Joined(Some("")),
            Self::Custom(text) => EbookSeparatorRef::Joined(Some(text)),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) enum EbookSeparatorRef<'a> {
    #[default]
    NewSection,
    Joined(Option<&'a str>),
}

pub(crate) struct EbookFootnote<'a> {
    pub offset: usize,
    pub number: usize,
    pub body: &'a str,
}

pub(crate) struct EbookLink {
    pub range: std::ops::Range<usize>,
    pub href: String,
}

pub(crate) fn item_reference(chapter: usize, item: uuid::Uuid) -> String {
    format!("{}#{}", chapter_filename(chapter), item_anchor(item))
}

fn item_anchor(item: uuid::Uuid) -> String {
    format!("item-{item}")
}

#[derive(Clone, Debug, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
#[serde(default)]
pub struct ContentsOptions {
    pub visible: bool,
    pub title: String,
    pub centered: bool,
    pub bold_entries: bool,
    pub flat: bool,
    pub omit_landmarks: bool,
}

impl Default for ContentsOptions {
    fn default() -> Self {
        Self {
            visible: true,
            title: String::new(),
            centered: false,
            bold_entries: false,
            flat: false,
            omit_landmarks: false,
        }
    }
}

#[derive(Clone, Debug, Default, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
#[serde(default)]
pub struct EbookMetadata {
    pub contributors: String,
    pub subjects: String,
    pub description: String,
    pub date: String,
    pub identifier: String,
    pub publisher: String,
    pub rights: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Epub2Options {
    pub adobe_page_template: bool,
    pub screenplay_style: bool,
    pub screenplay_css: String,
    pub retain_source: bool,
}

impl Epub2Options {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn default_screenplay_css() -> &'static str {
        LEGACY_SCRIPT_STYLE.trim()
    }

    pub fn source_destination(&self, destination: &Path) -> Option<PathBuf> {
        self.retain_source
            .then(|| destination.with_extension("source"))
    }
}

#[derive(Default)]
pub(crate) struct EbookPresentation<'a> {
    pub epub2: Option<&'a Epub2Options>,
    pub headings: &'a [bool],
    pub markup: &'a [EbookChapterMarkup<'a>],
    pub contents: ContentsOptions,
    pub contents_after: Option<usize>,
    pub authored_contents: Option<EbookAuthoredContents<'a>>,
    pub metadata: EbookMetadata,
    pub cover: Option<EbookCover<'a>>,
}

pub(crate) struct EbookAuthoredContents<'a> {
    pub heading: &'a str,
    pub entries: Vec<EbookContentsEntry<'a>>,
}

pub(crate) struct EbookContentsEntry<'a> {
    pub label: &'a str,
    pub href: String,
    pub parent: Option<usize>,
}

pub(crate) struct EbookCover<'a> {
    pub bytes: &'a [u8],
    pub page_title: Option<&'a str>,
}

struct PreparedCover<'a> {
    image: PackagedImage<'a>,
    title: Option<String>,
}

const EPUB_MEDIA_TYPE: &str = "application/epub+zip";
const XHTML_11: &str = r#"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">"#;
const PAGE_TEMPLATE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ade:template xmlns:ade="http://ns.adobe.com/2006/ade" xmlns="http://www.w3.org/1999/xhtml">
  <ade:style>
    @page { margin: 1em; }
  </ade:style>
  <ade:page-master ade:name="default">
    <ade:region ade:name="body" ade:flow="xsl-region-body"
        ade:top="1em" ade:bottom="1em" ade:left="1em" ade:right="1em"/>
  </ade:page-master>
</ade:template>
"#;
const EPUB2_CSS: &str =
    "body { margin: 1em; } p { white-space: pre-wrap; } img { max-width: 100%; height: auto; }\n";
const XHTML: &str = "http://www.w3.org/1999/xhtml";
const EPUB: &str = "http://www.idpf.org/2007/ops";
const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;
const MATHML: &str = "http://www.w3.org/1998/Math/MathML";

pub(crate) fn mathml(equation: &crate::rich_text::Equation) -> Option<String> {
    let document = roxmltree::Document::parse(equation.mathml.as_deref()?).ok()?;
    let root = document.root_element();
    if root.tag_name().name() != "math" {
        return None;
    }
    let display = if equation.display { "block" } else { "inline" };
    let mut markup = format!(r#"<math xmlns="{MATHML}" display="{display}""#);
    append_mathml(root, &mut markup, 0)?;
    Some(markup)
}

fn append_mathml(node: roxmltree::Node<'_, '_>, output: &mut String, depth: usize) -> Option<()> {
    let tag = node.tag_name();
    let name = tag.name();
    if depth > 64
        || tag.namespace().is_some_and(|namespace| namespace != MATHML)
        || !matches!(
            name,
            "math"
                | "mrow"
                | "mi"
                | "mn"
                | "mo"
                | "mtext"
                | "mspace"
                | "ms"
                | "mfrac"
                | "msqrt"
                | "mroot"
                | "mstyle"
                | "merror"
                | "mpadded"
                | "mphantom"
                | "mfenced"
                | "menclose"
                | "msub"
                | "msup"
                | "msubsup"
                | "munder"
                | "mover"
                | "munderover"
                | "mmultiscripts"
                | "mprescripts"
                | "none"
                | "mtable"
                | "mtr"
                | "mtd"
                | "mlabeledtr"
                | "semantics"
                | "annotation"
        )
    {
        return None;
    }
    if depth > 0 {
        write!(output, "<{name}").ok()?;
    }
    for attribute in node.attributes() {
        let key = attribute.name();
        if attribute.namespace().is_none()
            && matches!(
                key,
                "mathvariant"
                    | "mathsize"
                    | "mathcolor"
                    | "mathbackground"
                    | "displaystyle"
                    | "scriptlevel"
                    | "form"
                    | "fence"
                    | "separator"
                    | "lspace"
                    | "rspace"
                    | "stretchy"
                    | "symmetric"
                    | "maxsize"
                    | "minsize"
                    | "largeop"
                    | "movablelimits"
                    | "accent"
                    | "accentunder"
                    | "width"
                    | "height"
                    | "depth"
                    | "voffset"
                    | "linebreak"
                    | "linethickness"
                    | "numalign"
                    | "denomalign"
                    | "bevelled"
                    | "open"
                    | "close"
                    | "separators"
                    | "notation"
                    | "align"
                    | "rowalign"
                    | "columnalign"
                    | "rowspacing"
                    | "columnspacing"
                    | "rowspan"
                    | "columnspan"
                    | "rowlines"
                    | "columnlines"
                    | "frame"
                    | "encoding"
                    | "dir"
            )
        {
            write!(output, r#" {key}="{}""#, escape(attribute.value()).ok()?).ok()?;
        }
    }
    output.push('>');
    for child in node.children() {
        if child.is_element() {
            append_mathml(child, output, depth + 1)?;
        } else if let Some(text) = child.text().filter(|_| child.is_text()) {
            output.push_str(&escape(text).ok()?);
        }
    }
    write!(output, "</{name}>").ok()
}

pub fn write_epub(
    chapters: &[EbookChapter<'_>],
    title: &str,
    language: &str,
    destination: &Path,
) -> io::Result<()> {
    write_epub_with_author(chapters, title, language, "", destination)
}

pub fn write_epub_with_author(
    chapters: &[EbookChapter<'_>],
    title: &str,
    language: &str,
    authors: &str,
    destination: &Path,
) -> io::Result<()> {
    let chapters = chapters
        .iter()
        .map(|chapter| EbookIllustratedChapter {
            title: chapter.title,
            text: chapter.text,
            images: &[],
        })
        .collect::<Vec<_>>();
    write_epub_with_images(&chapters, title, language, authors, destination)
}

pub fn write_epub_with_images(
    chapters: &[EbookIllustratedChapter<'_>],
    title: &str,
    language: &str,
    authors: &str,
    destination: &Path,
) -> io::Result<()> {
    write_epub_with_layout(
        chapters,
        title,
        language,
        authors,
        EbookPresentation::default(),
        destination,
    )
}

pub(crate) fn write_epub_with_layout(
    chapters: &[EbookIllustratedChapter<'_>],
    title: &str,
    language: &str,
    authors: &str,
    presentation: EbookPresentation<'_>,
    destination: &Path,
) -> io::Result<()> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let staging =
        TempDirectory::create(parent.join(format!(".scribbler-epub-{}", uuid::Uuid::new_v4())))?;
    let options = presentation.epub2;
    let root = staging.0.join("source");
    fs::create_dir(&root)?;
    let meta = root.join("META-INF");
    let epub = root.join("EPUB");
    fs::create_dir(&meta)?;
    fs::create_dir(&epub)?;
    fs::write(root.join("mimetype"), EPUB_MEDIA_TYPE)?;
    fs::write(
        meta.join("container.xml"),
        format!(
            r#"{XML}
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="EPUB/package.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#
        ),
    )?;
    write_ebook_package(chapters, title, language, authors, presentation, &epub)?;

    if let Some(options) = options {
        return publish_epub2(&root, options, destination);
    }
    zip(&root, &["-q", "-X", "-0", "book.epub", "mimetype"])?;
    zip(&root, &["-q", "-X", "-r", "book.epub", "META-INF", "EPUB"])?;
    let archive = root.join("book.epub");
    File::open(&archive)?.sync_all()?;
    fs::rename(archive, destination)
}

fn publish_epub2(root: &Path, options: &Epub2Options, destination: &Path) -> io::Result<()> {
    let mut entries = vec![
        ("mimetype".to_owned(), EPUB_MEDIA_TYPE.as_bytes().to_vec()),
        (
            "META-INF/container.xml".to_owned(),
            fs::read(root.join("META-INF/container.xml"))?,
        ),
    ];
    let mut resources = fs::read_dir(root.join("EPUB"))?.collect::<io::Result<Vec<_>>>()?;
    resources.sort_by_key(|entry| entry.file_name());
    for entry in resources {
        entries.push((
            format!("EPUB/{}", entry.file_name().to_string_lossy()),
            fs::read(entry.path())?,
        ));
    }
    let archive = root.with_file_name("book.epub");
    fs::write(&archive, crate::compile::stored_zip::write(&entries)?)?;
    File::open(&archive)?.sync_all()?;
    if let Some(source) = options.source_destination(destination) {
        crate::interchange::export_directory::rename_exclusive(root, &source).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "Could not publish retained EPUB 2 source at {}: {error}",
                    source.display()
                ),
            )
        })?;
        if let Err(error) = fs::rename(&archive, destination) {
            if let Err(cleanup) = fs::rename(&source, root) {
                return Err(io::Error::other(format!(
                    "{error}. Could not roll back retained EPUB 2 source: {cleanup}"
                )));
            }
            return Err(error);
        }
    } else {
        fs::rename(&archive, destination)?;
    }
    Ok(())
}

pub(crate) fn write_ebook_package(
    chapters: &[EbookIllustratedChapter<'_>],
    title: &str,
    language: &str,
    authors: &str,
    presentation: EbookPresentation<'_>,
    epub: &Path,
) -> io::Result<()> {
    if chapters.is_empty() {
        return Err(invalid_input(
            "Select at least one section to compile an EPUB.",
        ));
    }
    let book_title = escape(default_if_blank(title, "Untitled"))?;
    let language = escape(default_if_blank(language, "en"))?;
    let options = presentation.epub2;
    let legacy = options.is_some();
    let metadata = &presentation.metadata;
    let mut publication_fields = String::new();
    for (tag, entries, separator) in [
        ("creator", authors, ';'),
        ("contributor", metadata.contributors.as_str(), ';'),
        ("subject", metadata.subjects.as_str(), ','),
    ] {
        for value in entries
            .split(separator)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            append_metadata(&mut publication_fields, tag, value)?;
        }
    }
    for (tag, value) in [
        ("description", &metadata.description),
        ("date", &metadata.date),
        ("publisher", &metadata.publisher),
        ("rights", &metadata.rights),
    ] {
        if !value.trim().is_empty() {
            append_metadata(&mut publication_fields, tag, value)?;
        }
    }
    let mut sections: Vec<Chapter<'_>> = Vec::new();
    let mut notes = Vec::new();
    for (index, chapter) in chapters.iter().enumerate() {
        let defaults = EbookChapterMarkup::default();
        let markup = presentation.markup.get(index).unwrap_or(&defaults);
        let item = prepare_chapter(
            chapter,
            index + 1,
            presentation.headings.get(index).copied().unwrap_or(true),
            markup,
        )?;
        if let EbookSeparatorRef::Joined(separator) = markup.separator
            && let Some(section) = sections.last_mut()
        {
            let mut lines = vec![String::new()];
            if let Some(separator) = separator {
                append_text(&mut lines, separator, 0, None, &[], &mut false)?;
            } else {
                lines.clear();
            }
            section.items.push((lines, item));
        } else {
            sections.push(Chapter {
                parent: markup.parent,
                items: vec![(Vec::new(), item)],
            });
        }
        notes.extend(
            markup
                .footnotes
                .iter()
                .map(|note| (sections.len() - 1, note)),
        );
    }
    let chapters = sections;
    let has_notes = !notes.is_empty();
    let navigation = Navigation::new(&chapters, presentation.contents.flat);

    let contents_options = &presentation.contents;
    let contents_title = escape(contents_options.title())?;
    let cover = presentation.cover.as_ref().map(prepare_cover).transpose()?;
    let cover_title = cover.as_ref().and_then(|cover| cover.title.as_deref());

    let generated = format!("urn:uuid:{}", uuid::Uuid::new_v4());
    let identifier = escape(default_if_blank(metadata.identifier.trim(), &generated))?;
    let modified = if legacy {
        String::new()
    } else {
        let date = checked_output(
            "/bin/date",
            Command::new("/bin/date")
                .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
                .output()?,
        )?;
        String::from_utf8_lossy(&date).trim().to_owned()
    };

    fs::write(
        epub.join("package.opf"),
        package(
            &book_title,
            &language,
            &identifier,
            &publication_fields,
            &modified,
            &chapters,
            contents_options
                .visible
                .then_some(presentation.contents_after.unwrap_or(0)),
            cover.as_ref(),
            has_notes,
            options,
        ),
    )?;
    if !legacy || contents_options.visible {
        fs::write(
            epub.join("contents.xhtml"),
            contents(
                &contents_title,
                &language,
                &navigation,
                &presentation,
                cover_title,
                has_notes,
            )?,
        )?;
    }
    if let Some(options) = options {
        fs::write(epub.join("style.css"), EPUB2_CSS)?;
        if options.adobe_page_template {
            fs::write(epub.join("page-template.xpgt"), PAGE_TEMPLATE)?;
        }
        if options.screenplay_style {
            fs::write(epub.join("screenplay.css"), screenplay_css(options))?;
        }
    }
    fs::write(
        epub.join("navigation.ncx"),
        legacy_navigation(
            &book_title,
            &language,
            &identifier,
            &navigation,
            contents_options.visible.then_some(contents_title.as_str()),
            cover_title,
            has_notes,
        ),
    )?;
    if has_notes {
        fs::write(
            epub.join("notes.xhtml"),
            endnotes(&language, &notes, legacy)?,
        )?;
    }
    if let Some(cover) = cover {
        fs::write(epub.join(cover.image.filename), cover.image.bytes)?;
        if let Some(title) = cover.title {
            let filename = cover_filename(cover.image.media_type);
            let header = xhtml_header(&language, legacy);
            let body_type = body_type("cover", legacy);
            let (block_start, block_end) = if legacy {
                ("<div>", "</div>")
            } else {
                ("", "")
            };
            fs::write(
                epub.join("cover.xhtml"),
                format!(
                    r#"{header}
  <head><title>{title}</title></head>
  <body{body_type}>{block_start}<img src="{filename}" alt="{title}" style="max-width: 100%; height: auto;"/>{block_end}</body>
</html>
"#
                ),
            )?;
        }
    }
    for (index, chapter) in chapters.iter().enumerate() {
        fs::write(
            epub.join(chapter_filename(index)),
            chapter.xhtml(&language, options),
        )?;
        for image in chapter.images() {
            fs::write(epub.join(&image.filename), image.bytes)?;
        }
    }

    Ok(())
}

struct Chapter<'a> {
    parent: Option<usize>,
    items: Vec<(Vec<String>, ChapterItem<'a>)>,
}

struct ChapterItem<'a> {
    title: String,
    heading_lines: Vec<String>,
    heading: bool,
    preserve_heading_whitespace: bool,
    id: Option<uuid::Uuid>,
    paragraphs: Vec<String>,
    script: Vec<(usize, Element)>,
    images: Vec<PackagedImage<'a>>,
    mathml: bool,
}

struct PackagedImage<'a> {
    id: String,
    filename: String,
    media_type: &'static str,
    bytes: &'a [u8],
}

enum ChapterAttachment<'image, 'math> {
    Raster(EbookImage<'image>),
    MathMl(&'math str),
}

fn prepare_chapter<'a>(
    chapter: &EbookIllustratedChapter<'a>,
    number: usize,
    heading: bool,
    markup: &EbookChapterMarkup<'_>,
) -> io::Result<ChapterItem<'a>> {
    let mut attachments = chapter
        .images
        .iter()
        .map(|&image| (image.anchor, ChapterAttachment::Raster(image)))
        .chain(
            markup
                .equations
                .iter()
                .map(|&(anchor, math)| (anchor, ChapterAttachment::MathMl(math))),
        )
        .collect::<Vec<_>>();
    attachments.sort_unstable_by_key(|(anchor, _)| *anchor);
    let mut paragraphs = vec![String::new()];
    let mut packaged = Vec::with_capacity(chapter.images.len());
    let mut offset = 0;
    let mut links = markup.links.iter().peekable();
    let mut notes = markup.footnotes.iter().peekable();
    let mut previous_cr = false;
    for (index, (anchor, attachment)) in attachments.into_iter().enumerate() {
        let (before, after) = chapter
            .text
            .get(offset..anchor)
            .zip(chapter.text.get(anchor..))
            .ok_or_else(|| invalid_input("An EPUB image has an invalid or duplicate anchor."))?;
        let marker = crate::rich_text::IMAGE_MARKER;
        if !after.starts_with(marker) {
            return Err(invalid_input(
                "An EPUB image anchor does not point to an image marker.",
            ));
        }
        append_segment(
            &mut paragraphs,
            before,
            offset,
            &mut links,
            &mut notes,
            markup.formats,
            &mut previous_cr,
        )?;
        previous_cr = false;
        offset = anchor + marker.len_utf8();
        let paragraph = paragraphs.last_mut().expect("initial paragraph");
        let image = match attachment {
            ChapterAttachment::Raster(image) => image,
            ChapterAttachment::MathMl(math) => {
                paragraph.push_str(math);
                continue;
            }
        };
        let (extension, media_type) = validate_image(image.bytes)?;
        let id = format!("image-{number}-{}", index + 1);
        let filename = format!("{id}.{extension}");
        let alt = escape(image.alt)?;
        write!(paragraph, r#"<img src="{filename}" alt="{alt}"/>"#)
            .expect("writing to a String succeeds");
        packaged.push(PackagedImage {
            id,
            filename,
            media_type,
            bytes: image.bytes,
        });
    }
    append_segment(
        &mut paragraphs,
        &chapter.text[offset..],
        offset,
        &mut links,
        &mut notes,
        markup.formats,
        &mut previous_cr,
    )?;
    if notes.next().is_some() {
        return Err(invalid_input("An EPUB footnote has an invalid anchor."));
    }
    let mut script = Vec::new();
    if !markup.script.is_empty() {
        let mut starts = paragraph_starts(chapter.text).enumerate().peekable();
        let mut elements = markup.script.iter().peekable();
        while let Some((index, _)) = starts.next() {
            let end = starts.peek().map_or(usize::MAX, |(_, offset)| *offset);
            let mut element = None;
            while let Some(&(_, kind)) = elements.next_if(|(offset, _)| *offset < end) {
                element = Some(kind);
            }
            if let Some(kind) = element {
                script.push((index, kind));
            }
        }
    }
    let heading_lines = if heading {
        let title = markup.heading_override.unwrap_or_else(|| {
            if markup.heading_small_caps.is_empty() {
                default_if_blank(chapter.title, "Untitled")
            } else {
                chapter.title
            }
        });
        crate::compile::heading_lines(
            title,
            markup.heading_small_caps,
            markup.separate_heading_lines,
        )
        .map(|(line, styles)| {
            let mut html = String::new();
            for (part, small_caps) in crate::compile::heading_runs(line, &styles) {
                if small_caps {
                    html.push_str(r#"<span style="font-variant: small-caps">"#);
                }
                html.push_str(&escape(part)?);
                if small_caps {
                    html.push_str("</span>");
                }
            }
            Ok(html)
        })
        .collect::<io::Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    Ok(ChapterItem {
        title: escape(default_if_blank(chapter.title, "Untitled"))?,
        heading_lines,
        heading,
        preserve_heading_whitespace: markup.preserve_heading_whitespace,
        id: markup.id,
        paragraphs,
        script,
        images: packaged,
        mathml: !markup.equations.is_empty(),
    })
}

pub(crate) fn paragraph_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    let bytes = text.as_bytes();
    std::iter::once(0).chain(
        bytes
            .iter()
            .enumerate()
            .filter_map(|(index, byte)| match byte {
                b'\n' => Some(index + 1),
                b'\r' if bytes.get(index + 1) != Some(&b'\n') => Some(index + 1),
                _ => None,
            }),
    )
}

fn append_segment<'a>(
    paragraphs: &mut Vec<String>,
    text: &str,
    offset: usize,
    links: &mut std::iter::Peekable<impl Iterator<Item = &'a EbookLink>>,
    notes: &mut std::iter::Peekable<std::slice::Iter<'_, EbookFootnote<'_>>>,
    formats: &[FormatSpan],
    previous_cr: &mut bool,
) -> io::Result<()> {
    let mut copied = 0;
    while let Some(link) = links.next_if(|link| link.range.start < offset + text.len()) {
        let segment =
            link.range.start.saturating_sub(offset)..link.range.end.saturating_sub(offset);
        let (before, label) = text
            .get(copied..segment.start)
            .zip(text.get(segment.clone()))
            .ok_or_else(|| invalid_input("An EPUB link has an invalid or overlapping anchor."))?;
        append_annotated(
            paragraphs,
            before,
            offset + copied,
            None,
            notes,
            formats,
            previous_cr,
        )?;
        append_annotated(
            paragraphs,
            label,
            offset + segment.start,
            Some(&escape(&link.href)?),
            notes,
            formats,
            previous_cr,
        )?;
        copied = segment.end;
    }
    append_annotated(
        paragraphs,
        &text[copied..],
        offset + copied,
        None,
        notes,
        formats,
        previous_cr,
    )
}

fn append_annotated(
    paragraphs: &mut Vec<String>,
    text: &str,
    offset: usize,
    href: Option<&str>,
    notes: &mut std::iter::Peekable<std::slice::Iter<'_, EbookFootnote<'_>>>,
    formats: &[FormatSpan],
    previous_cr: &mut bool,
) -> io::Result<()> {
    let mut copied = 0;
    while let Some(note) = notes.next_if(|note| note.offset <= offset + text.len()) {
        let end = note
            .offset
            .checked_sub(offset)
            .ok_or_else(|| invalid_input("An EPUB footnote has an invalid anchor."))?;
        let before = text
            .get(copied..end)
            .ok_or_else(|| invalid_input("An EPUB footnote has an invalid anchor."))?;
        append_text(
            paragraphs,
            before,
            offset + copied,
            href,
            formats,
            previous_cr,
        )?;
        let number = note.number;
        write!(
            paragraphs.last_mut().expect("initial paragraph"),
            r#"<sup><a epub:type="noteref" id="note-ref-{number}" href="notes.xhtml#note-{number}">{number}</a></sup>"#
        ).expect("writing to a String succeeds");
        copied = end;
    }
    append_text(
        paragraphs,
        &text[copied..],
        offset + copied,
        href,
        formats,
        previous_cr,
    )
}

fn append_text(
    paragraphs: &mut Vec<String>,
    text: &str,
    mut offset: usize,
    href: Option<&str>,
    formats: &[FormatSpan],
    previous_cr: &mut bool,
) -> io::Result<()> {
    for part in text.split_inclusive(['\r', '\n']) {
        let start = offset;
        offset += part.len();
        if part == "\n" && *previous_cr {
            *previous_cr = false;
            continue;
        }
        let line = part.strip_suffix(['\r', '\n']).unwrap_or(part);
        let paragraph = paragraphs.last_mut().expect("initial paragraph");
        if !line.is_empty() {
            if let Some(href) = href {
                write!(paragraph, r#"<a href="{href}">"#).unwrap();
            }
            append_emphasis(paragraph, line, start, formats)?;
            if href.is_some() {
                paragraph.push_str("</a>");
            }
        }
        if line.len() < part.len() {
            paragraphs.push(String::new());
        }
        *previous_cr = part.ends_with('\r');
    }
    Ok(())
}

fn append_emphasis(
    paragraph: &mut String,
    text: &str,
    offset: usize,
    formats: &[FormatSpan],
) -> io::Result<()> {
    let end = offset + text.len();
    let first = formats.partition_point(|span| span.range.end <= offset);
    let mut copied = 0;
    for span in &formats[first..] {
        if span.range.start >= end {
            break;
        }
        let format = span.format;
        if !format.bold && !format.italic && !format.small_caps {
            continue;
        }
        let range = span.range.start.max(offset) - offset..span.range.end.min(end) - offset;
        let (before, formatted) = text
            .get(copied..range.start)
            .zip(text.get(range.clone()))
            .ok_or_else(|| invalid_input("An EPUB character format has an invalid range."))?;
        paragraph.push_str(&escape(before)?);
        if format.bold {
            paragraph.push_str("<strong>");
        }
        if format.italic {
            paragraph.push_str("<em>");
        }
        if format.small_caps {
            paragraph.push_str(r#"<span style="font-variant: small-caps">"#);
        }
        paragraph.push_str(&escape(formatted)?);
        if format.small_caps {
            paragraph.push_str("</span>");
        }
        if format.italic {
            paragraph.push_str("</em>");
        }
        if format.bold {
            paragraph.push_str("</strong>");
        }
        copied = range.end;
    }
    paragraph.push_str(&escape(&text[copied..])?);
    Ok(())
}

fn validate_image(bytes: &[u8]) -> io::Result<(&'static str, &'static str)> {
    let (format, _, _) = crate::rich_text::validate_image_data(bytes)?;
    match format {
        image::ImageFormat::Png => Ok(("png", "image/png")),
        image::ImageFormat::Jpeg => Ok(("jpg", "image/jpeg")),
        _ => Err(invalid_input("EPUB images must be PNG or JPEG.")),
    }
}

fn script_class(element: Element) -> &'static str {
    match element {
        Element::Scene => "scene",
        Element::Character => "character",
        Element::Dialogue => "dialogue",
        Element::Parenthetical => "parenthetical",
        Element::Transition => "transition",
        Element::GeneralTextCentered => "centered",
        _ => "action",
    }
}

const SCRIPT_STYLE: &str = "
    p.script { font-family: monospace; margin-top: 0; margin-bottom: 0; }
    p.scene, p.character, p.transition { text-transform: uppercase; }
    p.character { margin-inline-start: 35%; }
    p.dialogue { margin-inline: 17%; }
    p.parenthetical { margin-inline: 25%; }
    p.transition { text-align: right; }
    p.centered { text-align: center; }";

const LEGACY_SCRIPT_STYLE: &str = "
    p.script { font-family: monospace; margin-top: 0; margin-bottom: 0; }
    p.scene, p.character, p.transition { text-transform: uppercase; }
    p.character { margin-left: 35%; }
    p.dialogue { margin-left: 17%; margin-right: 17%; }
    p.parenthetical { margin-left: 25%; margin-right: 25%; }
    p.transition { text-align: right; }
    p.centered { text-align: center; }";

fn screenplay_css(options: &Epub2Options) -> &str {
    default_if_blank(
        &options.screenplay_css,
        Epub2Options::default_screenplay_css(),
    )
}

fn xhtml_header(language: &str, legacy: bool) -> String {
    if legacy {
        format!(
            r#"{XML}
{XHTML_11}
<html xmlns="{XHTML}" xml:lang="{language}">"#
        )
    } else {
        format!(
            r#"{XML}
<html xmlns="{XHTML}" xmlns:epub="{EPUB}" lang="{language}" xml:lang="{language}">"#
        )
    }
}

fn body_type(kind: &str, legacy: bool) -> String {
    if legacy {
        String::new()
    } else {
        format!(r#" epub:type="{kind}""#)
    }
}

impl<'a> Chapter<'a> {
    fn title(&self) -> &str {
        &self.items[0].1.title
    }

    fn images(&self) -> impl Iterator<Item = &PackagedImage<'a>> {
        self.items.iter().flat_map(|(_, item)| &item.images)
    }

    fn xhtml(&self, language: &str, options: Option<&Epub2Options>) -> String {
        let legacy = options.is_some();
        let section = if legacy { "div" } else { "section" };
        let mut paragraphs = String::new();
        for (index, (separator, item)) in self.items.iter().enumerate() {
            for line in separator {
                writeln!(paragraphs, "<p>{line}</p>").unwrap();
            }
            if index > 0 {
                writeln!(paragraphs, "<{section}{}>", anchor_attribute(item.id)).unwrap();
            }
            if item.heading {
                let level = if index == 0 { 1 } else { 2 };
                let style = if item.preserve_heading_whitespace {
                    r#" style="white-space: pre-wrap""#
                } else {
                    ""
                };
                for line in &item.heading_lines {
                    writeln!(paragraphs, "    <h{level}{style}>{line}</h{level}>").unwrap();
                }
            }
            let mut script = item.script.iter().peekable();
            for (index, paragraph) in item.paragraphs.iter().enumerate() {
                let paragraph = if legacy {
                    std::borrow::Cow::Owned(paragraph.replace(r#" epub:type="noteref""#, ""))
                } else {
                    std::borrow::Cow::Borrowed(paragraph.as_str())
                };
                if let Some((_, element)) = script.next_if(|(row, _)| *row == index) {
                    let class = script_class(*element);
                    writeln!(paragraphs, r#"<p class="script {class}">{paragraph}</p>"#).unwrap();
                } else {
                    writeln!(paragraphs, "<p>{paragraph}</p>").unwrap();
                }
            }
            if index > 0 {
                writeln!(paragraphs, "</{section}>").unwrap();
            }
        }
        let styles = if let Some(options) = options {
            let mut styles =
                String::from(r#"<link rel="stylesheet" type="text/css" href="style.css"/>"#);
            if options.adobe_page_template {
                styles.push_str(r#"<link rel="stylesheet" type="application/vnd.adobe-page-template+xml" href="page-template.xpgt"/>"#);
            }
            if options.screenplay_style {
                styles
                    .push_str(r#"<link rel="stylesheet" type="text/css" href="screenplay.css"/>"#);
            }
            styles
        } else {
            let script_style = if self.items.iter().any(|(_, item)| !item.script.is_empty()) {
                SCRIPT_STYLE
            } else {
                ""
            };
            format!(
                "<style>p {{ white-space: pre-wrap; }} p:empty {{ min-height: 1em; }} img {{ max-width: 100%; height: auto; }}{script_style}</style>"
            )
        };
        let header = xhtml_header(language, legacy);
        let body_type = body_type("bodymatter", legacy);
        let title = self.title();
        let anchor = anchor_attribute(self.items[0].1.id);
        format!(
            r#"{header}
  <head>
    <title>{title}</title>
    {styles}
  </head>
  <body{body_type}{anchor}>
{paragraphs}  </body>
</html>
"#
        )
    }
}

fn anchor_attribute(id: Option<uuid::Uuid>) -> String {
    id.map_or_else(String::new, |id| format!(r#" id="{}""#, item_anchor(id)))
}

fn prepare_cover<'a>(cover: &EbookCover<'a>) -> io::Result<PreparedCover<'a>> {
    let (_, media_type) = validate_image(cover.bytes)?;
    Ok(PreparedCover {
        image: PackagedImage {
            id: "cover-image".into(),
            filename: cover_filename(media_type).into(),
            media_type,
            bytes: cover.bytes,
        },
        title: cover
            .page_title
            .map(|title| escape(default_if_blank(title, "Cover")))
            .transpose()?,
    })
}

fn cover_filename(media_type: &str) -> &'static str {
    if media_type == "image/png" {
        "cover.png"
    } else {
        "cover.jpg"
    }
}

fn append_metadata(output: &mut String, tag: &str, value: &str) -> io::Result<()> {
    writeln!(output, "    <dc:{tag}>{}</dc:{tag}>", escape(value)?)
        .expect("writing to a String succeeds");
    Ok(())
}

fn chapter_filename(index: usize) -> String {
    format!("chapter-{}.xhtml", index + 1)
}

#[allow(clippy::too_many_arguments)]
fn package(
    title: &str,
    language: &str,
    identifier: &str,
    publication_fields: &str,
    modified: &str,
    chapters: &[Chapter<'_>],
    contents_after: Option<usize>,
    cover: Option<&PreparedCover<'_>>,
    has_notes: bool,
    options: Option<&Epub2Options>,
) -> String {
    let legacy = options.is_some();
    let mut guide = String::new();
    let mut manifest = String::new();
    let mut spine = String::new();
    let mut cover_metadata = "";
    if let Some(options) = options {
        let mut references = String::new();
        if cover.is_some_and(|cover| cover.title.is_some()) {
            writeln!(
                references,
                r#"    <reference type="cover" title="Cover" href="cover.xhtml"/>"#
            )
            .unwrap();
        }
        if contents_after.is_some() {
            writeln!(
                references,
                r#"    <reference type="toc" title="Contents" href="contents.xhtml#toc"/>"#
            )
            .unwrap();
        }
        writeln!(
            references,
            r#"    <reference type="text" title="Start of content" href="chapter-1.xhtml"/>"#
        )
        .unwrap();
        guide = format!("  <guide>\n{references}  </guide>\n");
        manifest.push_str("    <item id=\"style\" href=\"style.css\" media-type=\"text/css\"/>\n");
        if options.adobe_page_template {
            manifest.push_str("    <item id=\"page-template\" href=\"page-template.xpgt\" media-type=\"application/vnd.adobe-page-template+xml\" fallback=\"style\"/>\n");
        }
        if options.screenplay_style {
            manifest.push_str(
                "    <item id=\"screenplay\" href=\"screenplay.css\" media-type=\"text/css\"/>\n",
            );
        }
    }
    let version = if legacy { "2.0" } else { "3.0" };
    let modified = if legacy {
        String::new()
    } else {
        format!("    <meta property=\"dcterms:modified\">{modified}</meta>\n")
    };
    let contents_manifest = if legacy && contents_after.is_none() {
        String::new()
    } else {
        let properties = if legacy { "" } else { r#" properties="nav""# };
        format!(
            "    <item id=\"contents\" href=\"contents.xhtml\" media-type=\"application/xhtml+xml\"{properties}/>\n"
        )
    };
    let ncx_fallback = if legacy {
        ""
    } else {
        r#" fallback="contents""#
    };
    if let Some(cover) = cover {
        cover_metadata = "    <meta name=\"cover\" content=\"cover-image\"/>\n";
        let properties = if legacy {
            ""
        } else {
            r#" properties="cover-image""#
        };
        writeln!(
            manifest,
            r#"    <item id="cover-image" href="{}" media-type="{}"{properties}/>"#,
            cover.image.filename, cover.image.media_type
        )
        .unwrap();
        if cover.title.is_some() {
            manifest.push_str("    <item id=\"cover\" href=\"cover.xhtml\" media-type=\"application/xhtml+xml\"/>\n");
            spine.push_str("    <itemref idref=\"cover\"/>\n");
        }
    }
    let contents_item = "    <itemref idref=\"contents\"/>\n";
    for (index, chapter) in chapters.iter().enumerate() {
        if contents_after == Some(index) {
            spine.push_str(contents_item);
        }
        let number = index + 1;
        let filename = chapter_filename(index);
        let properties = if chapter.items.iter().any(|(_, item)| item.mathml) {
            r#" properties="mathml""#
        } else {
            ""
        };
        writeln!(
            manifest,
            r#"    <item id="chapter-{number}" href="{filename}" media-type="application/xhtml+xml"{properties}/>"#
        ).expect("writing to a String succeeds");
        for image in chapter.images() {
            writeln!(
                manifest,
                r#"    <item id="{}" href="{}" media-type="{}"/>"#,
                image.id, image.filename, image.media_type
            )
            .expect("writing to a String succeeds");
        }
        writeln!(spine, r#"    <itemref idref="chapter-{number}"/>"#)
            .expect("writing to a String succeeds");
    }
    if contents_after == Some(chapters.len()) {
        spine.push_str(contents_item);
    }
    if has_notes {
        manifest.push_str(
            "    <item id=\"notes\" href=\"notes.xhtml\" media-type=\"application/xhtml+xml\"/>\n",
        );
        spine.push_str("    <itemref idref=\"notes\"/>\n");
    }
    format!(
        r#"{XML}
<package xmlns="http://www.idpf.org/2007/opf" version="{version}" unique-identifier="book-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="book-id">{identifier}</dc:identifier>
    <dc:title>{title}</dc:title>
    <dc:language>{language}</dc:language>
{publication_fields}{modified}{cover_metadata}  </metadata>
  <manifest>
{contents_manifest}    <item id="ncx" href="navigation.ncx" media-type="application/x-dtbncx+xml"{ncx_fallback}/>
{manifest}  </manifest>
  <spine toc="ncx">
{spine}  </spine>
{guide}</package>
"#
    )
}

struct Navigation<'a, 'image> {
    chapters: &'a [Chapter<'image>],
    children: Vec<Vec<usize>>,
    depth: usize,
}

impl<'a, 'image> Navigation<'a, 'image> {
    fn new(chapters: &'a [Chapter<'image>], flat: bool) -> Self {
        let root = chapters.len();
        let mut children = vec![Vec::new(); root + 1];
        let mut levels = Vec::with_capacity(root);
        for (index, chapter) in chapters.iter().enumerate() {
            let parent = chapter.parent.filter(|&parent| !flat && parent < index);
            children[parent.unwrap_or(root)].push(index);
            levels.push(parent.map_or(1, |parent| levels[parent] + 1));
        }
        let depth = levels.into_iter().max().unwrap_or(1);
        Self {
            chapters,
            children,
            depth,
        }
    }

    fn html_links(&self, parent: usize, bold_entries: bool, output: &mut String) {
        for &index in &self.children[parent] {
            let chapter = &self.chapters[index];
            let filename = chapter_filename(index);
            let class = if bold_entries && chapter.parent.is_none() {
                r#" class="top-level""#
            } else {
                ""
            };
            writeln!(
                output,
                r#"        <li><a{class} href="{filename}">{}</a>"#,
                chapter.title()
            )
            .unwrap();
            if !self.children[index].is_empty() {
                output.push_str("          <ol>\n");
                self.html_links(index, bold_entries, output);
                output.push_str("          </ol>\n");
            }
            output.push_str("        </li>\n");
        }
    }

    fn legacy_points(&self, parent: usize, output: &mut String, play_order: &mut usize) {
        for &index in &self.children[parent] {
            write_navpoint(
                output,
                &format!("chapter-{}", index + 1),
                &chapter_filename(index),
                self.chapters[index].title(),
                *play_order,
            );
            *play_order += 1;
            self.legacy_points(index, output, play_order);
            output.push_str("    </navPoint>\n");
        }
    }
}

fn contents(
    title: &str,
    language: &str,
    navigation: &Navigation<'_, '_>,
    presentation: &EbookPresentation<'_>,
    cover_title: Option<&str>,
    has_notes: bool,
) -> io::Result<String> {
    let options = &presentation.contents;
    let authored = presentation.authored_contents.as_ref();
    let legacy = presentation.epub2.is_some();
    let mut links = String::new();
    if let Some(cover_title) = cover_title {
        writeln!(
            links,
            r#"        <li><a class="top-level" href="cover.xhtml">{cover_title}</a></li>"#
        )
        .unwrap();
    }
    navigation.html_links(navigation.chapters.len(), options.bold_entries, &mut links);
    if has_notes {
        links.push_str("        <li><a class=\"top-level\" href=\"notes.xhtml\">Notes</a></li>\n");
    }
    let first = chapter_filename(0);
    let style = match (
        options.visible && options.centered,
        options.visible && options.bold_entries,
    ) {
        (true, true) => {
            "<style>#toc { text-align: center; } #toc .top-level { font-weight: bold; }</style>"
        }
        (true, false) => "<style>#toc { text-align: center; }</style>",
        (false, true) => "<style>#toc .top-level { font-weight: bold; }</style>",
        (false, false) => "",
    };
    let header = xhtml_header(language, legacy);
    if legacy {
        let page = if let Some(authored) = authored {
            authored_contents_html(authored, "div")?
        } else {
            format!("<div id=\"toc\"><h1>{title}</h1>\n<ol>\n{links}</ol>\n</div>")
        };
        let style = style.replace("<style>", r#"<style type="text/css">"#);
        return Ok(format!(
            r#"{header}
  <head><title>{title}</title>{style}</head>
  <body>{page}</body>
</html>
"#
        ));
    }
    let mut landmarks = String::new();
    if !options.omit_landmarks {
        landmarks.push_str("    <nav epub:type=\"landmarks\" hidden=\"hidden\">\n      <h2>Landmarks</h2>\n      <ol>\n");
        if let Some(cover_title) = cover_title {
            writeln!(
                landmarks,
                r#"        <li><a epub:type="cover" href="cover.xhtml">{cover_title}</a></li>"#
            )
            .unwrap();
        }
        if options.visible {
            writeln!(
                landmarks,
                r#"        <li><a epub:type="toc" href="contents.xhtml#toc">{title}</a></li>"#
            )
            .unwrap();
        }
        writeln!(
            landmarks,
            r#"        <li><a epub:type="bodymatter" href="{first}">Start of content</a></li>"#
        )
        .unwrap();
        landmarks.push_str("      </ol>\n    </nav>\n");
    }
    let (reader_attributes, authored_page) = if let Some(authored) = authored {
        (
            r#" id="reader-toc" hidden="hidden""#,
            authored_contents_html(authored, "section")?,
        )
    } else {
        (r#" id="toc""#, String::new())
    };
    Ok(format!(
        r#"{XML}
<html xmlns="{XHTML}" xmlns:epub="{EPUB}" lang="{language}" xml:lang="{language}">
  <head><title>{title}</title>{style}</head>
  <body>
{authored_page}    <nav epub:type="toc"{reader_attributes}>
      <h1>{title}</h1>
      <ol>
{links}      </ol>
    </nav>
{landmarks}  </body>
</html>
"#
    ))
}

fn authored_contents_html(
    contents: &EbookAuthoredContents<'_>,
    section: &str,
) -> io::Result<String> {
    let root = contents.entries.len();
    let mut children = vec![Vec::new(); root + 1];
    for (index, entry) in contents.entries.iter().enumerate() {
        children[entry.parent.unwrap_or(root)].push(index);
    }
    fn list(
        output: &mut String,
        contents: &EbookAuthoredContents<'_>,
        children: &[Vec<usize>],
        parent: usize,
    ) -> io::Result<()> {
        output.push_str("<ol>\n");
        for &index in &children[parent] {
            let entry = &contents.entries[index];
            let class = if entry.parent.is_none() {
                r#" class="top-level""#
            } else {
                ""
            };
            writeln!(
                output,
                r#"<li><a{class} href="{}">{}</a>"#,
                escape(&entry.href)?,
                escape(entry.label)?
            )
            .unwrap();
            if !children[index].is_empty() {
                list(output, contents, children, index)?;
            }
            output.push_str("</li>\n");
        }
        output.push_str("</ol>\n");
        Ok(())
    }

    let mut output = format!(
        "<{section} id=\"toc\"><h1>{}</h1>\n",
        escape(contents.heading)?
    );
    list(&mut output, contents, &children, root)?;
    writeln!(output, "</{section}>").unwrap();
    Ok(output)
}

fn legacy_navigation(
    title: &str,
    language: &str,
    identifier: &str,
    navigation: &Navigation<'_, '_>,
    contents_title: Option<&str>,
    cover_title: Option<&str>,
    has_notes: bool,
) -> String {
    let mut points = String::new();
    let pages = cover_title
        .map(|title| ("cover", "cover.xhtml", title))
        .into_iter()
        .chain(contents_title.map(|title| ("contents", "contents.xhtml#toc", title)));
    let mut play_order = 1;
    for (id, path, title) in pages {
        write_navpoint(&mut points, id, path, title, play_order);
        points.push_str("    </navPoint>\n");
        play_order += 1;
    }
    navigation.legacy_points(navigation.chapters.len(), &mut points, &mut play_order);
    if has_notes {
        write_navpoint(&mut points, "notes", "notes.xhtml", "Notes", play_order);
        points.push_str("    </navPoint>\n");
    }
    let depth = navigation.depth;
    format!(
        r#"{XML}
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1" xml:lang="{language}">
  <head>
    <meta name="dtb:uid" content="{identifier}"/>
    <meta name="dtb:depth" content="{depth}"/>
    <meta name="dtb:totalPageCount" content="0"/>
    <meta name="dtb:maxPageNumber" content="0"/>
  </head>
  <docTitle><text>{title}</text></docTitle>
  <navMap>
{points}  </navMap>
</ncx>
"#
    )
}

fn write_navpoint(points: &mut String, id: &str, path: &str, title: &str, order: usize) {
    writeln!(
        points,
        r#"    <navPoint id="{id}" playOrder="{order}">
      <navLabel><text>{title}</text></navLabel>
      <content src="{path}"/>"#
    )
    .unwrap();
}

fn endnotes(
    language: &str,
    notes: &[(usize, &EbookFootnote<'_>)],
    legacy: bool,
) -> io::Result<String> {
    let header = xhtml_header(language, legacy);
    let body_type = body_type("backmatter", legacy);
    let (element, note_type) = if legacy {
        ("div", "")
    } else {
        ("aside", r#" epub:type="endnote""#)
    };
    let mut entries = String::new();
    for (chapter, note) in notes {
        let filename = chapter_filename(*chapter);
        let number = note.number;
        let body = escape(note.body)?;
        let label = if legacy {
            String::new()
        } else {
            format!(r#" aria-label="Return to reference {number}""#)
        };
        writeln!(
            entries,
            r#"    <{element}{note_type} id="note-{number}"><p><a href="{filename}#note-ref-{number}"{label}>{number}</a> {body}</p></{element}>"#
        ).expect("writing to a String succeeds");
    }
    Ok(format!(
        r#"{header}
  <head><title>Notes</title><style type="text/css">p {{ white-space: pre-wrap; }}</style></head>
  <body{body_type}>
    <h1>Notes</h1>
{entries}  </body>
</html>
"#
    ))
}

fn default_if_blank<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.trim().is_empty() {
        fallback
    } else {
        value
    }
}

fn invalid_input(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn escape(text: &str) -> io::Result<String> {
    let mut result = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&apos;"),
            '\r' => result.push_str("&#13;"),
            '\n'
            | '\t'
            | '\u{20}'..='\u{d7ff}'
            | '\u{e000}'..='\u{fffd}'
            | '\u{10000}'..='\u{10ffff}' => {
                result.push(character);
            }
            _ => {
                return Err(invalid_input(
                    "The EPUB contains a character that XML cannot represent.",
                ));
            }
        }
    }
    Ok(result)
}

fn zip(directory: &Path, arguments: &[&str]) -> io::Result<()> {
    let output = Command::new("/usr/bin/zip")
        .current_dir(directory)
        .env_remove("ZIPOPT")
        .args(arguments)
        .output()?;
    checked_output("/usr/bin/zip", output).map(|_| ())
}

fn checked_output(program: &str, output: Output) -> io::Result<Vec<u8>> {
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(io::Error::other(format!(
            "{program} exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim(),
        )))
    }
}

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn create(path: PathBuf) -> io::Result<Self> {
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::io::Write;
    use std::process::Stdio;

    fn fixture() -> io::Result<TempDirectory> {
        TempDirectory::create(
            std::env::temp_dir().join(format!("scribbler-epub-test-{}", uuid::Uuid::new_v4())),
        )
    }

    fn archive_output(archive: &Path, mode: &str, entry: Option<&str>) -> io::Result<Vec<u8>> {
        let mut command = Command::new("/usr/bin/unzip");
        command.env_remove("UNZIP").env_remove("UNZIPOPT");
        command.arg(mode).arg(archive);
        if let Some(entry) = entry {
            command.arg(entry);
        }
        checked_output("/usr/bin/unzip", command.output()?)
    }

    fn xpath(document: &[u8], expression: &str) -> io::Result<String> {
        let mut command = Command::new("/usr/bin/xmllint")
            .args(["--nonet", "--xpath", expression, "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        command
            .stdin
            .take()
            .expect("piped stdin")
            .write_all(document)?;
        let output = checked_output("/usr/bin/xmllint", command.wait_with_output()?)?;
        let result = String::from_utf8(output).map_err(io::Error::other)?;
        Ok(result.strip_suffix('\n').unwrap_or(&result).to_owned())
    }

    fn check_publication(
        archive: &Path,
        title: &str,
        language: &str,
        chapters: &[EbookChapter<'_>],
    ) -> io::Result<()> {
        archive_output(archive, "-tq", None)?;
        let bytes = fs::read(archive)?;
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        assert_eq!(&bytes[8..10], &[0, 0], "stored mimetype");
        assert_eq!(
            &bytes[26..30],
            &[8, 0, 0, 0],
            "mimetype filename length and zero extra field"
        );
        assert_eq!(&bytes[30..58], b"mimetypeapplication/epub+zip");

        let container = archive_output(archive, "-p", Some("META-INF/container.xml"))?;
        let package_path = xpath(
            &container,
            "string(//*[local-name()='rootfile']/@full-path)",
        )?;
        let package = archive_output(archive, "-p", Some(&package_path))?;
        assert_eq!(xpath(&package, "string(//*[local-name()='title'])")?, title);
        assert_eq!(
            xpath(&package, "string(//*[local-name()='language'])")?,
            language
        );
        assert_eq!(xpath(&package, "string(/*/@unique-identifier)")?, "book-id");
        assert_eq!(
            xpath(&package, "string(//*[local-name()='identifier']/@id)")?,
            "book-id"
        );
        let identifier = xpath(&package, "string(//*[local-name()='identifier'])")?;
        assert!(identifier.starts_with("urn:uuid:"));
        assert_eq!(
            xpath(&package, "string((//*[local-name()='itemref'])[1]/@idref)")?,
            "contents"
        );

        let contents = archive_output(archive, "-p", Some("EPUB/contents.xhtml"))?;
        let toc = "//*[local-name()='nav'][@*[local-name()='type']='toc']//*[local-name()='a']";
        assert_eq!(
            xpath(&contents, &format!("count({toc})"))?,
            chapters.len().to_string()
        );
        assert_eq!(
            xpath(
                &contents,
                "string(//*[local-name()='nav'][@*[local-name()='type']='landmarks']//*[local-name()='a'][@*[local-name()='type']='toc']/@href)"
            )?,
            "contents.xhtml#toc"
        );
        assert_eq!(
            xpath(
                &contents,
                "string(//*[local-name()='nav'][@*[local-name()='type']='landmarks']//*[local-name()='a'][@*[local-name()='type']='bodymatter']/@href)"
            )?,
            "chapter-1.xhtml"
        );

        let ncx = archive_output(archive, "-p", Some("EPUB/navigation.ncx"))?;
        assert_eq!(
            xpath(
                &ncx,
                "string(//*[local-name()='meta'][@name='dtb:uid']/@content)"
            )?,
            identifier
        );
        assert_eq!(
            xpath(&ncx, "count(//*[local-name()='navPoint'])")?,
            (chapters.len() + 1).to_string()
        );
        assert_eq!(
            xpath(&ncx, "string((//*[local-name()='content'])[1]/@src)")?,
            "contents.xhtml#toc"
        );
        assert_eq!(
            xpath(
                &package,
                "string(//*[local-name()='item'][@id='ncx']/@fallback)"
            )?,
            "contents"
        );
        for (index, chapter) in chapters.iter().enumerate() {
            let number = index + 1;
            let spine_index = number + 1;
            let path = format!("chapter-{number}.xhtml");
            assert_eq!(
                xpath(
                    &package,
                    &format!("string((//*[local-name()='itemref'])[{spine_index}]/@idref)")
                )?,
                format!("chapter-{number}")
            );
            assert_eq!(
                xpath(&contents, &format!("string(({toc})[{number}])"))?,
                chapter.title
            );
            assert_eq!(
                xpath(&contents, &format!("string(({toc})[{number}]/@href)"))?,
                path
            );
            assert_eq!(
                xpath(
                    &ncx,
                    &format!("string((//*[local-name()='content'])[{spine_index}]/@src)")
                )?,
                path
            );
            let body = archive_output(archive, "-p", Some(&format!("EPUB/{path}")))?;
            let normalized = chapter.text.replace("\r\n", "\n");
            let paragraphs = normalized.split('\n').collect::<Vec<_>>();
            assert_eq!(
                xpath(&body, "count(//*[local-name()='p'])")?,
                paragraphs.len().to_string()
            );
            for (index, paragraph) in paragraphs.iter().enumerate() {
                assert_eq!(
                    xpath(
                        &body,
                        &format!("string((//*[local-name()='p'])[{}])", index + 1)
                    )?,
                    *paragraph
                );
            }
        }
        Ok(())
    }

    #[test]
    fn single_chapter_epub_has_visible_contents_and_stored_mimetype() -> io::Result<()> {
        let directory = fixture()?;
        let destination = directory.0.join("one.epub");
        let chapters = [EbookChapter {
            title: "Chapter One",
            text: "Alpha beta.",
        }];
        write_epub(&chapters, "Fixture", "en", &destination)?;
        check_publication(&destination, "Fixture", "en", &chapters)?;
        assert_eq!(fs::read_dir(&directory.0)?.count(), 1);
        Ok(())
    }

    #[test]
    fn selected_chapters_keep_order_and_literal_xml_characters() -> io::Result<()> {
        let directory = fixture()?;
        let destination = directory.0.join("selection.epub");
        let all = [
            EbookChapter {
                title: "Later <section>",
                text: "  <angle> & \"quote\" & 'apostrophe' ]]> 😀  \r\n\r\nNext paragraph.",
            },
            EbookChapter {
                title: "Excluded",
                text: "Excluded text",
            },
            EbookChapter {
                title: "First & foremost",
                text: "Accents à and decomposed e\u{301}.",
            },
        ];
        let chapters = [all[2], all[0]];
        write_epub_with_author(
            &chapters,
            "Fixture <&>",
            "en-GB",
            "Ada & Eve;  B. Writer ",
            &destination,
        )?;
        let opf = archive_output(&destination, "-p", Some("EPUB/package.opf"))?;
        assert_eq!(
            xpath(&opf, "string((//*[local-name()='creator'])[1])")?,
            "Ada & Eve"
        );
        assert_eq!(
            xpath(&opf, "string((//*[local-name()='creator'])[2])")?,
            "B. Writer"
        );
        check_publication(&destination, "Fixture <&>", "en-GB", &chapters)?;
        let listing = archive_output(&destination, "-Z1", None)?;
        assert!(!String::from_utf8_lossy(&listing).contains("chapter-3.xhtml"));
        Ok(())
    }

    fn encoded_fixture(format: image::ImageFormat) -> image::ImageResult<Vec<u8>> {
        let mut buffer = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 1).write_to(&mut buffer, format)?;
        Ok(buffer.into_inner())
    }

    #[test]
    fn inline_images_round_trip_in_manifest_and_preserve_paragraphs() -> io::Result<()> {
        let directory = fixture()?;
        let destination = directory.0.join("illustrated.epub");
        let png = encoded_fixture(image::ImageFormat::Png).map_err(io::Error::other)?;
        let jpeg = encoded_fixture(image::ImageFormat::Jpeg).map_err(io::Error::other)?;
        assert_eq!(
            crate::rich_text::validate_image_data(&png)?,
            (image::ImageFormat::Png, 2, 1)
        );
        assert_eq!(
            crate::rich_text::validate_image_data(&jpeg)?,
            (image::ImageFormat::Jpeg, 2, 1)
        );
        let text = "😀 &\u{fffc} <text>\r\nnext \u{fffc} row";
        let images = [
            EbookImage {
                anchor: text.rfind(crate::rich_text::IMAGE_MARKER).unwrap(),
                alt: "Second",
                bytes: &jpeg,
            },
            EbookImage {
                anchor: text.find(crate::rich_text::IMAGE_MARKER).unwrap(),
                alt: r#"Lake & "shore""#,
                bytes: &png,
            },
        ];
        let chapters = [EbookIllustratedChapter {
            title: "Pictures",
            text,
            images: &images,
        }];
        write_epub_with_images(&chapters, "Fixture", "en", "", &destination)?;
        archive_output(&destination, "-tq", None)?;

        let xhtml = archive_output(&destination, "-p", Some("EPUB/chapter-1.xhtml"))?;
        let package = archive_output(&destination, "-p", Some("EPUB/package.opf"))?;
        assert_eq!(xpath(&xhtml, "count(//*[local-name()='img'])")?, "2");
        assert_eq!(
            xpath(&xhtml, "string((//*[local-name()='p'])[1])")?,
            "😀 & <text>"
        );
        assert_eq!(
            xpath(&xhtml, "string((//*[local-name()='p'])[2])")?,
            "next  row"
        );
        assert!(!String::from_utf8_lossy(&xhtml).contains(crate::rich_text::IMAGE_MARKER));
        for (index, (bytes, media_type, alt)) in [
            (&png, "image/png", r#"Lake & "shore""#),
            (&jpeg, "image/jpeg", "Second"),
        ]
        .into_iter()
        .enumerate()
        {
            let node = format!("(//*[local-name()='img'])[{}]", index + 1);
            let href = xpath(&xhtml, &format!("string({node}/@src)"))?;
            assert_eq!(xpath(&xhtml, &format!("string({node}/@alt)"))?, alt);
            assert_eq!(
                xpath(
                    &package,
                    &format!("string(//*[local-name()='item'][@href='{href}']/@media-type)")
                )?,
                media_type
            );
            assert_eq!(
                &archive_output(&destination, "-p", Some(&format!("EPUB/{href}")))?,
                bytes
            );
        }
        Ok(())
    }

    #[test]
    fn invalid_image_preserves_existing_epub() -> io::Result<()> {
        let directory = fixture()?;
        let destination = directory.0.join("existing.epub");
        fs::write(&destination, b"original")?;
        let bytes = encoded_fixture(image::ImageFormat::Png).map_err(io::Error::other)?;
        let text = "😀\u{fffc}";
        let anchor = "😀".len();
        for images in [
            vec![EbookImage {
                anchor: 1,
                alt: "Invalid UTF-8 offset",
                bytes: &bytes,
            }],
            vec![EbookImage {
                anchor: 0,
                alt: "No marker",
                bytes: &bytes,
            }],
            vec![EbookImage {
                anchor,
                alt: "Broken PNG",
                bytes: &bytes[..8],
            }],
            vec![
                EbookImage {
                    anchor,
                    alt: "Duplicate",
                    bytes: &bytes
                };
                2
            ],
        ] {
            let chapter = EbookIllustratedChapter {
                title: "Pictures",
                text,
                images: &images,
            };
            assert!(write_epub_with_images(&[chapter], "Fixture", "en", "", &destination).is_err());
            assert_eq!(fs::read(&destination)?, b"original");
        }
        assert_eq!(fs::read_dir(&directory.0)?.count(), 1);
        Ok(())
    }

    #[test]
    fn failed_export_preserves_destination_and_cleans_staging() -> io::Result<()> {
        let directory = fixture()?;
        let destination = directory.0.join("occupied.epub");
        fs::create_dir(&destination)?;
        let contents = destination.join("keep");
        fs::write(&contents, "sentinel")?;
        let chapters = [EbookChapter {
            title: "Chapter One",
            text: "Alpha beta.",
        }];
        assert!(write_epub(&chapters, "Fixture", "en", &destination).is_err());
        assert_eq!(fs::read(&contents)?, b"sentinel");
        assert_eq!(fs::read_dir(&directory.0)?.count(), 1);
        Ok(())
    }
}
