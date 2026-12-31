use super::{RunInHeading, RunInTarget};
use super::{
    converter,
    word_processing::{Image, InsertKind, Section, page_font, page_geometry, section_separator},
};
use crate::{
    print::PageLayout,
    rich_text::{
        CharacterFormat, FontFormat, ParagraphAlignment, ParagraphFormat, paragraph_breaks,
    },
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fmt::Write as _, fs, io, path::Path, process::Command};

const MIME: &str = "application/vnd.oasis.opendocument.text";
const MIME_ENTRY: &str = "mimetype";
const NS: &str = concat!(
    r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" "#,
    r#"xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" "#,
    r#"xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" "#,
    r#"xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" "#,
    r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" "#,
    r#"xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" "#,
    r#"xmlns:xlink="http://www.w3.org/1999/xlink" "#,
    r#"office:version="1.3""#,
);

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct OdtMetadata {
    pub keywords: String,
    pub subjects: String,
    pub description: String,
}

impl OdtMetadata {
    pub(super) fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug)]
pub enum OdtFallback {
    Unavailable,
    ConversionFailed(io::Error),
}

pub(super) struct Export<'a> {
    pub title: &'a str,
    pub author: &'a str,
    pub layout: PageLayout,
    pub packager: Option<&'a Path>,
    pub allow_fallback: &'a mut dyn FnMut(OdtFallback) -> bool,
}

pub(super) fn preferred_packager() -> Option<&'static Path> {
    let path = Path::new("/usr/bin/zip");
    converter::is_executable(path).then_some(path)
}

#[derive(Debug)]
struct WriteFailure(io::Error);

impl std::fmt::Display for WriteFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Could not write the OpenDocument destination. {}",
            self.0
        )
    }
}

impl std::error::Error for WriteFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

pub(super) fn describe_error(error: io::Error) -> io::Error {
    if error
        .get_ref()
        .is_some_and(|cause| cause.is::<WriteFailure>())
    {
        error
    } else {
        io::Error::new(
            error.kind(),
            format!("OpenDocument conversion failed. {error}"),
        )
    }
}

pub(super) fn write(
    sections: &[Section<'_>],
    export: Export<'_>,
    metadata: &OdtMetadata,
    flatten: bool,
    destination: &Path,
) -> io::Result<bool> {
    let preferred = match export.packager {
        Some(path) if converter::is_executable(path) => {
            let parts = Document::parts(sections, &export, metadata, flatten, true);
            package_preferred(&parts, path).map_err(OdtFallback::ConversionFailed)
        }
        _ => Err(OdtFallback::Unavailable),
    };
    let bytes = match preferred {
        Ok(bytes) => bytes,
        Err(reason) => {
            if !(export.allow_fallback)(reason) {
                return Ok(false);
            }
            let parts = Document::parts(sections, &export, metadata, flatten, false);
            super::stored_zip::write(&parts)?
        }
    };
    crate::writing::write_output(&bytes, destination)
        .map_err(|error| io::Error::new(error.kind(), WriteFailure(error)))?;
    Ok(true)
}

type Parts = Vec<(String, Vec<u8>)>;

fn package_preferred(parts: &Parts, command: &Path) -> io::Result<Vec<u8>> {
    let staging = converter::Staging::create(&std::env::temp_dir(), "rich-odt")?;
    for (name, data) in parts {
        let path = staging.0.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, data)?;
    }
    let archive = "document.odt";
    for (options, entries) in [("-qX0", &parts[..1]), ("-qX", &parts[1..])] {
        let output = Command::new(command)
            .current_dir(&staging.0)
            .env_remove("ZIPOPT")
            .args([options, archive])
            .args(entries.iter().map(|(name, _)| name))
            .output()?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(io::Error::other(format!(
                "ZIP packaging exited with {}. {}",
                output.status,
                detail.trim()
            )));
        }
    }
    let bytes = fs::read(staging.0.join(archive))?;
    // ODF requires the first member to be stored, without an extra field.
    if !bytes.starts_with(b"PK\x03\x04")
        || bytes.get(8..10) != Some(&[0, 0])
        || bytes.get(26..30) != Some(&[8, 0, 0, 0])
        || !bytes
            .get(30..)
            .is_some_and(|bytes| bytes.starts_with(format!("{MIME_ENTRY}{MIME}").as_bytes()))
    {
        return Err(io::Error::other(
            "The packager did not produce an OpenDocument archive.",
        ));
    }
    Ok(bytes)
}

