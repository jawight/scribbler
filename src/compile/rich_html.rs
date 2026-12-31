use super::{
    AuthorInfo, CompileFormat, CompilePreset, CompileRenderer, CompileSection, CompileSettings,
    PreparedWordImage, ReferenceTarget, RenderedSection, RunInHeading, RunInTarget,
    markdown_tables::visible_cells,
};
use crate::{
    project::{Item, Project},
    rich_text::{AnnotationKind, ListKind, ParagraphAlignment, Table, paragraph_breaks},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    io,
    ops::Range,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebPageDocumentType {
    #[default]
    HtmlStrict,
    HtmlTransitional,
    XhtmlStrict,
    XhtmlTransitional,
}

impl WebPageDocumentType {
    pub const ALL: [Self; 4] = [
        Self::HtmlStrict,
        Self::HtmlTransitional,
        Self::XhtmlStrict,
        Self::XhtmlTransitional,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::HtmlStrict => "HTML 4.01 Strict",
            Self::HtmlTransitional => "HTML 4.01 Transitional",
            Self::XhtmlStrict => "XHTML 1.0 Strict",
            Self::XhtmlTransitional => "XHTML 1.0 Transitional",
        }
    }

    fn declaration(self) -> (&'static str, &'static str) {
        match self {
            Self::HtmlStrict => (
                "-//W3C//DTD HTML 4.01//EN",
                "http://www.w3.org/TR/html4/strict.dtd",
            ),
            Self::HtmlTransitional => (
                "-//W3C//DTD HTML 4.01 Transitional//EN",
                "http://www.w3.org/TR/html4/loose.dtd",
            ),
            Self::XhtmlStrict => (
                "-//W3C//DTD XHTML 1.0 Strict//EN",
                "http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd",
            ),
            Self::XhtmlTransitional => (
                "-//W3C//DTD XHTML 1.0 Transitional//EN",
                "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd",
            ),
        }
    }

    fn is_xhtml(self) -> bool {
        matches!(self, Self::XhtmlStrict | Self::XhtmlTransitional)
    }

    fn void_end(self) -> &'static str {
        if self.is_xhtml() { " />" } else { ">" }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebPageCss {
    #[default]
    Embedded,
    Inline,
    None,
}

impl WebPageCss {
    pub const ALL: [Self; 3] = [Self::Embedded, Self::Inline, Self::None];

    pub fn name(self) -> &'static str {
        match self {
            Self::Embedded => "Embedded CSS",
            Self::Inline => "Inline CSS",
            Self::None => "No CSS",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct WebPageSettings {
    pub document_type: WebPageDocumentType,
    pub css: WebPageCss,
    pub preserve_whitespace: bool,
    pub convert_document_links: bool,
    pub keywords: String,
    pub subjects: String,
    pub description: String,
    pub column_width: Option<u32>,
    pub image_threshold: Option<u32>,
}

impl WebPageSettings {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub struct WebPage {
    html: String,
    images: Vec<(String, Vec<u8>)>,
}

impl WebPage {
    pub fn folder_destination(&self, path: &Path) -> Option<PathBuf> {
        (!self.images.is_empty()).then(|| path.with_extension(""))
    }

    pub fn publish(&self, path: &Path, preserve_folder_files: Option<bool>) -> io::Result<PathBuf> {
        super::multimarkdown_html::publish_document_with_sidecars(
            path,
            self.folder_destination(path),
            preserve_folder_files,
            self.html.as_bytes(),
            &self.images,
            |_| false,
        )
    }
}

impl CompileSettings {
    pub fn web_page_widths(&self) -> (u32, u32) {
        let preset_width = if self.preset() == CompilePreset::Default {
            0
        } else {
            600
        };
        (
            self.web_page.column_width.unwrap_or(preset_width),
            self.web_page.image_threshold.unwrap_or(preset_width),
        )
    }

    pub fn prepare_web_page<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
    ) -> io::Result<WebPage> {
        if self.format != CompileFormat::WebPage {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select Web Page for this export.",
            ));
        }
        let items = items.collect::<Vec<_>>();
        if items.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "No items are included in Compile.",
            ));
        }
        let mut renderer =
            self.renderer_with_author_defaults(project, title_fallback, author_defaults);
        let notes = renderer.named_footnotes(&items);
        renderer.prepare_text_sections(&items, &notes);
        let bookmarks = items.iter().map(|section| section.item.id).collect();
        let mut document = Document::new(self, project, bookmarks);
        let mut first = true;
        for section in items {
            let layout = self.layout(project, section.item);
            let mut parts = renderer.render_parts(section.item, layout, &notes, Some(first));
            let prefix = renderer.decorate_title(section.item, &mut parts.title);
            parts.shift_title_small_caps(prefix);
            renderer.number_synopsis(layout, &mut parts.synopsis);
            parts.run_in = RunInHeading::split(
                parts.run_in_target,
                &mut parts.title,
                &mut parts.title_small_caps,
            );
            first &= !parts.has_word_content();
            document.section(section.item.id, &parts)?;
        }
        Ok(document.finish(renderer.full_title, &self.book_author))
    }
}

