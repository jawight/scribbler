use super::text_columns::ColumnLayout;
use super::word_processing::{
    CellAssociations, Image, InsertKind, Section, TitleRole, page_font, page_geometry,
    section_separator,
};
use super::{RunInHeading, RunInTarget};
use crate::rich_text::{
    CharacterFormat, FontFormat, IMAGE_MARKER, ParagraphAlignment, ParagraphFormat, Table,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    io,
    ops::Range,
    path::Path,
};

type TableCursor<'a> = std::iter::Peekable<
    std::iter::Enumerate<std::slice::Iter<'a, super::word_processing::PlacedTable<'a>>>,
>;

const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const OFFICE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub(super) fn write(
    sections: &[Section<'_>],
    default_page_layout: bool,
    layout: Option<&crate::print::PageLayout>,
    destination: &Path,
) -> io::Result<()> {
    let mut document = Document::default();
    for (index, section) in sections.iter().enumerate() {
        if let Some(previous) = index.checked_sub(1).map(|index| &sections[index])
            && let Some(format) = section_separator(previous, section)
        {
            start_paragraph(&mut document.body, Some(format), false);
            document.body.push_str("</w:p>");
        }
        if let Some(columns) = section.column_layout {
            document.columns = Some(columns);
            if !columns.initial {
                document.column_break = Some((document.body.len(), section.page_break_before));
            }
        }
        document.section(section);
    }
    super::docx_package::write(document.parts(default_page_layout, layout), destination)
}

#[derive(Default)]
struct Document {
    body: String,
    relationships: String,
    footnotes: String,
    comments: String,
    media: Vec<(String, Vec<u8>)>,
    relation_count: usize,
    footnote_count: usize,
    comment_count: usize,
    bookmark_count: usize,
    uses_structural_styles: bool,
    columns: Option<ColumnLayout>,
    column_break: Option<(usize, bool)>,
}

#[derive(Clone, Copy)]
enum LinkTarget<'a> {
    Bookmark(&'a str),
    External(usize),
}

impl Document {
    fn parts(
        mut self,
        default_page_layout: bool,
        layout: Option<&crate::print::PageLayout>,
    ) -> Vec<(String, Vec<u8>)> {
        let mut parts = std::mem::take(&mut self.media);
        let mut footer_reference = String::new();
        let mut page_geometry_xml = String::new();
        let mut page_number_start = "";
        if default_page_layout {
            let footer = self.relationship("footer", "footer1.xml", false);
            let _ = write!(
                footer_reference,
                r#"<w:footerReference w:type="default" r:id="rId{footer}"/>"#
            );
            page_geometry_xml.push_str(concat!(
                r#"<w:pgSz w:w="12239" w:h="15840" w:orient="portrait"/>"#,
                r#"<w:pgMar w:top="1439" w:right="1439" w:bottom="1439" w:left="1439" w:header="599" w:footer="579" w:gutter="0"/>"#,
            ));
            page_number_start = r#"<w:pgNumType w:start="1"/>"#;
            add_part(&mut parts, "word/footer1.xml", &page_number_footer());
        }
        // Readers need explicit page geometry to keep both sides of a column
        // transition on the same paper size and margins.
        let fallback_layout = (!default_page_layout && layout.is_none() && self.columns.is_some())
            .then(crate::print::PageLayout::default);
        if let Some(layout) = layout.or(fallback_layout.as_ref()) {
            let (width, height, [top, right, bottom, left]) = page_geometry(layout);
            let orientation = if layout.landscape {
                "landscape"
            } else {
                "portrait"
            };
            let _ = write!(
                page_geometry_xml,
                concat!(
                    r#"<w:pgSz w:w="{width}" w:h="{height}" w:orient="{orientation}"/>"#,
                    r#"<w:pgMar w:top="{top}" w:right="{right}" w:bottom="{bottom}" w:left="{left}" w:header="720" w:footer="720" w:gutter="0"/>"#,
                ),
                width = width,
                height = height,
                orientation = orientation,
                top = top,
                right = right,
                bottom = bottom,
                left = left,
            );
        }
        let mut section_type = "";
        if let Some((boundary, page_break)) = self.column_break {
            let previous = format!(
                r#"<w:sectPr>{footer_reference}{page_geometry_xml}{page_number_start}<w:cols w:num="1"/></w:sectPr>"#
            );
            end_section(&mut self.body, boundary, &previous);
            section_type = if page_break {
                r#"<w:type w:val="nextPage"/>"#
            } else {
                r#"<w:type w:val="continuous"/>"#
            };
            page_number_start = "";
        }
        if self.columns.is_some() || default_page_layout || layout.is_some() {
            let _ = write!(
                self.body,
                "<w:sectPr>{footer_reference}{section_type}{page_geometry_xml}{page_number_start}"
            );
            if let Some(columns) = self.columns {
                let _ = write!(
                    self.body,
                    r#"<w:cols w:num="{}" w:space="{}"/>"#,
                    columns.count, columns.gap_twips,
                );
            }
            self.body.push_str("</w:sectPr>");
        }
        if self.uses_structural_styles || layout.is_some() {
            let font = layout.map_or("Times New Roman", page_font);
            add_part(
                &mut parts,
                "word/styles.xml",
                &styles(font, self.uses_structural_styles),
            );
            self.relationship("styles", "styles.xml", false);
        }
        let document = format!(
            r#"<w:document xmlns:w="{WORD}" xmlns:r="{OFFICE_REL}" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>{}</w:body></w:document>"#,
            self.body,
        );
        add_part(&mut parts, "word/document.xml", &document);
        if !self.footnotes.is_empty() {
            let footnotes = format!(
                r#"<w:footnotes xmlns:w="{WORD}"><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>{}</w:footnotes>"#,
                self.footnotes,
            );
            add_part(&mut parts, "word/footnotes.xml", &footnotes);
            self.relationship("footnotes", "footnotes.xml", false);
        }
        if !self.comments.is_empty() {
            add_part(
                &mut parts,
                "word/comments.xml",
                &format!(
                    r#"<w:comments xmlns:w="{WORD}">{}</w:comments>"#,
                    self.comments
                ),
            );
            self.relationship("comments", "comments.xml", false);
        }
        if !self.relationships.is_empty() {
            let relationships = format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}</Relationships>"#,
                self.relationships,
            );
            add_part(&mut parts, "word/_rels/document.xml.rels", &relationships);
        }
        parts
    }

    fn section(&mut self, section: &Section<'_>) {
        if section.page_break_before && section.column_layout.is_none_or(|columns| columns.initial)
        {
            self.body
                .push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#);
        }
        let text = section.text.filter(|text| {
            !text.is_empty() || !section.inserts.is_empty() || !section.comments.is_empty()
        });
        let mut bookmark = section.bookmark;
        if let Some(title) = section.title.filter(|title| !title.is_empty()) {
            let style = match section.title_role {
                TitleRole::Part => Some("PartTitle"),
                TitleRole::Chapter => Some("ChapterTitle"),
                TitleRole::Standard => None,
            };
            for (line, small_caps) in
                super::heading_lines(title, section.title_small_caps, section.run_in.is_some())
            {
                if let Some(style) = style {
                    self.uses_structural_styles = true;
                    styled_paragraph_start(&mut self.body, style);
                } else {
                    self.body
                        .push_str(r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr>"#);
                }
                self.bookmark(bookmark.take());
                let format = CharacterFormat {
                    bold: style.is_none(),
                    ..Default::default()
                };
                for (text, small_caps) in super::heading_runs(line, &small_caps) {
                    run_with_small_caps(&mut self.body, text, format, true, None, small_caps);
                }
                self.body.push_str("</w:p>");
            }
        } else if section.run_in.is_none() && text.is_none() && bookmark.is_some() {
            self.body.push_str("<w:p>");
            self.bookmark(bookmark.take());
            self.body.push_str("</w:p>");
        }
        if let Some(subtitle) = section.subtitle {
            self.uses_structural_styles = true;
            styled_paragraph_start(&mut self.body, "Subtitle");
            run(
                &mut self.body,
                subtitle,
                CharacterFormat::default(),
                true,
                None,
            );
            self.body.push_str("</w:p>");
        }
        if let Some(synopsis) = section.synopsis.filter(|text| !text.is_empty()) {
            self.extra(
                synopsis,
                section.run_in_for(RunInTarget::Synopsis),
                &mut bookmark,
                None,
            );
        }
        if !section.notes_after_text
            && let Some(notes) = section.notes.filter(|text| !text.is_empty())
        {
            self.extra(
                notes,
                section.run_in_for(RunInTarget::Notes),
                &mut bookmark,
                section.notes_formatting,
            );
        }
        if let Some(text) = text {
            let mut tables = section.tables.iter().enumerate().peekable();
            self.tables_at(section, &mut tables, 0);
            start_paragraph(&mut self.body, section.paragraph_format(0), false);
            let word_bookmark = bookmark.zip(section.bookmark_span);
            if word_bookmark.is_none() {
                self.bookmark(bookmark.take());
            }
            if let Some(heading) = section.run_in_for(RunInTarget::Text) {
                write_run_in(&mut self.body, heading);
                run(
                    &mut self.body,
                    heading.separator(),
                    section.starting_character_format(),
                    false,
                    section.starting_font(),
                );
            }
            self.manuscript(section, text, word_bookmark, Some(&mut tables));
            self.body.push_str("</w:p>");
            self.tables_at(section, &mut tables, text.len());
        } else {
            let mut tables = section.tables.iter().enumerate().peekable();
            self.tables_at(section, &mut tables, 0);
        }
        if section.notes_after_text
            && let Some(notes) = section.notes.filter(|text| !text.is_empty())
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
        start_paragraph(
            &mut self.body,
            sample.and_then(|sample| sample.paragraph.clone()),
            false,
        );
        if let Some(heading) = heading {
            self.bookmark(bookmark.take());
            write_run_in(&mut self.body, heading);
            run(
                &mut self.body,
                heading.separator(),
                CharacterFormat::default(),
                false,
                None,
            );
        }
        run(
            &mut self.body,
            text,
            sample.map_or_else(CharacterFormat::default, |sample| sample.character),
            false,
            sample.and_then(|sample| sample.font.as_ref()),
        );
        self.body.push_str("</w:p>");
    }

    fn tables_at(&mut self, section: &Section<'_>, tables: &mut TableCursor<'_>, offset: usize) {
        while let Some((index, placed)) = tables.next_if(|(_, table)| table.offset <= offset) {
            if let Some(raster) = section.table_rasters.get(index) {
                self.body.push_str("<w:p>");
                self.image(&raster.image(), "png", true);
                self.body.push_str("</w:p>");
            } else {
                self.table(placed.table, section.cell_associations);
            }
        }
    }

    fn table(&mut self, table: &Table, associations: CellAssociations<'_>) {
        self.body
            .push_str(r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblBorders>"#);
        for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            let _ = write!(self.body, r#"<w:{edge} w:val="single" w:sz="4"/>"#);
        }
        self.body.push_str("</w:tblBorders></w:tblPr><w:tblGrid>");
        let fallback = (9_000 / table.column_count()).max(1) as u32;
        let widths = table.column_widths_twips();
        let width_at = |column: usize| {
            widths
                .get(column)
                .copied()
                .filter(|&width| width != 0)
                .unwrap_or(fallback)
        };
        for column in 0..table.column_count() {
            let width = width_at(column);
            let _ = write!(self.body, r#"<w:gridCol w:w="{width}"/>"#);
        }
        self.body.push_str("</w:tblGrid>");
        let mut spans = BTreeMap::new();
        for span in table.horizontal_merges() {
            for row in span.row..span.row + span.height {
                spans.insert((row, span.column), span);
            }
        }
        for (row, cells) in table.rows().iter().enumerate() {
            self.body.push_str("<w:tr>");
            let mut column = 0;
            while column < cells.len() {
                let span = spans.get(&(row, column));
                let span_width = span.map_or(1, |span| span.width);
                let continuation = span.is_some_and(|span| row != span.row);
                self.body.push_str("<w:tc><w:tcPr>");
                let cell_width: u64 = (column..column + span_width)
                    .map(|column| u64::from(width_at(column)))
                    .sum();
                let _ = write!(self.body, r#"<w:tcW w:w="{cell_width}" w:type="dxa"/>"#);
                if span_width > 1 {
                    let _ = write!(self.body, r#"<w:gridSpan w:val="{span_width}"/>"#);
                }
                if continuation {
                    self.body.push_str("<w:vMerge/>");
                } else if span.is_some_and(|span| span.height > 1) {
                    self.body.push_str(r#"<w:vMerge w:val="restart"/>"#);
                }
                if table.is_table_separator_row(row) {
                    self.body.push_str(r#"<w:tcBorders><w:top w:val="nil"/><w:left w:val="nil"/><w:bottom w:val="nil"/><w:right w:val="nil"/></w:tcBorders>"#);
                }
                self.body.push_str("</w:tcPr>");
                if continuation {
                    self.body.push_str("<w:p/>");
                } else {
                    let cell =
                        associations.cell(&cells[column], table.cell_formatting(row, column));
                    let section = cell.section();
                    start_paragraph(&mut self.body, section.paragraph_format(0), true);
                    self.manuscript(&section, &cells[column], None, None);
                    self.body.push_str("</w:p>");
                }
                self.body.push_str("</w:tc>");
                column += span_width;
            }
            self.body.push_str("</w:tr>");
        }
        self.body.push_str("</w:tbl>");
    }

    fn relationship(&mut self, kind: &str, target: &str, external: bool) -> usize {
        self.relation_count += 1;
        let id = self.relation_count;
        let _ = write!(
            self.relationships,
            r#"<Relationship Id="rId{id}" Type="{OFFICE_REL}/{kind}" Target=""#,
        );
        escape_xml(&mut self.relationships, target);
        self.relationships.push('"');
        if external {
            self.relationships.push_str(r#" TargetMode="External""#);
        }
        self.relationships.push_str("/>");
        id
    }

    fn bookmark(&mut self, name: Option<&str>) {
        if let Some(name) = name {
            let id = self.start_bookmark(name);
            self.end_bookmark(id);
        }
    }

    fn start_bookmark(&mut self, name: &str) -> usize {
        self.bookmark_count += 1;
        let id = self.bookmark_count;
        let _ = write!(self.body, r#"<w:bookmarkStart w:id="{id}" w:name=""#);
        escape_xml(&mut self.body, name);
        self.body.push_str(r#""/>"#);
        id
    }

    fn end_bookmark(&mut self, id: usize) {
        let _ = write!(self.body, r#"<w:bookmarkEnd w:id="{id}"/>"#);
    }

    fn manuscript(
        &mut self,
        section: &Section<'_>,
        text: &str,
        bookmark: Option<(&str, &Range<usize>)>,
        mut tables: Option<&mut TableCursor<'_>>,
    ) {
        let mut boundaries = BTreeSet::from([0, text.len()]);
        if let Some((_, range)) = bookmark {
            boundaries.extend([range.start, range.end]);
        }
        for (position, line_break) in text.match_indices(['\r', '\n', '\u{2028}']) {
            boundaries.extend([position, position + line_break.len()]);
        }
        let mut spans: Vec<_> = section
            .spans
            .iter()
            .filter(|span| !span.range.is_empty() && text.get(span.range.clone()).is_some())
            .collect();
        spans.sort_by_key(|span| span.range.start);
        for span in &spans {
            boundaries.extend([span.range.start, span.range.end]);
        }
        let fonts: Vec<_> = section
            .fonts
            .iter()
            .filter(|span| !span.range.is_empty() && text.get(span.range.clone()).is_some())
            .collect();
        for span in &fonts {
            boundaries.extend([span.range.start, span.range.end]);
        }

        let mut links: Vec<_> = section
            .links
            .iter()
            .filter(|link| !link.range.is_empty() && text.get(link.range.clone()).is_some())
            .map(|link| {
                boundaries.extend([link.range.start, link.range.end]);
                let target = if let Some(name) = link.href.strip_prefix('#') {
                    LinkTarget::Bookmark(name)
                } else {
                    LinkTarget::External(self.relationship("hyperlink", link.href, true))
                };
                (&link.range, target)
            })
            .collect();
        links.sort_by_key(|(range, _)| range.start);

        let mut inserts: Vec<_> = section
            .inserts
            .iter()
            .filter(|insert| text.is_char_boundary(insert.offset))
            .collect();
        inserts.sort_by_key(|insert| insert.offset);
        boundaries.extend(inserts.iter().map(|insert| insert.offset));

        let mut images: Vec<_> = section
            .images
            .iter()
            .filter_map(|image| {
                let extension = image_extension(image.format)?;
                if image.width == 0
                    || image.height == 0
                    || image.bytes.is_empty()
                    || !text
                        .get(image.offset..)
                        .is_some_and(|suffix| suffix.starts_with(IMAGE_MARKER))
                {
                    return None;
                }
                boundaries.extend([image.offset, image.offset + IMAGE_MARKER.len_utf8()]);
                Some((image, extension))
            })
            .collect();
        images.sort_by_key(|(image, _)| image.offset);
        images.dedup_by_key(|(image, _)| image.offset);

        let mut comments = Vec::new();
        for comment in section.comments {
            if text.get(comment.range.clone()).is_none() {
                continue;
            }
            self.comment_count += 1;
            let id = self.comment_count;
            let end = if comment.range.is_empty() {
                CommentEdge::Point
            } else {
                CommentEdge::End
            };
            comments.extend([
                (comment.range.start, CommentEdge::Start, id, comment.body),
                (comment.range.end, end, id, comment.body),
            ]);
            boundaries.extend([comment.range.start, comment.range.end]);
        }
        comments.sort_unstable();

        let mut boundaries = boundaries.into_iter().peekable();
        let mut inserts = inserts.into_iter().peekable();
        let mut images = images.into_iter().peekable();
        let mut comments = comments.into_iter().peekable();
        let mut active_link = None;
        let mut bookmark_id = None;
        while let Some(position) = boundaries.next() {
            let line_end = text.as_bytes().get(position);
            let crlf_tail = line_end == Some(&b'\n') && text[..position].ends_with('\r');
            let is_hard_break = match line_end {
                Some(b'\r') => true,
                Some(b'\n') => crlf_tail || section.soft_breaks.binary_search(&position).is_err(),
                _ => false,
            };
            let link = links
                .partition_point(|(range, _)| range.start <= position)
                .checked_sub(1)
                .filter(|&index| links[index].0.contains(&position));
            if active_link.is_some()
                && (active_link != link
                    || is_hard_break
                    || inserts
                        .peek()
                        .is_some_and(|insert| insert.offset == position)
                    || comments.peek().is_some_and(|event| event.0 == position))
            {
                self.body.push_str("</w:hyperlink>");
                active_link = None;
            }
            if bookmark.is_some_and(|(_, range)| position == range.end)
                && let Some(id) = bookmark_id.take()
            {
                self.end_bookmark(id);
            }
            while let Some(insert) = inserts.next_if(|insert| insert.offset == position) {
                match insert.kind {
                    InsertKind::Footnote => self.footnote(insert.body),
                    InsertKind::InlineAnnotation => run(
                        &mut self.body,
                        insert.body,
                        CharacterFormat::default(),
                        false,
                        None,
                    ),
                }
            }
            while let Some((_, edge, id, body)) = comments.next_if(|event| event.0 == position) {
                if edge == CommentEdge::Start {
                    let _ = write!(self.body, r#"<w:commentRangeStart w:id="{id}"/>"#);
                } else {
                    self.comment(id, body);
                }
            }
            let Some(&end) = boundaries.peek() else {
                break;
            };
            if is_hard_break {
                if !crlf_tail {
                    let next_start = position
                        + if line_end == Some(&b'\r')
                            && text.as_bytes().get(position + 1) == Some(&b'\n')
                        {
                            2
                        } else {
                            1
                        };
                    self.body.push_str("</w:p>");
                    if next_start < text.len()
                        && let Some(tables) = tables.as_deref_mut()
                    {
                        self.tables_at(section, tables, next_start);
                    }
                    start_paragraph(
                        &mut self.body,
                        section.paragraph_format(next_start),
                        tables.is_none(),
                    );
                }
                continue;
            }
            if let Some(index) = link
                && active_link.is_none()
            {
                open_link(&mut self.body, links[index].1);
                active_link = link;
            }
            if let Some((name, range)) = bookmark
                && position == range.start
            {
                bookmark_id = Some(self.start_bookmark(name));
            }
            if let Some((image, extension)) = images.next_if(|(image, _)| image.offset == position)
            {
                self.image(image, extension, false);
                continue;
            }
            let format = spans
                .partition_point(|span| span.range.start <= position)
                .checked_sub(1)
                .map(|index| spans[index])
                .filter(|span| span.range.contains(&position))
                .map_or_else(CharacterFormat::default, |span| span.format);
            let font = fonts
                .partition_point(|span| span.range.start <= position)
                .checked_sub(1)
                .map(|index| fonts[index])
                .filter(|span| span.range.contains(&position))
                .map(|span| &span.format);
            run(&mut self.body, &text[position..end], format, false, font);
        }
    }

    fn footnote(&mut self, body: &str) {
        self.footnote_count += 1;
        let id = self.footnote_count;
        let _ = write!(
            self.body,
            r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#
        );
        let _ = write!(
            self.footnotes,
            r#"<w:footnote w:id="{id}"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>"#
        );
        run(
            &mut self.footnotes,
            body,
            CharacterFormat::default(),
            false,
            None,
        );
        self.footnotes.push_str("</w:p></w:footnote>");
    }

    fn comment(&mut self, id: usize, body: &str) {
        let _ = write!(
            self.body,
            r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#
        );
        let _ = write!(self.comments, r#"<w:comment w:id="{id}" w:author="">"#);
        paragraph(&mut self.comments, body);
        self.comments.push_str("</w:comment>");
    }

    fn image(&mut self, image: &Image<'_>, extension: &str, at_72_dpi: bool) {
        let picture_id = self.media.len() + 1;
        let name = format!("image{picture_id}.{extension}");
        let relationship = self.relationship("image", &format!("media/{name}"), false);
        self.media
            .push((format!("word/media/{name}"), image.bytes.to_vec()));
        let width = f64::from(image.width);
        let height = f64::from(image.height);
        let emus = if at_72_dpi {
            12_700.0
        } else {
            9_525_f64.min(5_943_600.0 / width).min(7_772_400.0 / height)
        };
        let cx = (width * emus).round().max(1.0) as u64;
        let cy = (height * emus).round().max(1.0) as u64;
        let _ = write!(
            self.body,
            concat!(
                r#"<w:r><w:drawing><wp:inline><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{picture_id}" name="{name}"/>"#,
                r#"<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic>"#,
                r#"<pic:nvPicPr><pic:cNvPr id="{picture_id}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr>"#,
                r#"<pic:blipFill><a:blip r:embed="rId{relationship}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
                r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>"#,
                r#"</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#,
            ),
            cx = cx,
            cy = cy,
            picture_id = picture_id,
            name = name,
            relationship = relationship
        );
    }
}

// Word stores the ending section's properties on its final paragraph.
fn end_section(body: &mut String, boundary: usize, properties: &str) {
    let previous = &body[..boundary];
    if previous.ends_with("</w:p>")
        && let Some(start) = previous.rfind("<w:p>")
    {
        let start = start + "<w:p>".len();
        if previous[start..].starts_with("<w:pPr>")
            && let Some(end) = previous[start..].find("</w:pPr>")
        {
            body.insert_str(start + end, properties);
        } else {
            body.insert_str(start, &format!("<w:pPr>{properties}</w:pPr>"));
        }
    } else {
        body.insert_str(boundary, &format!("<w:p><w:pPr>{properties}</w:pPr></w:p>"));
    }
}

fn page_number_footer() -> String {
    let mut footer = format!(
        r#"<w:ftr xmlns:w="{WORD}"><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:fldSimple w:instr="PAGE">"#
    );
    run(
        &mut footer,
        "1",
        CharacterFormat::default(),
        false,
        Some(&FontFormat {
            family: "Helvetica".into(),
            half_points: 24,
        }),
    );
    footer.push_str("</w:fldSimple></w:p></w:ftr>");
    footer
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum CommentEdge {
    End,
    Start,
    Point,
}

fn image_extension(format: image::ImageFormat) -> Option<&'static str> {
    match format {
        image::ImageFormat::Png => Some("png"),
        image::ImageFormat::Jpeg => Some("jpg"),
        _ => None,
    }
}

fn add_part(parts: &mut Vec<(String, Vec<u8>)>, name: &str, xml: &str) {
    let header = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
    parts.push((
        name.to_owned(),
        [header.as_bytes(), xml.as_bytes()].concat(),
    ));
}

fn open_link(output: &mut String, target: LinkTarget<'_>) {
    match target {
        LinkTarget::Bookmark(name) => {
            output.push_str(r#"<w:hyperlink w:anchor=""#);
            escape_xml(output, name);
            output.push_str(r#"">"#);
        }
        LinkTarget::External(id) => {
            let _ = write!(output, r#"<w:hyperlink r:id="rId{id}">"#);
        }
    }
}

fn styles(font: &str, structural: bool) -> String {
    let mut output = format!(
        r#"<w:styles xmlns:w="{WORD}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/></w:rPr></w:rPrDefault></w:docDefaults>"#,
    );
    if structural {
        output.push_str(concat!(
            r#"<w:style w:type="paragraph" w:styleId="PartTitle"><w:name w:val="Part Title"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="40"/></w:rPr></w:style>"#,
            r#"<w:style w:type="paragraph" w:styleId="ChapterTitle"><w:name w:val="Chapter Title"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>"#,
            r#"<w:style w:type="paragraph" w:styleId="Subtitle"><w:name w:val="Subtitle"/><w:qFormat/><w:pPr><w:keepNext/></w:pPr><w:rPr><w:i/><w:sz w:val="26"/></w:rPr></w:style>"#,
        ));
    }
    output.push_str("</w:styles>");
    output
}

fn styled_paragraph_start(output: &mut String, style: &str) {
    let _ = write!(output, r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>"#);
}

fn write_run_in(output: &mut String, heading: &RunInHeading) {
    let format = CharacterFormat {
        bold: true,
        ..Default::default()
    };
    for (text, small_caps) in super::heading_runs(&heading.line, &heading.small_caps) {
        run_with_small_caps(output, text, format, true, None, small_caps);
    }
}

fn paragraph(output: &mut String, text: &str) {
    output.push_str("<w:p>");
    run(output, text, CharacterFormat::default(), false, None);
    output.push_str("</w:p>");
}

fn start_paragraph(output: &mut String, format: Option<ParagraphFormat>, in_cell: bool) {
    output.push_str("<w:p>");
    let Some(format) = format else {
        return;
    };
    output.push_str("<w:pPr>");
    let line_height = if in_cell {
        format
            .fixed_line_height_twips
            .map(|height| (height, "exact"))
            .or_else(|| {
                format
                    .minimum_line_height_twips
                    .map(|height| (height, "atLeast"))
            })
    } else {
        None
    };
    if format.space_before_twips > 0 || format.space_after_twips > 0 || line_height.is_some() {
        output.push_str("<w:spacing");
        if format.space_before_twips > 0 {
            let _ = write!(output, r#" w:before="{}""#, format.space_before_twips);
        }
        if format.space_after_twips > 0 {
            let _ = write!(output, r#" w:after="{}""#, format.space_after_twips);
        }
        if let Some((height, rule)) = line_height {
            let _ = write!(output, r#" w:line="{height}" w:lineRule="{rule}""#);
        }
        output.push_str("/>");
    }
    let _ = write!(output, r#"<w:ind w:left="{}""#, format.left_inset_twips);
    match format.first_line_offset_twips {
        offset if offset > 0 => {
            let _ = write!(output, r#" w:firstLine="{offset}""#);
        }
        offset if offset < 0 => {
            let _ = write!(output, r#" w:hanging="{}""#, offset.unsigned_abs());
        }
        _ => {}
    }
    let alignment = match format.alignment {
        ParagraphAlignment::Left => "left",
        ParagraphAlignment::Center => "center",
        ParagraphAlignment::Right => "right",
        ParagraphAlignment::Justified => "both",
    };
    let _ = write!(output, r#"/><w:jc w:val="{alignment}"/></w:pPr>"#);
}

fn run(
    output: &mut String,
    text: &str,
    format: CharacterFormat,
    heading: bool,
    font: Option<&FontFormat>,
) {
    run_with_small_caps(output, text, format, heading, font, format.small_caps);
}

fn run_with_small_caps(
    output: &mut String,
    text: &str,
    format: CharacterFormat,
    heading: bool,
    font: Option<&FontFormat>,
    small_caps: bool,
) {
    if text.is_empty() {
        return;
    }
    output.push_str("<w:r>");
    if format != CharacterFormat::default() || heading || font.is_some() || small_caps {
        output.push_str("<w:rPr>");
        if let Some(font) = font {
            output.push_str("<w:rFonts");
            for attribute in ["ascii", "hAnsi", "eastAsia", "cs"] {
                let _ = write!(output, " w:{attribute}=\"");
                escape_xml(output, &font.family);
                output.push('"');
            }
            output.push_str("/>");
        }
        if format.bold {
            output.push_str("<w:b/>");
        }
        if format.italic {
            output.push_str("<w:i/>");
        }
        if small_caps {
            output.push_str("<w:smallCaps/>");
        }
        if format.strikethrough {
            output.push_str("<w:strike/>");
        }
        if let Some(color) = format.foreground {
            let _ = write!(
                output,
                r#"<w:color w:val="{:02X}{:02X}{:02X}"/>"#,
                color.red, color.green, color.blue
            );
        }
        if heading {
            output.push_str(r#"<w:sz w:val="32"/>"#);
        } else if let Some(font) = font.filter(|font| font.half_points > 0) {
            let _ = write!(
                output,
                r#"<w:sz w:val="{}"/><w:szCs w:val="{}"/>"#,
                font.half_points, font.half_points
            );
        }
        if format.underline {
            output.push_str(r#"<w:u w:val="single"/>"#);
        }
        if let Some(color) = format.highlight {
            let _ = write!(
                output,
                r#"<w:shd w:val="clear" w:fill="{:02X}{:02X}{:02X}"/>"#,
                color.red, color.green, color.blue
            );
        }
        output.push_str("</w:rPr>");
    }
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\r' | '\n' | '\t' | '\u{2028}' => {
                text_node(output, &text[start..index]);
                output.push_str(if ch == '\t' { "<w:tab/>" } else { "<w:br/>" });
                start = if ch == '\r'
                    && let Some(&(next, '\n')) = chars.peek()
                {
                    chars.next();
                    next + 1
                } else {
                    index + ch.len_utf8()
                };
            }
            _ => {}
        }
    }
    text_node(output, &text[start..]);
    output.push_str("</w:r>");
}

fn text_node(output: &mut String, text: &str) {
    if !text.is_empty() {
        output.push_str(r#"<w:t xml:space="preserve">"#);
        escape_xml(output, text);
        output.push_str("</w:t>");
    }
}

fn escape_xml(output: &mut String, value: &str) {
    for ch in value.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\t' => output.push_str("&#9;"),
            '\n' => output.push_str("&#10;"),
            '\r' => output.push_str("&#13;"),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => output.push(ch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compile::word_processing::{Comment, Insert, Link},
        rich_text::{FormatSpan, TextColor},
    };

    fn section(text: &str) -> Section<'_> {
        Section::plain(text)
    }

    fn xml<'a>(parts: &'a [(String, Vec<u8>)], name: &str) -> &'a str {
        let bytes = &parts.iter().find(|(path, _)| path == name).unwrap().1;
        std::str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn docx_preserves_editor_soft_breaks_and_unicode_line_separators() {
        let mut document = Document::default();
        document.section(&Section {
            soft_breaks: &["Café".len()],
            ..section("Café\nSecond\u{2028}Third\r\nFourth\nFifth\rSixth")
        });
        let parts = document.parts(false, None);
        let main = xml(&parts, "word/document.xml");
        assert_eq!(main.matches("<w:p>").count(), 4);
        assert_eq!(main.matches("<w:br/>").count(), 2);
        assert!(main.contains("Café</w:t></w:r><w:r><w:br/></w:r>"));
        assert!(main.contains("Second</w:t></w:r><w:r><w:br/></w:r>"));
        assert!(main.contains("Third</w:t></w:r></w:p><w:p>"));
        assert!(main.contains("Fourth</w:t></w:r></w:p><w:p>"));
        assert!(main.contains("Fifth</w:t></w:r></w:p><w:p>"));
    }

    #[test]
    fn docx_serializes_formatted_paragraphs_links_and_native_notes() {
        let text = "é\u{fffc}x\r\n😀";
        let marker = "é".len();
        let marker_end = marker + IMAGE_MARKER.len_utf8();
        let mut document = Document::default();
        document.section(&Section {
            title: Some("Heading & title"),
            bookmark: Some("here"),
            spans: &[FormatSpan {
                range: 0..text.len(),
                format: CharacterFormat {
                    bold: true,
                    italic: true,
                    underline: true,
                    strikethrough: true,
                    foreground: Some(TextColor::rgb(1, 2, 3)),
                    highlight: Some(TextColor::rgb(240, 230, 100)),
                    ..Default::default()
                },
            }],
            links: &[
                Link {
                    range: 0..marker_end,
                    href: "#here",
                },
                Link {
                    range: marker_end..marker_end + 1,
                    href: "https://example.test/?a=b&c=d",
                },
            ],
            images: &[Image {
                offset: marker,
                bytes: &[0x89, b'P', b'N', b'G'],
                format: image::ImageFormat::Png,
                width: 1280,
                height: 640,
            }],
            inserts: &[Insert {
                offset: marker_end,
                body: "Detail <footnote>",
                kind: InsertKind::Footnote,
            }],
            comments: &[
                Comment {
                    range: 0..marker,
                    body: "Range comment",
                },
                Comment {
                    range: text.len()..text.len(),
                    body: "Point comment",
                },
            ],
            ..section(text)
        });
        let parts = document.parts(false, None);
        let main = xml(&parts, "word/document.xml");
        assert!(main.contains(r#"<w:outlineLvl w:val="0"/>"#));
        assert!(main.contains("Heading &amp; title"));
        assert!(main.contains(r#"<w:bookmarkStart w:id="1" w:name="here"/>"#));
        assert!(main.contains(r#"<w:hyperlink w:anchor="here"><w:r><w:drawing>"#));
        assert!(main.contains(r#"<wp:extent cx="5943600" cy="2971800"/>"#));
        assert!(!main.contains(IMAGE_MARKER));
        assert!(main.contains("</w:hyperlink></w:p><w:p>"));
        assert!(main.contains("<w:b/><w:i/><w:strike/>"));
        assert!(main.contains(r#"<w:u w:val="single"/><w:shd w:val="clear" w:fill="F0E664"/>"#));
        assert!(main.contains(r#"<w:footnoteReference w:id="1"/>"#));
        assert!(main.contains(r#"<w:commentRangeStart w:id="2"/><w:commentRangeEnd w:id="2"/>"#));
        assert!(xml(&parts, "word/footnotes.xml").contains("Detail &lt;footnote&gt;"));
        assert!(xml(&parts, "word/comments.xml").contains("Point comment"));
        let relationships = xml(&parts, "word/_rels/document.xml.rels");
        assert!(
            relationships
                .contains(r#"Target="https://example.test/?a=b&amp;c=d" TargetMode="External""#)
        );
        assert!(relationships.contains(r#"Target="media/image1.png""#));
        assert!(parts.iter().any(
            |(path, data)| path == "word/media/image1.png" && data == &[0x89, b'P', b'N', b'G']
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn docx_apple_importer_reads_unicode_and_hard_paragraphs() {
        let path = std::env::temp_dir().join(format!("scribbler-{}.docx", uuid::Uuid::new_v4()));
        write(
            &[Section {
                title: Some("Heading"),
                ..section("Café 😀\r\nNext\tline")
            }],
            false,
            None,
            &path,
        )
        .unwrap();
        let imported = std::process::Command::new("/usr/bin/textutil")
            .args(["-convert", "txt", "-stdout"])
            .arg(&path)
            .output();
        std::fs::remove_file(path).unwrap();
        let imported = imported.unwrap();
        assert!(imported.status.success());
        assert_eq!(
            String::from_utf8(imported.stdout).unwrap().trim_end(),
            "Heading\nCafé 😀\nNext\tline"
        );
    }
}

#[cfg(test)]
mod styled_table_tests;