struct Document<'a> {
    body: String,
    styles: String,
    images: Vec<(&'a Image<'a>, String, &'static str)>,
    style_count: usize,
    footnote_count: usize,
    comment_count: usize,
    endnotes: Vec<(usize, &'a str)>,
    flatten: bool,
    full_layout: bool,
}

impl<'a> Document<'a> {
    fn parts(
        sections: &'a [Section<'a>],
        export: &Export<'_>,
        metadata: &OdtMetadata,
        flatten: bool,
        full_layout: bool,
    ) -> Parts {
        let mut document = Self {
            body: String::new(),
            styles: String::new(),
            images: Vec::new(),
            style_count: 0,
            footnote_count: 0,
            comment_count: 0,
            endnotes: Vec::new(),
            flatten,
            full_layout,
        };
        let mut columns_open = false;
        for (index, section) in sections.iter().enumerate() {
            if let Some(previous) = index.checked_sub(1).map(|previous| &sections[previous])
                && let Some(format) = section_separator(previous, section)
                && !section.page_break_before
            {
                document.start_paragraph(Some(format), false);
                document.body.push_str("</text:p>");
            }
            if let Some(columns) = section.column_layout {
                let gap = f64::from(columns.gap_twips) / 20.0;
                let _ = write!(
                    document.styles,
                    r#"<style:style style:name="CompileColumns" style:family="section"><style:section-properties><style:columns fo:column-count="{}" fo:column-gap="{gap}pt"/></style:section-properties></style:style>"#,
                    columns.count,
                );
                if section.page_break_before {
                    document.start_paragraph(None, true);
                    document.body.push_str("</text:p>");
                }
                document.body.push_str(
                    r#"<text:section text:name="CompileColumns" text:style-name="CompileColumns">"#,
                );
                columns_open = true;
            }
            document.section(section);
        }
        if !document.endnotes.is_empty() {
            document
                .body
                .push_str(r#"<text:h text:outline-level="1">Footnotes</text:h>"#);
            for (number, note) in document.endnotes {
                document.body.push_str("<text:p>");
                let _ = write!(document.body, "[{number}] ");
                plain_text(&mut document.body, note);
                document.body.push_str("</text:p>");
            }
        }
        if columns_open {
            document.body.push_str("</text:section>");
        }
        let content = format!(
            "<office:document-content {NS}><office:automatic-styles>{}</office:automatic-styles><office:body><office:text>{}</office:text></office:body></office:document-content>",
            document.styles, document.body,
        );
        let mut parts: Parts = vec![
            (MIME_ENTRY.into(), MIME.as_bytes().to_vec()),
            ("content.xml".into(), content.into_bytes()),
            (
                "styles.xml".into(),
                styles_xml(full_layout.then_some(&export.layout)).into_bytes(),
            ),
            (
                "meta.xml".into(),
                metadata_xml(export, metadata).into_bytes(),
            ),
        ];
        let manifest_ns = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0";
        let mut manifest = format!(
            r#"<manifest:manifest xmlns:manifest="{manifest_ns}" manifest:version="1.3"><manifest:file-entry manifest:full-path="/" manifest:media-type="{MIME}" manifest:version="1.3"/>"#
        );
        for (name, _) in &parts[1..] {
            manifest_entry(&mut manifest, name, "text/xml");
        }
        for (image, name, media) in document.images {
            manifest_entry(&mut manifest, &name, media);
            parts.push((name, image.bytes.to_vec()));
        }
        manifest.push_str("</manifest:manifest>");
        parts.push(("META-INF/manifest.xml".into(), manifest.into_bytes()));
        parts
    }

    fn section(&mut self, section: &'a Section<'a>) {
        let mut bookmark = section.bookmark;
        if section.page_break_before && section.column_layout.is_none() {
            self.start_paragraph(None, true);
            self.body.push_str("</text:p>");
        }
        if let Some(title) = section.title.filter(|title| !title.is_empty()) {
            let level = match section.title_role {
                super::word_processing::TitleRole::Chapter => 2,
                _ => 1,
            };
            for (line, small_caps) in
                super::heading_lines(title, section.title_small_caps, section.run_in.is_some())
            {
                let _ = write!(
                    self.body,
                    r#"<text:h text:style-name="Heading" text:outline-level="{level}">"#
                );
                self.bookmark(bookmark.take());
                for (text, small_caps) in super::heading_runs(line, &small_caps) {
                    if small_caps {
                        let style = self.style("text", r#"fo:font-variant="small-caps""#);
                        let _ = write!(self.body, r#"<text:span text:style-name="S{style}">"#);
                    }
                    plain_text(&mut self.body, text);
                    if small_caps {
                        self.body.push_str("</text:span>");
                    }
                }
                self.body.push_str("</text:h>");
            }
        }
        if let Some(subtitle) = section.subtitle {
            self.body.push_str(r#"<text:p text:style-name="Subtitle">"#);
            plain_text(&mut self.body, subtitle);
            self.body.push_str("</text:p>");
        }
        if let Some(synopsis) = section.synopsis {
            self.extra(
                synopsis,
                section.run_in_for(RunInTarget::Synopsis),
                &mut bookmark,
                None,
            );
        }
        if !section.notes_after_text
            && let Some(notes) = section.notes
        {
            self.extra(
                notes,
                section.run_in_for(RunInTarget::Notes),
                &mut bookmark,
                section.notes_formatting,
            );
        }
        if let Some(text) = section.text.filter(|text| {
            !text.is_empty()
                || !section.images.is_empty()
                || !section.inserts.is_empty()
                || !section.comments.is_empty()
                || (section.run_in.is_none() && bookmark.is_some())
        }) {
            self.manuscript(section, text, bookmark.take());
        } else if section.run_in.is_none() && bookmark.is_some() {
            self.body.push_str("<text:p>");
            self.bookmark(bookmark);
            self.body.push_str("</text:p>");
        }
        if section.notes_after_text
            && let Some(notes) = section.notes
        {
            self.extra(
                notes,
                section.run_in_for(RunInTarget::Notes),
                &mut bookmark,
                section.notes_formatting,
            );
        }
    }

    fn extra(
        &mut self,
        text: &str,
        heading: Option<&RunInHeading>,
        bookmark: &mut Option<&str>,
        sample: Option<&super::NotesFormatting>,
    ) {
        if heading.is_none() && sample.is_none() {
            paragraph(&mut self.body, text);
            return;
        }
        for (index, line) in text.split('\n').enumerate() {
            self.start_paragraph(sample.and_then(|sample| sample.paragraph.clone()), false);
            if index == 0
                && let Some(heading) = heading
            {
                self.bookmark(bookmark.take());
                self.write_run_in(heading);
                plain_text(&mut self.body, heading.separator());
            }
            self.run(
                line.trim_end_matches('\r'),
                None,
                sample.map_or_else(CharacterFormat::default, |sample| sample.character),
                sample.and_then(|sample| sample.font.as_ref()),
            );
            self.body.push_str("</text:p>");
        }
    }

    fn write_run_in(&mut self, heading: &RunInHeading) {
        for (text, small_caps) in super::heading_runs(&heading.line, &heading.small_caps) {
            let properties = if small_caps {
                r#"fo:font-weight="bold" fo:font-size="16pt" fo:font-variant="small-caps""#
            } else {
                r#"fo:font-weight="bold" fo:font-size="16pt""#
            };
            let style = self.style("text", properties);
            let _ = write!(self.body, r#"<text:span text:style-name="S{style}">"#);
            plain_text(&mut self.body, text);
            self.body.push_str("</text:span>");
        }
    }

    fn start_paragraph(&mut self, format: Option<ParagraphFormat>, page_break: bool) {
        if format.is_none() && !page_break {
            self.body.push_str("<text:p>");
            return;
        }
        let format = format.unwrap_or_default();
        let align = match format.alignment {
            ParagraphAlignment::Left => "left",
            ParagraphAlignment::Right => "right",
            ParagraphAlignment::Center => "center",
            ParagraphAlignment::Justified => "justify",
        };
        let mut properties = format!(
            r#"fo:text-align="{align}" fo:margin-left="{}pt" fo:text-indent="{}pt" fo:margin-top="{}pt" fo:margin-bottom="{}pt""#,
            f64::from(format.left_inset_twips) / 20.0,
            f64::from(format.first_line_offset_twips) / 20.0,
            f64::from(format.space_before_twips) / 20.0,
            f64::from(format.space_after_twips) / 20.0,
        );
        if page_break {
            properties.push_str(r#" fo:break-before="page""#);
        }
        let style = self.style("paragraph", &properties);
        let _ = write!(self.body, r#"<text:p text:style-name="S{style}">"#);
    }

    fn style(&mut self, family: &str, properties: &str) -> usize {
        self.style_count += 1;
        let index = self.style_count;
        let _ = write!(
            self.styles,
            r#"<style:style style:name="S{index}" style:family="{family}"><style:{family}-properties {properties}/></style:style>"#
        );
        index
    }

    fn bookmark(&mut self, name: Option<&str>) {
        if let Some(name) = name {
            let _ = write!(self.body, r#"<text:bookmark text:name="{}"/>"#, xml(name));
        }
    }

    fn manuscript(&mut self, section: &'a Section<'a>, text: &str, bookmark: Option<&str>) {
        let mut points = BTreeSet::from([0, text.len()]);
        let breaks = paragraph_breaks(text)
            .map(|range| {
                let soft = section.soft_breaks.binary_search(&range.start).is_ok();
                points.extend([range.start, range.end]);
                (range, soft)
            })
            .collect::<Vec<_>>();
        for range in section
            .spans
            .iter()
            .map(|span| &span.range)
            .chain(section.fonts.iter().map(|span| &span.range))
            .chain(section.links.iter().map(|link| &link.range))
            .chain(section.comments.iter().map(|comment| &comment.range))
        {
            points.extend([range.start, range.end]);
        }
        points.extend(section.images.iter().map(|image| image.offset));
        points.extend(section.inserts.iter().map(|insert| insert.offset));
        let points = points
            .into_iter()
            .filter(|point| text.is_char_boundary(*point))
            .collect::<Vec<_>>();
        let first_comment = self.comment_count;
        self.comment_count += section.comments.len();
        self.start_paragraph(section.paragraph_format(0), false);
        self.bookmark(bookmark);
        if let Some(heading) = section.run_in_for(RunInTarget::Text) {
            self.write_run_in(heading);
            self.run(
                heading.separator(),
                None,
                section.starting_character_format(),
                section.starting_font(),
            );
        }
        let mut breaks = breaks.iter().peekable();
        for (index, &start) in points.iter().enumerate() {
            self.anchors(section, start, first_comment);
            let Some(&end) = points.get(index + 1) else {
                break;
            };
            if let Some((line, soft)) = breaks.peek().filter(|(line, _)| line.contains(&start)) {
                if end == line.end {
                    if *soft {
                        self.body.push_str("<text:line-break/>");
                    } else {
                        self.body.push_str("</text:p>");
                        self.start_paragraph(section.paragraph_format(end), false);
                    }
                    breaks.next();
                }
                continue;
            }
            let href = section
                .links
                .iter()
                .find(|link| link.range.contains(&start))
                .map(|link| link.href);
            let format = section
                .spans
                .iter()
                .find(|span| span.range.contains(&start))
                .map(|span| span.format)
                .unwrap_or_default();
            let font = section
                .fonts
                .iter()
                .find(|span| span.range.contains(&start))
                .map(|span| &span.format);
            self.run(&text[start..end], href, format, font);
        }
        self.body.push_str("</text:p>");
    }

    fn run(
        &mut self,
        text: &str,
        href: Option<&str>,
        format: CharacterFormat,
        font: Option<&FontFormat>,
    ) {
        let mut properties = String::new();
        for (enabled, property) in [
            (format.bold, r#" fo:font-weight="bold""#),
            (format.italic, r#" fo:font-style="italic""#),
            (format.small_caps, r#" fo:font-variant="small-caps""#),
            (
                format.underline,
                r#" style:text-underline-style="solid" style:text-underline-width="auto" style:text-underline-color="font-color""#,
            ),
            (
                format.strikethrough,
                r#" style:text-line-through-style="solid""#,
            ),
        ] {
            if enabled {
                properties.push_str(property);
            }
        }
        for (color, name) in [
            (format.foreground, "color"),
            (format.highlight, "background-color"),
        ] {
            if let Some(color) = color {
                let _ = write!(
                    properties,
                    r##" fo:{name}="#{:02x}{:02x}{:02x}""##,
                    color.red, color.green, color.blue
                );
            }
        }
        if self.full_layout
            && let Some(font) = font
        {
            if !font.family.is_empty() {
                let _ = write!(properties, r#" fo:font-family="{}""#, xml(&font.family));
            }
            if font.half_points > 0 {
                let _ = write!(
                    properties,
                    r#" fo:font-size="{}pt""#,
                    f64::from(font.half_points) / 2.0
                );
            }
        }
        if let Some(href) = href {
            let _ = write!(
                self.body,
                r#"<text:a xlink:type="simple" xlink:href="{}">"#,
                xml(href)
            );
        }
        if !properties.is_empty() {
            let style = self.style("text", properties.trim_start());
            let _ = write!(self.body, r#"<text:span text:style-name="S{style}">"#);
        }
        plain_text(&mut self.body, text);
        if !properties.is_empty() {
            self.body.push_str("</text:span>");
        }
        if href.is_some() {
            self.body.push_str("</text:a>");
        }
    }

    fn anchors(&mut self, section: &'a Section<'a>, offset: usize, first_comment: usize) {
        for (index, comment) in section.comments.iter().enumerate() {
            let id = first_comment + index + 1;
            if comment.range.start == offset && !self.flatten {
                let _ = write!(
                    self.body,
                    r#"<office:annotation office:name="comment{id}">"#
                );
                paragraph(&mut self.body, comment.body);
                self.body.push_str("</office:annotation>");
            }
            if comment.range.end == offset {
                if self.flatten {
                    self.body
                        .push_str("<text:span text:style-name=\"Annotation\">");
                    plain_text(&mut self.body, &format!(" [Comment: {}]", comment.body));
                    self.body.push_str("</text:span>");
                } else if !comment.range.is_empty() {
                    let _ = write!(
                        self.body,
                        r#"<office:annotation-end office:name="comment{id}"/>"#
                    );
                }
            }
        }
        for insert in section
            .inserts
            .iter()
            .filter(|insert| insert.offset == offset)
        {
            if matches!(insert.kind, InsertKind::InlineAnnotation) {
                plain_text(&mut self.body, insert.body);
                continue;
            }
            self.footnote_count += 1;
            let number = self.footnote_count;
            if self.flatten {
                let _ = write!(
                    self.body,
                    r#"<text:span text:style-name="NoteReference">[{number}]</text:span>"#
                );
                self.endnotes.push((number, insert.body));
            } else {
                let _ = write!(
                    self.body,
                    r#"<text:note text:id="note{number}" text:note-class="footnote"><text:note-citation>{number}</text:note-citation><text:note-body>"#
                );
                paragraph(&mut self.body, insert.body);
                self.body.push_str("</text:note-body></text:note>");
            }
        }
        for image in section.images.iter().filter(|image| image.offset == offset) {
            self.image(image);
        }
    }

    fn image(&mut self, image: &'a Image<'a>) {
        let index = self.images.len() + 1;
        let (extension, media) = match image.format {
            image::ImageFormat::Jpeg => ("jpg", "image/jpeg"),
            _ => ("png", "image/png"),
        };
        let name = format!("Pictures/image{index}.{extension}");
        let scale = (432.0 / f64::from(image.width.max(image.height))).min(0.75);
        let width = f64::from(image.width) * scale;
        let height = f64::from(image.height) * scale;
        let _ = write!(
            self.body,
            r#"<draw:frame draw:name="Image {index}" text:anchor-type="as-char" svg:width="{width:.2}pt" svg:height="{height:.2}pt"><draw:image xlink:href="{name}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/></draw:frame>"#
        );
        self.images.push((image, name, media));
    }
}

fn styles_xml(layout: Option<&PageLayout>) -> String {
    let page = layout.map(|layout| {
        let (width, height, [top, right, bottom, left]) = page_geometry(layout);
        let orientation = if layout.landscape { "landscape" } else { "portrait" };
        let points = |twips| f64::from(twips) / 20.0;
        let margins = if layout.margins.is_some() {
            let [top, right, bottom, left] = [top, right, bottom, left].map(points);
            format!(r#"fo:margin-top="{top}pt" fo:margin-right="{right}pt" fo:margin-bottom="{bottom}pt" fo:margin-left="{left}pt""#)
        } else {
            format!(r#"fo:margin="{}pt""#, points(top))
        };
        (
            format!(r#"<style:page-layout style:name="Page"><style:page-layout-properties fo:page-width="{}pt" fo:page-height="{}pt" {margins} style:print-orientation="{orientation}"/></style:page-layout>"#,
            points(width), points(height)),
            r#"<style:master-page style:name="Standard" style:page-layout-name="Page"/>"#,
        )
    }).unwrap_or_default();
    let defaults = layout.map_or(String::new(), |layout| format!(r#"<style:default-style style:family="paragraph"><style:text-properties fo:font-family="{}"/></style:default-style>"#, page_font(layout)));
    format!(
        concat!(
            r#"<office:document-styles {ns}><office:styles>{defaults}"#,
            r#"<style:style style:name="Heading" style:family="paragraph"><style:text-properties fo:font-weight="bold" fo:font-size="16pt"/></style:style>"#,
            r#"<style:style style:name="Subtitle" style:family="paragraph"><style:text-properties fo:font-style="italic"/></style:style>"#,
            r#"<style:style style:name="Annotation" style:family="text"><style:text-properties fo:font-style="italic"/></style:style>"#,
            r#"<style:style style:name="NoteReference" style:family="text"><style:text-properties style:text-position="super 58%"/></style:style>"#,
            r#"</office:styles><office:automatic-styles>{layout}</office:automatic-styles><office:master-styles>{master}</office:master-styles></office:document-styles>"#,
        ),
        ns = NS,
        defaults = defaults,
        layout = page.0,
        master = page.1,
    )
}

fn metadata_xml(export: &Export<'_>, metadata: &OdtMetadata) -> String {
    let mut output = format!(
        r#"<office:document-meta {NS} xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0"><office:meta>"#
    );
    for (tag, value) in [
        ("dc:title", export.title),
        ("meta:initial-creator", export.author),
        ("dc:description", metadata.description.trim()),
    ] {
        if !value.is_empty() {
            let _ = write!(output, "<{tag}>{}</{tag}>", xml(value));
        }
    }
    for keyword in metadata
        .keywords
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let _ = write!(output, "<meta:keyword>{}</meta:keyword>", xml(keyword));
    }
    // ODF has one subject property. Preserve each supplied subject in its value.
    let subjects = metadata
        .subjects
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    if !subjects.is_empty() {
        let _ = write!(
            output,
            "<dc:subject>{}</dc:subject>",
            xml(&subjects.join(", "))
        );
    }
    output.push_str("</office:meta></office:document-meta>");
    output
}

fn manifest_entry(output: &mut String, name: &str, media: &str) {
    let _ = write!(
        output,
        r#"<manifest:file-entry manifest:full-path="{name}" manifest:media-type="{media}"/>"#
    );
}

fn paragraph(output: &mut String, text: &str) {
    for line in text.split('\n') {
        output.push_str("<text:p>");
        plain_text(output, line.trim_end_matches('\r'));
        output.push_str("</text:p>");
    }
}

fn plain_text(output: &mut String, text: &str) {
    for chunk in text.split_inclusive([' ', '\t', '\r', '\n']) {
        let last = chunk.as_bytes().last().copied();
        let marker = match last {
            Some(b' ') => "<text:s/>",
            Some(b'\t') => "<text:tab/>",
            Some(b'\n') => "<text:line-break/>",
            Some(b'\r') => "",
            _ => {
                output.push_str(&xml(chunk));
                continue;
            }
        };
        output.push_str(&xml(&chunk[..chunk.len() - 1]));
        output.push_str(marker);
    }
}

fn xml(text: &str) -> String {
    let sanitized = if text.chars().any(invalid_xml_char) {
        std::borrow::Cow::Owned(
            text.chars()
                .filter(|&character| !invalid_xml_char(character))
                .collect::<String>(),
        )
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    quick_xml::escape::escape(sanitized).into_owned()
}

fn invalid_xml_char(character: char) -> bool {
    matches!(character, '\0'..='\u{8}' | '\u{b}'..='\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')
}