struct Document<'a> {
    settings: &'a CompileSettings,
    project: &'a Project,
    bookmarks: BTreeSet<Uuid>,
    body: String,
    styles: BTreeMap<String, usize>,
    notes: Vec<(usize, String)>,
    images: Vec<(String, Vec<u8>)>,
    image_names: BTreeMap<Uuid, (String, u32, u32)>,
}

impl<'a> Document<'a> {
    fn new(settings: &'a CompileSettings, project: &'a Project, bookmarks: BTreeSet<Uuid>) -> Self {
        Self {
            settings,
            project,
            bookmarks,
            body: String::new(),
            styles: BTreeMap::new(),
            notes: Vec::new(),
            images: Vec::new(),
            image_names: BTreeMap::new(),
        }
    }

    fn style(&mut self, rule: &str) -> String {
        if rule.is_empty() {
            return String::new();
        }
        match self.settings.web_page.css {
            WebPageCss::Embedded => {
                let next = self.styles.len() + 1;
                let number = self.styles.entry(rule.to_owned()).or_insert(next);
                format!(r#" class="format-{number}""#)
            }
            WebPageCss::Inline => format!(r#" style="{}""#, escape(rule)),
            WebPageCss::None => String::new(),
        }
    }

    fn finish(mut self, title: &str, author: &str) -> WebPage {
        let options = &self.settings.web_page;
        let (column, _) = self.settings.web_page_widths();
        let mut rule = String::from("line-height:1.4;");
        if column != 0 {
            write!(rule, "max-width:{column}px;margin:0 auto;").unwrap();
        }
        match self.settings.preset() {
            CompilePreset::ManuscriptCourier | CompilePreset::ScriptOrScreenplay => {
                rule.push_str("font-family:monospace;");
            }
            CompilePreset::ManuscriptTimes | CompilePreset::ProofCopy => {
                rule.push_str("font-family:serif;");
            }
            CompilePreset::Modern => rule.push_str("font-family:sans-serif;"),
            _ => {}
        }
        let body_style = self.style(&rule);
        let (public_id, system_id) = options.document_type.declaration();
        let mut html = format!("<!DOCTYPE html PUBLIC \"{public_id}\" \"{system_id}\">\n");
        html.push_str(if options.document_type.is_xhtml() {
            "<html xmlns=\"http://www.w3.org/1999/xhtml\" lang=\"en\" xml:lang=\"en\">\n"
        } else {
            "<html lang=\"en\">\n"
        });
        let end = options.document_type.void_end();
        writeln!(
            html,
            "<head>\n<meta http-equiv=\"Content-Type\" content=\"text/html; charset=UTF-8\"{end}"
        )
        .unwrap();
        writeln!(html, "<title>{}</title>", escape(title)).unwrap();
        for (name, value) in [
            ("author", author.to_owned()),
            ("keywords", metadata_list(&options.keywords)),
            ("subject", metadata_list(&options.subjects)),
            ("description", options.description.clone()),
        ] {
            if !value.trim().is_empty() {
                writeln!(
                    html,
                    "<meta name=\"{name}\" content=\"{}\"{end}",
                    escape(&value)
                )
                .unwrap();
            }
        }
        if options.css == WebPageCss::Embedded {
            html.push_str("<style type=\"text/css\">\n");
            for (rule, number) in self.styles {
                writeln!(html, ".format-{number}{{{rule}}}").unwrap();
            }
            html.push_str("</style>\n");
        }
        writeln!(html, "</head>\n<body>\n<div{body_style}>").unwrap();
        html.push_str(&self.body);
        if !self.notes.is_empty() {
            html.push_str("<h2>Notes</h2>\n<ol>\n");
            for (number, note) in self.notes {
                write!(html, "<li id=\"note-{number}\">").unwrap();
                if options.css == WebPageCss::None && options.preserve_whitespace {
                    html.push_str("<pre>");
                    write_multiline(&mut html, &note, options.document_type);
                    html.push_str("</pre>");
                } else {
                    write_multiline(&mut html, &note, options.document_type);
                }
                writeln!(
                    html,
                    " <a href=\"#note-ref-{number}\">Return to text</a></li>"
                )
                .unwrap();
            }
            html.push_str("</ol>\n");
        }
        html.push_str("</div>\n</body>\n</html>\n");
        WebPage {
            html,
            images: self.images,
        }
    }

    fn section(&mut self, id: Uuid, section: &RenderedSection<'_>) -> io::Result<()> {
        writeln!(self.body, "<div id=\"item-{}\">", id.simple()).unwrap();
        if let Some(title) = &section.title {
            let rule = if section.title_small_caps.is_empty() {
                self.whitespace_rule()
            } else {
                "white-space:pre-wrap;"
            };
            for (line, small_caps) in
                super::heading_lines(title, &section.title_small_caps, section.run_in.is_some())
            {
                let style = self.style(rule);
                write!(self.body, "<h1{style}>").unwrap();
                for (text, small_caps) in super::heading_runs(line, &small_caps) {
                    if small_caps {
                        let style = self.style("font-variant:small-caps;");
                        write!(self.body, "<span{style}>").unwrap();
                    }
                    write_multiline(&mut self.body, text, self.settings.web_page.document_type);
                    if small_caps {
                        self.body.push_str("</span>");
                    }
                }
                self.body.push_str("</h1>\n");
            }
        }
        if let Some(subtitle) = &section.subtitle {
            self.text_block("h2", subtitle);
        }
        let run_in = |target| {
            section
                .run_in
                .as_ref()
                .filter(|heading| heading.target == target)
        };
        self.extra(
            section.synopsis.as_deref(),
            run_in(RunInTarget::Synopsis),
            None,
        );
        if !self.settings.notes_after_text {
            self.extra(
                section.notes.as_deref(),
                run_in(RunInTarget::Notes),
                section.notes_formatting.as_ref(),
            );
        }
        if let Some(text) = &section.text {
            self.paragraphs(section, text)?;
        }
        if self.settings.notes_after_text {
            self.extra(
                section.notes.as_deref(),
                run_in(RunInTarget::Notes),
                section.notes_formatting.as_ref(),
            );
        }
        self.body.push_str("</div>\n");
        Ok(())
    }

    fn extra(
        &mut self,
        text: Option<&str>,
        heading: Option<&RunInHeading>,
        sample: Option<&super::NotesFormatting>,
    ) {
        if let Some(text) = text {
            let tag = self.prose_tag();
            if let Some(sample) = sample {
                let mut rule = sample.paragraph.as_ref().map_or_else(
                    || self.whitespace_rule().to_owned(),
                    |format| self.paragraph_rule(format),
                );
                if let Some(font) = &sample.font {
                    font_rule(&mut rule, font);
                }
                let style = self.style(&rule);
                write!(self.body, "<{tag}{style}>").unwrap();
                if let Some(heading) = heading {
                    self.run_in(heading);
                    self.body.push_str(heading.separator());
                }
                self.write_styled_text(text, sample.character, None);
                writeln!(self.body, "</{tag}>").unwrap();
            } else if let Some(heading) = heading {
                let style = self.style(self.whitespace_rule());
                write!(self.body, "<{tag}{style}>").unwrap();
                self.run_in(heading);
                self.body.push_str(heading.separator());
                write_multiline(&mut self.body, text, self.settings.web_page.document_type);
                writeln!(self.body, "</{tag}>").unwrap();
            } else {
                self.text_block(tag, text);
            }
        }
    }

    fn run_in(&mut self, heading: &RunInHeading) {
        let style = self.style("font-size:2em;white-space:pre-wrap;");
        write!(self.body, "<strong{style}>").unwrap();
        for (text, small_caps) in super::heading_runs(&heading.line, &heading.small_caps) {
            if small_caps {
                let style = self.style("font-variant:small-caps;");
                write!(self.body, "<span{style}>").unwrap();
            }
            self.body.push_str(&escape(text));
            if small_caps {
                self.body.push_str("</span>");
            }
        }
        self.body.push_str("</strong>");
    }

    fn run_in_body(&mut self, section: &RenderedSection<'_>, start: usize) {
        if start == 0
            && let Some(heading) = section
                .run_in
                .as_ref()
                .filter(|heading| heading.target == RunInTarget::Text)
        {
            self.run_in(heading);
            if !heading.separator().is_empty() {
                self.styled_text(section, start, heading.separator());
            }
        }
    }

    fn whitespace_rule(&self) -> &'static str {
        if self.settings.web_page.preserve_whitespace {
            "white-space:pre-wrap;"
        } else {
            ""
        }
    }

    fn prose_tag(&self) -> &'static str {
        if self.settings.web_page.preserve_whitespace
            && self.settings.web_page.css == WebPageCss::None
        {
            "pre"
        } else {
            "p"
        }
    }

