use super::{
    AuthorInfo, CompileFormat, CompilePreset, CompileSection, CompileSettings, RenderInput,
    converter,
    multimarkdown_html::{Images, convert, prepare_source, publish_document},
};
use crate::project::Project;
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

const MEDIA_TYPE: &str = "application/vnd.oasis.opendocument.text";
const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const LINK: &str = "http://www.w3.org/1999/xlink";
const MANIFEST: &str = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0";

pub struct MultiMarkdownOpenDocument {
    format: CompileFormat,
    source: String,
    images: Images,
    index: Option<IndexMarks>,
}

impl CompileSettings {
    pub fn prepare_multimarkdown_opendocument<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
    ) -> io::Result<MultiMarkdownOpenDocument> {
        if !self.format.is_multimarkdown_opendocument() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select a MultiMarkdown OpenDocument destination.",
            ));
        }
        let mut renderer =
            self.renderer_with_author_defaults(project, title_fallback, author_defaults);
        if self.preset() == CompilePreset::MmdOpenOfficeDocument {
            renderer.odt_index = Some(IndexMarks::new(project));
        }
        let (source, images) = prepare_source(&mut renderer, &items.collect::<Vec<_>>())?;
        Ok(MultiMarkdownOpenDocument {
            format: self.format,
            source,
            images,
            index: renderer.odt_index.take(),
        })
    }
}

impl MultiMarkdownOpenDocument {
    pub fn folder_destination(&self, path: &Path) -> Option<PathBuf> {
        (self.format == CompileFormat::MultiMarkdownFodt && !self.images.is_empty())
            .then(|| path.with_extension(""))
    }

    pub fn publish(
        &self,
        path: &Path,
        preserve_folder_files: Option<bool>,
    ) -> io::Result<(PathBuf, Option<String>)> {
        self.publish_with_converter(
            converter::discover("multimarkdown").as_deref(),
            path,
            preserve_folder_files,
        )
    }