    fn text_block(&mut self, tag: &str, text: &str) {
        let style = self.style(self.whitespace_rule());
        write!(self.body, "<{tag}{style}>").unwrap();
        write_multiline(&mut self.body, text, self.settings.web_page.document_type);
        writeln!(self.body, "</{tag}>").unwrap();
    }

    fn paragraphs(&mut self, section: &RenderedSection<'_>, text: &str) -> io::Result<()> {
        let mut start = 0;
        let mut lists = Vec::new();
        let mut prefixes = section.html_lists.iter().peekable();
        let mut tables = section.tables.iter().peekable();
        for end in paragraph_breaks(text)
            .filter(|line_break| {
                section
                    .soft_breaks
                    .binary_search(&line_break.start)
                    .is_err()
            })
            .chain(std::iter::once(text.len()..text.len()))
        {
            while let Some(table) =
                tables.next_if(|table| table.range.start <= start && table.range.start < end.start)
            {
                close_lists(&mut self.body, &mut lists, 0);
                self.body.push_str(&table.replacement);
                self.body.push('\n');
            }
            let prefix = prefixes.next_if(|prefix| prefix.range.start == start);
            let pending_end_table = tables
                .peek()
                .is_some_and(|table| table.range.start == end.start);
            if prefix.is_some()
                || start < end.start
                || !pending_end_table
                || section.images.iter().any(|(offset, _)| *offset == start)
            {
                if let Some(prefix) = prefix {
                    let before = lists.len();
                    let depth = (prefix.depth + 1).min(before + 1);
                    close_lists(&mut self.body, &mut lists, depth);
                    let tag = list_tag(prefix.kind);
                    if lists.len() == depth && lists.last() != Some(&tag) {
                        close_lists(&mut self.body, &mut lists, depth - 1);
                    }
                    if lists.len() < depth {
                        writeln!(self.body, "<{tag}>").unwrap();
                        lists.push(tag);
                    } else {
                        self.body.push_str("</li>\n");
                    }
                    let style = self.style(self.whitespace_rule());
                    write!(self.body, "<li{style}>").unwrap();
                    let pre = self.prose_tag() == "pre";
                    if pre {
                        self.body.push_str("<pre>");
                    }
                    self.run_in_body(section, start);
                    self.inline(section, text, prefix.range.end..end.start)?;
                    if pre {
                        self.body.push_str("</pre>");
                    }
                } else {
                    close_lists(&mut self.body, &mut lists, 0);
                    let tag = self.paragraph_tag(section, text, start..end.start);
                    let style = self.paragraph_style(section, start);
                    write!(self.body, "<{tag}{style}>").unwrap();
                    self.run_in_body(section, start);
                    self.inline(section, text, start..end.start)?;
                    writeln!(self.body, "</{tag}>").unwrap();
                }
            }
            while let Some(table) = tables.next_if(|table| table.range.start <= end.start) {
                close_lists(&mut self.body, &mut lists, 0);
                self.body.push_str(&table.replacement);
                self.body.push('\n');
            }
            start = end.end;
        }
        close_lists(&mut self.body, &mut lists, 0);
        Ok(())
    }