    fn publish_with_converter(
        &self,
        executable: Option<&Path>,
        path: &Path,
        preserve_folder_files: Option<bool>,
    ) -> io::Result<(PathBuf, Option<String>)> {
        let executable = executable.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Install MultiMarkdown with OpenDocument support and make it available on PATH.",
            )
        })?;
        let (output, warnings) = convert(
            executable,
            &self.source,
            self.format.extension(),
            false,
            &self.images,
        )?;
        let flat = self.format == CompileFormat::MultiMarkdownFodt;
        let document = if flat {
            self.validate_flat(&output)
        } else {
            self.validate_package(output)
        }
        .map_err(|error| {
            let diagnostics = warnings
                .as_deref()
                .map_or(String::new(), |note| format!(" ({note})"));
            io::Error::new(
                error.kind(),
                format!("Invalid MultiMarkdown OpenDocument output: {error}{diagnostics}"),
            )
        })?;
        publish_document(
            path,
            self.folder_destination(path),
            preserve_folder_files,
            &document,
            if flat { &self.images } else { &[] },
        )
        .map(|path| (path, warnings))
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not publish OpenDocument: {error}"),
            )
        })
    }

    fn validate_flat(&self, output: &[u8]) -> io::Result<Vec<u8>> {
        let document = document_xml(output)?;
        let root = document.root_element();
        if !root.has_tag_name((OFFICE, "document"))
            || root.attribute((OFFICE, "mimetype")) != Some(MEDIA_TYPE)
        {
            return Err(io::Error::other("Expected a Flat XML text document."));
        }
        let references = image_references(&document).collect::<BTreeSet<_>>();
        if self
            .images
            .iter()
            .any(|(file, _)| !references.contains(file.as_str()))
        {
            return Err(io::Error::other(
                "The Flat XML document is missing a generated image reference.",
            ));
        }
        Ok(self.content_with_index(&document)?.into_bytes())
    }

    fn validate_package(&self, output: Vec<u8>) -> io::Result<Vec<u8>> {
        let staging = converter::Staging::create(&std::env::temp_dir(), "opendocument")?;
        let archive = staging.0.join("document.odt");
        fs::write(&archive, &output)?;
        if package_member(&archive, "mimetype")? != MEDIA_TYPE.as_bytes() {
            return Err(io::Error::other("Expected an OpenDocument Text package."));
        }
        let manifest = package_member(&archive, "META-INF/manifest.xml")?;
        let manifest = parse_xml(&manifest)?;
        let manifest_root = manifest.root_element();
        if !manifest_root.has_tag_name((MANIFEST, "manifest"))
            || !manifest_root.children().any(|child| {
                child.has_tag_name((MANIFEST, "file-entry"))
                    && child.attribute((MANIFEST, "full-path")) == Some("/")
                    && child.attribute((MANIFEST, "media-type")) == Some(MEDIA_TYPE)
            })
        {
            return Err(io::Error::other(
                "The package manifest does not declare OpenDocument Text.",
            ));
        }
        let content = package_member(&archive, "content.xml")?;
        let document = document_xml(&content)?;
        if !document
            .root_element()
            .has_tag_name((OFFICE, "document-content"))
        {
            return Err(io::Error::other(
                "The OpenDocument package is missing its document content.",
            ));
        }
        let mut embedded_images = 0;
        for href in image_references(&document) {
            if !href.starts_with("Pictures/") {
                continue;
            }
            if !href
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"/.-_".contains(&byte))
                || !manifest_root.children().any(|child| {
                    child.has_tag_name((MANIFEST, "file-entry"))
                        && child.attribute((MANIFEST, "full-path")) == Some(href)
                        && child
                            .attribute((MANIFEST, "media-type"))
                            .is_some_and(|media| media.starts_with("image/"))
                })
                || package_member(&archive, href)?.is_empty()
            {
                return Err(io::Error::other(
                    "The OpenDocument package is missing an embedded image.",
                ));
            }
            embedded_images += 1;
        }
        if embedded_images < self.images.len() {
            return Err(io::Error::other(
                "The converter did not embed all generated images.",
            ));
        }
        let edited = self.content_with_index(&document)?;
        if edited.as_bytes() == content {
            return Ok(output);
        }
        fs::write(staging.0.join("content.xml"), edited)?;
        let result = Command::new("/usr/bin/zip")
            .current_dir(&staging.0)
            .env_remove("ZIPOPT")
            .args(["-q", "-X", "document.odt", "content.xml"])
            .output()?;
        if !result.status.success() {
            return Err(command_error(
                "Could not update the OpenDocument package",
                &result,
            ));
        }
        // An update must retain the media type and all other converter resources.
        if package_member(&archive, "content.xml")? != fs::read(staging.0.join("content.xml"))? {
            return Err(io::Error::other(
                "Could not store the OpenDocument index marks.",
            ));
        }
        fs::read(archive)
    }

    fn content_with_index(&self, document: &roxmltree::Document<'_>) -> io::Result<String> {
        match &self.index {
            Some(index) => index.apply(document),
            None => Ok(document.input_text().to_owned()),
        }
    }
}

fn parse_xml(bytes: &[u8]) -> io::Result<roxmltree::Document<'_>> {
    let xml = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    roxmltree::Document::parse(xml).map_err(io::Error::other)
}

fn document_xml(bytes: &[u8]) -> io::Result<roxmltree::Document<'_>> {
    let document = parse_xml(bytes)?;
    if !document.root_element().children().any(|child| {
        child.has_tag_name((OFFICE, "body"))
            && child
                .children()
                .any(|body| body.has_tag_name((OFFICE, "text")))
    }) {
        return Err(io::Error::other("The converted document has no text body."));
    }
    Ok(document)
}

fn image_references<'a>(document: &'a roxmltree::Document<'a>) -> impl Iterator<Item = &'a str> {
    document
        .descendants()
        .filter(|node| node.has_tag_name((DRAW, "image")))
        .filter_map(|node| node.attribute((LINK, "href")))
}

fn package_member(archive: &Path, member: &str) -> io::Result<Vec<u8>> {
    let result = Command::new("/usr/bin/unzip")
        .env_remove("UNZIP")
        .env_remove("UNZIPOPT")
        .arg("-p")
        .arg(archive)
        .arg(member)
        .output()?;
    if !result.status.success() {
        return Err(command_error(
            &format!("Could not read package member {member}"),
            &result,
        ));
    }
    Ok(result.stdout)
}

fn command_error(message: &str, result: &std::process::Output) -> io::Error {
    io::Error::other(format!(
        "{message}: {} {}",
        result.status,
        String::from_utf8_lossy(&result.stderr).trim(),
    ))
}

pub(super) struct IndexMarks {
    styles: Vec<Uuid>,
    keys: BTreeSet<Uuid>,
    prefix: String,
    marks: Vec<String>,
}

impl IndexMarks {
    fn new(project: &Project) -> Self {
        let mut styles = Vec::new();
        let mut keys = BTreeSet::new();
        for style in &project.formatting.styles {
            if style.name.eq_ignore_ascii_case("Index Key") {
                keys.insert(style.id);
                styles.push(style.id);
            } else if style.name.eq_ignore_ascii_case("Index Term") {
                styles.push(style.id);
            }
        }
        Self {
            styles,
            keys,
            prefix: format!("ScribblerIndex{}", Uuid::new_v4().simple()),
            marks: Vec::new(),
        }
    }

    pub(super) fn styles(&self) -> &[Uuid] {
        &self.styles
    }

    pub(super) fn mark(&mut self, input: &mut RenderInput<'_>) {
        let edits = input
            .named_styles
            .spans()
            .iter()
            .rev()
            .filter_map(|span| {
                let style = span.format.named_style?;
                let value = input.text.get(span.range.clone())?.trim();
                if !self.styles.contains(&style) || value.is_empty() {
                    return None;
                }
                let range = if self.keys.contains(&style) {
                    span.range.clone()
                } else {
                    span.range.end..span.range.end
                };
                let marker = format!("{}N{}End", self.prefix, self.marks.len());
                self.marks.push(value.to_owned());
                Some((range, marker))
            })
            .collect::<Vec<_>>();
        for (range, marker) in edits {
            input.replace_match(&range, &marker, true);
        }
    }

    fn apply(&self, document: &roxmltree::Document<'_>) -> io::Result<String> {
        let original = document.input_text();
        let mut xml = original.to_owned();
        let body = document
            .root_element()
            .children()
            .find(|child| child.has_tag_name((OFFICE, "body")))
            .expect("validated OpenDocument body");
        let mut edits = Vec::new();
        for node in body.descendants().filter(|node| node.is_text()) {
            let range = node.range();
            let text = &original[range.clone()];
            for (offset, _) in text.match_indices(&self.prefix) {
                let start = offset + self.prefix.len();
                let Some((ordinal, _)) = text[start..]
                    .strip_prefix('N')
                    .and_then(|marker| marker.split_once("End"))
                else {
                    continue;
                };
                let Some(value) = ordinal
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| self.marks.get(index))
                else {
                    continue;
                };
                let value = quick_xml::escape::escape(value);
                let mark = format!(
                    r#"<text:alphabetical-index-mark xmlns:text="{TEXT}" text:string-value="{value}"/>"#,
                );
                edits.push((
                    range.start + offset..range.start + start + ordinal.len() + 4,
                    mark,
                ));
            }
        }
        for (range, mark) in edits.into_iter().rev() {
            xml.replace_range(range, &mark);
        }
        parse_xml(xml.as_bytes())?;
        Ok(xml)
    }
}