    fn paragraph_tag(
        &self,
        section: &RenderedSection<'_>,
        text: &str,
        range: Range<usize>,
    ) -> &'static str {
        let first =
            range.start + text[range.clone()].len() - text[range.clone()].trim_start().len();
        let format = span_value(&section.formats, first);
        if let Some(level) = format.and_then(|format| format.heading_level)
            && let Some(tag) = level
                .checked_sub(1)
                .and_then(|index| ["h1", "h2", "h3", "h4", "h5", "h6"].get(index as usize))
        {
            return tag;
        }
        let heading = format
            .and_then(|format| format.paragraph_style_identity())
            .and_then(|id| {
                self.project
                    .formatting
                    .styles
                    .iter()
                    .find(|style| style.id == id && style.kind.is_paragraph())
            })
            .map(|style| style.name.to_ascii_lowercase());
        match heading.as_deref() {
            Some("heading" | "heading 1") => "h1",
            Some("heading 2") => "h2",
            Some("heading 3") => "h3",
            Some("heading 4") => "h4",
            Some("heading 5") => "h5",
            Some("heading 6") => "h6",
            _ => self.prose_tag(),
        }
    }

    fn paragraph_style(&mut self, section: &RenderedSection<'_>, start: usize) -> String {
        let Ok(index) = section
            .paragraph_styles
            .binary_search_by_key(&start, |style| style.start)
        else {
            return self.style(self.whitespace_rule());
        };
        let rule = self.paragraph_rule(&section.paragraph_styles[index].format);
        self.style(&rule)
    }

    fn paragraph_rule(&self, format: &crate::rich_text::ParagraphFormat) -> String {
        let mut rule = String::from(self.whitespace_rule());
        let alignment = match format.alignment {
            ParagraphAlignment::Left => "left",
            ParagraphAlignment::Center => "center",
            ParagraphAlignment::Right => "right",
            ParagraphAlignment::Justified => "justify",
        };
        write!(rule, "text-align:{alignment};").unwrap();
        for (property, twips) in [
            ("margin-left", format.left_inset_twips),
            ("text-indent", format.first_line_offset_twips),
            ("margin-top", format.space_before_twips),
            ("margin-bottom", format.space_after_twips),
        ] {
            if twips != 0 {
                write!(rule, "{property}:{}pt;", f64::from(twips) / 20.0).unwrap();
            }
        }
        rule
    }

    fn inline(
        &mut self,
        section: &RenderedSection<'_>,
        text: &str,
        range: Range<usize>,
    ) -> io::Result<()> {
        let mut boundaries = BTreeSet::from([range.start, range.end]);
        for (start, end) in section
            .formats
            .iter()
            .map(|span| (span.range.start, span.range.end))
            .chain(
                section
                    .fonts
                    .iter()
                    .map(|span| (span.range.start, span.range.end)),
            )
            .chain(
                section
                    .links
                    .iter()
                    .map(|link| (link.range.start, link.range.end)),
            )
            .chain(section.annotations.iter().map(|note| (note.end, note.end)))
            .chain(
                section
                    .images
                    .iter()
                    .map(|(position, _)| (*position, *position)),
            )
        {
            boundaries.extend(
                [start, end]
                    .into_iter()
                    .filter(|offset| range.contains(offset)),
            );
        }
        let mut offsets = boundaries.into_iter().peekable();
        let mut open_link = None;
        while let Some(offset) = offsets.next() {
            let inserts = section.annotations.iter().filter(|note| note.end == offset);
            let inserts = inserts.collect::<Vec<_>>();
            let href = offsets.peek().and_then(|_| {
                let link = section
                    .links
                    .iter()
                    .find(|link| link.complete && link.range.contains(&offset))?;
                match &link.target {
                    ReferenceTarget::External(url) if link.target.validate().is_ok() => {
                        Some(url.to_string())
                    }
                    ReferenceTarget::Item(id)
                        if self.settings.web_page.convert_document_links
                            && self.bookmarks.contains(id) =>
                    {
                        Some(format!("#item-{}", id.simple()))
                    }
                    _ => None,
                }
            });
            if open_link.is_some() && (open_link != href || !inserts.is_empty()) {
                self.body.push_str("</a>");
                open_link = None;
            }
            for note in inserts {
                if note.kind == AnnotationKind::InlineAnnotation {
                    write!(self.body, " [{}]", escape(note.body)).unwrap();
                } else {
                    let number = self.notes.len() + 1;
                    self.notes.push((number, note.body.to_owned()));
                    write!(self.body, "<sup><a id=\"note-ref-{number}\" href=\"#note-{number}\">{number}</a></sup>").unwrap();
                }
            }
            if open_link != href {
                if let Some(url) = &href {
                    write!(self.body, "<a href=\"{}\">", escape(url)).unwrap();
                }
                open_link = href;
            }
            for (_, image) in section
                .images
                .iter()
                .filter(|(position, _)| *position == offset)
            {
                self.image(image)?;
            }
            if let Some(&end) = offsets.peek() {
                let content = &text[offset..end];
                let content = content
                    .strip_prefix(crate::rich_text::IMAGE_MARKER)
                    .unwrap_or(content);
                if !content.is_empty() {
                    self.styled_text(section, offset, content);
                }
            }
        }
        Ok(())
    }

    fn styled_text(&mut self, section: &RenderedSection<'_>, offset: usize, text: &str) {
        let format = span_value(&section.formats, offset)
            .copied()
            .unwrap_or_default();
        let font = span_value(&section.fonts, offset);
        self.write_styled_text(text, format, font);
    }

    fn write_styled_text(
        &mut self,
        text: &str,
        format: crate::rich_text::CharacterFormat,
        font: Option<&crate::rich_text::FontFormat>,
    ) {
        let mut rule = String::new();
        if format.underline || format.strikethrough {
            rule.push_str("text-decoration:");
            if format.underline {
                rule.push_str(" underline");
            }
            if format.strikethrough {
                rule.push_str(" line-through");
            }
            rule.push(';');
        }
        for (property, color) in [
            ("color", format.foreground),
            ("background-color", format.highlight),
        ] {
            if let Some(color) = color {
                write!(
                    rule,
                    "{property}:#{:02x}{:02x}{:02x};",
                    color.red, color.green, color.blue
                )
                .unwrap();
            }
        }
        if let Some(font) = font {
            font_rule(&mut rule, font);
        }
        if format.small_caps {
            rule.push_str("font-variant:small-caps;");
        }
        let style = self.style(&rule);
        let tags = [
            (!style.is_empty(), "span"),
            (format.bold, "strong"),
            (format.italic, "em"),
        ];
        for (enabled, tag) in tags {
            if enabled {
                let attribute = if tag == "span" { &style } else { "" };
                write!(self.body, "<{tag}{attribute}>").unwrap();
            }
        }
        write_multiline(&mut self.body, text, self.settings.web_page.document_type);
        for (enabled, tag) in tags.into_iter().rev() {
            if enabled {
                write!(self.body, "</{tag}>").unwrap();
            }
        }
    }

    fn image(&mut self, image: &crate::rich_text::InlineImage) -> io::Result<()> {
        let (name, width, height) = if let Some(data) = self.image_names.get(&image.id) {
            data.clone()
        } else {
            let data = PreparedWordImage::load_in_project(0, image, Some(self.project))?;
            let extension = if data.format == image::ImageFormat::Png {
                "png"
            } else {
                "jpg"
            };
            let name = format!("image-{}.{}", image.id.simple(), extension);
            self.images.push((name.clone(), data.bytes));
            let dimensions = (name, data.width, data.height);
            self.image_names.insert(image.id, dimensions.clone());
            dimensions
        };
        let (_, threshold) = self.settings.web_page_widths();
        let style = if threshold != 0 && width > threshold {
            self.style("width:100%;height:auto;")
        } else {
            String::new()
        };
        let end = self.settings.web_page.document_type.void_end();
        write!(
            self.body,
            "<img src=\"{name}\" alt=\"{}\" width=\"{width}\" height=\"{height}\"{style}{end}",
            escape(&image.name)
        )
        .unwrap();
        Ok(())
    }
}

fn list_tag(kind: ListKind) -> &'static str {
    match kind {
        ListKind::Bullet => "ul",
        ListKind::Numbered(_) => "ol",
    }
}

fn close_lists(output: &mut String, lists: &mut Vec<&str>, depth: usize) {
    while lists.len() > depth {
        writeln!(output, "</li></{}>", lists.pop().unwrap()).unwrap();
    }
}

fn font_rule(rule: &mut String, font: &crate::rich_text::FontFormat) {
    if !font.family.is_empty() {
        rule.push_str("font-family:\"");
        for character in font.family.chars() {
            if character.is_ascii_alphanumeric() || matches!(character, ' ' | '-' | '_') {
                rule.push(character);
            } else {
                write!(rule, "\\{:x} ", u32::from(character)).unwrap();
            }
        }
        rule.push_str("\";");
    }
    if font.half_points > 0 {
        write!(rule, "font-size:{}pt;", f64::from(font.half_points) / 2.0).unwrap();
    }
}

fn span_value<T>(spans: &[crate::rich_text::FormatSpan<T>], offset: usize) -> Option<&T> {
    spans
        .get(spans.partition_point(|span| span.range.end <= offset))
        .filter(|span| span.range.contains(&offset))
        .map(|span| &span.format)
}

fn metadata_list(value: &str) -> String {
    value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn escape(text: &str) -> String {
    let mut html = String::new();
    for ch in text.chars() {
        match ch {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            '\'' => html.push_str("&#39;"),
            _ => html.push(ch),
        }
    }
    html
}

fn write_multiline(html: &mut String, text: &str, document_type: WebPageDocumentType) {
    let mut cursor = 0;
    for line_break in paragraph_breaks(text) {
        html.push_str(&escape(&text[cursor..line_break.start]));
        html.push_str("<br");
        html.push_str(document_type.void_end());
        cursor = line_break.end;
    }
    html.push_str(&escape(&text[cursor..]));
}

pub(super) fn table(renderer: &mut CompileRenderer<'_>, item: &Item, table: &Table) -> String {
    let mut output = String::from("<table><tbody>\n");
    let document_type = renderer.settings.web_page.document_type;
    for row in 0..table.row_count() {
        output.push_str("<tr>");
        let tag = if row == 0 { "th" } else { "td" };
        for (column, span, cell) in visible_cells(table, row) {
            write!(output, "<{tag}").unwrap();
            if span > 1 {
                write!(output, " colspan=\"{span}\"").unwrap();
            }
            if let Some(cell_span) = table.cell_span(row, column).filter(|cell| cell.height > 1) {
                let height = cell_span.height;
                write!(output, " rowspan=\"{height}\"").unwrap();
            }
            output.push('>');
            write_multiline(&mut output, &renderer.render(item, cell), document_type);
            write!(output, "</{tag}>").unwrap();
        }
        output.push_str("</tr>\n");
    }
    output.push_str("</tbody></table>");
    output
}
