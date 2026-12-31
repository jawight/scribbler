pub(super) mod comment_export;

use super::rtfd::{Document, RtfdEndnotePlacement};
use super::word_processing::{
    CellAssociations, Image, Insert, InsertKind, PlacedTable, Section, TitleRole, page_font,
    page_geometry, section_separator,
};
use super::{RunInHeading, RunInTarget};
use crate::rich_text::{
    CharacterFormat, IMAGE_MARKER, ParagraphAlignment, ParagraphFormat, RichText, Table, TextColor,
    paragraph_breaks,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    io,
    path::Path,
};
pub(super) fn write(
    sections: &[Section<'_>],
    default_footer: bool,
    layout: Option<&crate::print::PageLayout>,
    library: &[crate::rich_text::NamedStyle],
    destination: &Path,
) -> io::Result<()> {
    let run_in_styles = sections
        .iter()
        .filter(|section| section.run_in_for(RunInTarget::Text).is_some())
        .filter_map(|section| {
            section
                .starting_character_format()
                .paragraph_style_identity()
        })
        .collect::<BTreeSet<_>>();
    let library = library
        .iter()
        .filter(|style| run_in_styles.contains(&style.id))
        .cloned()
        .collect::<Vec<_>>();
    let output = document_with_styles(
        sections,
        &library,
        None,
        default_footer,
        layout,
        None,
        false,
    );
    crate::writing::write_output(output.as_bytes(), destination)
}

#[cfg(target_os = "macos")]
pub(super) fn raster_source(
    table: &Table,
    layout: Option<&crate::print::PageLayout>,
) -> (String, f64) {
    let placements = [PlacedTable { offset: 0, table }];
    let section = Section {
        tables: &placements,
        ..Section::plain("")
    };
    let fallback_width = layout.map_or(9_360, |layout| {
        let (width, _, [_, right, _, left]) = page_geometry(layout);
        width.saturating_sub(right + left)
    });
    let width: u64 = column_widths(table, fallback_width).sum();
    (
        document_with_styles(&[section], &[], None, false, layout, None, true),
        width as f64 / 20.0,
    )
}

pub fn encode_sync_rtf(
    text: &str,
    rich: Option<&crate::rich_text::RichText>,
    project: Option<&crate::project::Project>,
    omit_style_identities: bool,
) -> io::Result<Vec<u8>> {
    use super::{
        PreparedWordImage,
        word_processing::{Comment, Link},
    };
    use crate::{
        organization::ReferenceTarget,
        rich_text::{AnnotationKind, RichText},
    };

    let rich = rich.into_iter();
    let links: Vec<_> = rich
        .clone()
        .flat_map(RichText::links)
        .filter_map(|link| {
            let href = match &link.target {
                ReferenceTarget::External(href) if link.target.validate().is_ok() => href.clone(),
                ReferenceTarget::Item(id) => {
                    let project = project?;
                    project.get(*id)?;
                    format!("scribbler-sync://{}/{id}", project.id)
                }
                _ => return None,
            };
            Some((link.range.clone(), href))
        })
        .collect();
    let links: Vec<_> = links
        .iter()
        .map(|(range, href)| Link {
            range: range.clone(),
            href,
        })
        .collect();
    let comments: Vec<_> = rich
        .clone()
        .flat_map(RichText::annotations)
        .filter(|annotation| annotation.kind == AnnotationKind::Comment)
        .map(|annotation| Comment {
            range: annotation.range.clone(),
            body: &annotation.body,
        })
        .collect();
    let prepared = rich
        .clone()
        .flat_map(RichText::images)
        .filter(|image| image.is_anchored_in(text))
        .map(|image| PreparedWordImage::load_in_project(image.anchor, image, project))
        .collect::<io::Result<Vec<_>>>()?;
    let images: Vec<_> = prepared
        .iter()
        .map(|image| Image {
            offset: image.offset,
            bytes: &image.bytes,
            format: image.format,
            width: image.width,
            height: image.height,
        })
        .collect();
    let rich = rich.into_iter().next();
    let sections = [Section {
        title: None,
        title_role: TitleRole::Standard,
        title_small_caps: &[],
        run_in: None,
        subtitle: None,
        page_break_before: false,
        column_layout: None,
        text: Some(text),
        synopsis: None,
        notes: None,
        notes_formatting: None,
        notes_after_text: false,
        default_body_separator: false,
        spans: rich.map_or(&[], RichText::spans),
        paragraph_styles: rich.map_or(&[], RichText::paragraph_styles),
        fonts: rich.map_or(&[], RichText::fonts),
        soft_breaks: rich.map_or(&[], RichText::soft_breaks),
        links: &links,
        inserts: &[],
        comments: &comments,
        bookmark: None,
        bookmark_span: None,
        images: &images,
        tables: &[],
        table_rasters: &[],
        cell_associations: CellAssociations::default(),
    }];
    let styles: &[crate::rich_text::NamedStyle] = if omit_style_identities {
        &[][..]
    } else {
        project.map_or(&[], |project| project.formatting.styles.as_slice())
    };
    Ok(document_with_styles(
        &sections,
        styles,
        project.map(|project| project.id),
        false,
        None,
        None,
        false,
    )
    .into_bytes())
}

#[cfg(test)]
fn document(sections: &[Section<'_>]) -> String {
    document_with_styles(sections, &[], None, false, None, None, false)
}

pub(super) fn package_document<'a>(
    sections: &[Section<'a>],
    default_footer: bool,
    layout: Option<&crate::print::PageLayout>,
    document: &Document<'_>,
    assets: &mut Vec<(String, &'a [u8])>,
) -> String {
    document_with_styles(
        sections,
        &[],
        None,
        default_footer,
        layout,
        Some(Package {
            document,
            assets,
            notes: Vec::new(),
            breaks: Vec::new(),
        }),
        false,
    )
}

struct Package<'a, 'b, 'c> {
    document: &'b Document<'c>,
    assets: &'b mut Vec<(String, &'a [u8])>,
    notes: Vec<(usize, &'a str)>,
    breaks: Vec<(usize, usize)>,
}

fn document_with_styles<'a>(
    sections: &[Section<'a>],
    library: &[crate::rich_text::NamedStyle],
    project_id: Option<uuid::Uuid>,
    default_footer: bool,
    layout: Option<&crate::print::PageLayout>,
    mut package: Option<Package<'a, '_, '_>>,
    raster_grid: bool,
) -> String {
    let used_styles: BTreeSet<_> = sections
        .iter()
        .flat_map(|section| section.spans)
        .flat_map(|span| [span.format.named_style, span.format.paragraph_named_style])
        .flatten()
        .collect();
    let styles: Vec<_> = library
        .iter()
        .filter(|style| used_styles.contains(&style.id))
        .collect();
    let cell_formats = || {
        sections
            .iter()
            .flat_map(|section| section.tables)
            .flat_map(|placed| {
                placed
                    .table
                    .rows()
                    .iter()
                    .enumerate()
                    .flat_map(move |(row, cells)| {
                        (0..cells.len())
                            .filter_map(move |column| placed.table.cell_formatting(row, column))
                    })
            })
    };
    let colors: Vec<_> = sections
        .iter()
        .flat_map(|section| section.spans)
        .chain(cell_formats().flat_map(RichText::spans))
        .flat_map(|span| [span.format.foreground, span.format.highlight])
        .flatten()
        .chain(
            sections
                .iter()
                .filter_map(|section| section.notes_formatting?.character.foreground),
        )
        .map(rgb)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut output = String::from("{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n");
    if let Some(package) = &package {
        output.push_str("\\cocoartf2822\n{\\info");
        for (control, value) in [
            ("title", package.document.title),
            ("author", package.document.author),
            ("keywords", &package.document.metadata.keywords),
            ("subject", &package.document.metadata.subjects),
        ] {
            if !value.trim().is_empty() {
                let _ = write!(output, "{{\\{control} ");
                escape(&mut output, value);
                output.push('}');
            }
        }
        output.push_str("}\n");
    }
    let mut table_width = 9_360;
    if let Some(layout) = layout {
        let (width, height, [top, right, bottom, left]) = page_geometry(layout);
        table_width = width.saturating_sub(left + right);
        let _ = writeln!(
            output,
            r"\paperw{width}\paperh{height}\margl{left}\margr{right}\margt{top}\margb{bottom}"
        );
        if layout.landscape {
            output.push_str("\\landscape\n");
        }
    }
    let default_family = layout.map_or("Times New Roman", page_font);
    let mut fonts = BTreeMap::from([(default_family, 0)]);
    for font in sections
        .iter()
        .flat_map(|section| section.fonts)
        .chain(cell_formats().flat_map(RichText::fonts))
    {
        let index = fonts.len();
        fonts.entry(font.format.family.as_str()).or_insert(index);
    }
    for font in sections
        .iter()
        .filter_map(|section| section.notes_formatting?.font.as_ref())
    {
        let index = fonts.len();
        fonts.entry(font.family.as_str()).or_insert(index);
    }
    let footer_font = default_footer.then(|| {
        let index = fonts.len();
        *fonts.entry("Helvetica").or_insert(index)
    });
    let family_class = match default_family {
        "Courier New" => "fmodern",
        "Arial" => "fswiss",
        _ => "froman",
    };
    let _ = write!(
        output,
        r"{{\fonttbl{{\f0\{family_class} {default_family};}}"
    );
    for (&family, &index) in fonts.iter().filter(|(_, index)| **index != 0) {
        let _ = write!(output, "{{\\f{index}\\fnil ");
        escape(&mut output, &family.replace([';', '\r', '\n'], " "));
        output.push_str(";}");
    }
    output.push_str("}\n{\\colortbl;");
    for [red, green, blue] in &colors {
        let _ = write!(output, "\\red{red}\\green{green}\\blue{blue};");
    }
    output.push_str("}\n");
    if !styles.is_empty() {
        if let Some(project_id) = project_id {
            let _ = writeln!(output, "{{\\*\\scribblersync {project_id}}}");
        }
        output.push_str("{\\stylesheet");
        for (index, style) in styles.iter().enumerate() {
            if style.kind.is_paragraph()
                && sections.iter().any(|section| {
                    section.run_in_for(RunInTarget::Text).is_some()
                        && section
                            .starting_character_format()
                            .paragraph_style_identity()
                            == Some(style.id)
                })
            {
                let _ = write!(output, "{{\\s{} ", index + 1);
                escape(&mut output, &style.name.replace(';', " "));
                output.push_str(";}");
            }
            let _ = write!(output, "{{\\*\\cs{}\\additive ", index + 1);
            escape(&mut output, &style.name.replace(';', " "));
            let _ = write!(output, ";{{\\*\\scribblerstyle {}}}}}", style.id);
        }
        output.push_str("}\n");
    }
    if let Some(font) = footer_font {
        let _ = writeln!(
            output,
            r"\pgnstart1{{\footer\pard\plain\qc\f{font}\fs24 {{\field{{\*\fldinst PAGE}}{{\fldrslt 1}}}}}}"
        );
    }

    if let Some(columns) = sections
        .iter()
        .filter_map(|section| section.column_layout)
        .find(|columns| columns.initial)
    {
        let _ = writeln!(output, r"\cols{}\colsx{}", columns.count, columns.gap_twips);
    }
    let mut block = BlockEnd::Start;
    let mut comment_count = 0;
    for (index, section) in sections.iter().enumerate() {
        if let Some(previous) = index.checked_sub(1).map(|index| &sections[index])
            && block == BlockEnd::Paragraph
            && let Some(format) = section_separator(previous, section)
        {
            output.push_str("\\par\n");
            write_paragraph_format(&mut output, format);
        }
        if let Some(columns) = section.column_layout.filter(|columns| !columns.initial) {
            if block == BlockEnd::Paragraph {
                output.push_str("\\par\n");
            }
            let break_kind = if section.page_break_before {
                "sbkpage"
            } else {
                "sbknone"
            };
            let _ = writeln!(
                output,
                r"\sect\sectd\{break_kind}\cols{}\colsx{}",
                columns.count, columns.gap_twips
            );
            block = BlockEnd::Start;
        } else if section.page_break_before && block != BlockEnd::Start {
            if let Some(package) = &mut package {
                package.breaks.push((package.notes.len(), output.len()));
            }
            if block == BlockEnd::Paragraph {
                output.push_str("\\par\n\\page\n");
            } else {
                output.push_str("\\pard\\page\n");
            }
            block = BlockEnd::Start;
        }
        let text = section.text.filter(|text| {
            !text.is_empty()
                || !section.inserts.is_empty()
                || !section.comments.is_empty()
                || !section.tables.is_empty()
        });
        let mut bookmark = section.bookmark;
        if let Some(title) = section.title.filter(|title| !title.is_empty()) {
            for (line, small_caps) in
                super::heading_lines(title, section.title_small_caps, section.run_in.is_some())
            {
                start_paragraph(&mut output, &mut block, true);
                write_bookmark(&mut output, bookmark.take());
                write_heading_runs(&mut output, line, &small_caps);
            }
        } else if section.run_in.is_none() && text.is_none() && bookmark.is_some() {
            start_paragraph(&mut output, &mut block, false);
            write_bookmark(&mut output, bookmark.take());
        }
        let run_in = |target| section.run_in.filter(|heading| heading.target == target);
        paragraph(
            &mut output,
            &mut block,
            section.synopsis,
            run_in(RunInTarget::Synopsis),
            &mut bookmark,
        );
        if !section.notes_after_text {
            notes_paragraph(
                &mut output,
                &mut block,
                section,
                &fonts,
                &colors,
                &mut bookmark,
            );
        }
        if let Some(text) = text {
            if !section
                .tables
                .first()
                .is_some_and(|table| table.offset == 0)
                || (text.is_empty()
                    && (!section.inserts.is_empty() || !section.comments.is_empty()))
            {
                start_paragraph(&mut output, &mut block, false);
            }
            if section.bookmark_span.is_none() {
                write_bookmark(&mut output, bookmark);
            }
            body(
                &mut output,
                section,
                &BodyStyleTables {
                    colors: &colors,
                    styles: &styles,
                    fonts: &fonts,
                    table_width,
                    raster_grid,
                    cell_associations: section.cell_associations,
                },
                &mut comment_count,
                index,
                package.as_mut(),
                &mut block,
            );
        }
        if section.notes_after_text {
            notes_paragraph(
                &mut output,
                &mut block,
                section,
                &fonts,
                &colors,
                &mut bookmark,
            );
        }
    }
    if let Some(package) = package {
        write_endnotes(&mut output, package);
    }
    output.push('}');
    output
}

fn write_endnotes(output: &mut String, package: Package<'_, '_, '_>) {
    use RtfdEndnotePlacement::*;
    let document = package.document;
    let marker = output.find(document.marker);
    let end = (package.notes.len(), output.len());
    let placements = if let Some(marker) = marker {
        vec![(end.0, marker)]
    } else {
        match document.endnotes.placement {
            DocumentEnd => vec![end],
            BeforePageBreaks => package.breaks.into_iter().chain([end]).collect(),
            BeforeLastPageBreak => vec![(
                end.0,
                package.breaks.last().map_or(end.1, |(_, offset)| *offset),
            )],
        }
    };
    let mut start = 0;
    let mut additions = Vec::new();
    for (note_end, offset) in placements {
        let mut notes = String::new();
        let mut previous_section = None;
        if start != note_end && document.endnotes.separator {
            notes.push_str(r"\par\pard\plain\f0\fs20 ");
            escape(&mut notes, "────────");
        }
        for (index, &(section, body)) in package.notes[start..note_end].iter().enumerate() {
            if document.endnotes.section_headings && previous_section != Some(section) {
                notes.push_str(r"\par\pard\plain\f0\fs20\b ");
                escape(&mut notes, document.section_titles[section]);
            }
            previous_section = Some(section);
            let spacing = if document.endnotes.single_spacing {
                240
            } else {
                360
            };
            let number = start + index + 1;
            let _ = write!(
                notes,
                r"\par\pard\plain\f0\fs20\sl{spacing}\slmult1 {number}. "
            );
            escape(&mut notes, body);
        }
        if !notes.is_empty() {
            notes.insert(0, '{');
            if marker.is_some() {
                notes.push_str(r"\par ");
            }
            notes.push('}');
        }
        additions.push((offset, notes));
        start = note_end;
    }
    for (offset, notes) in additions.into_iter().rev() {
        let length = marker.map_or(0, |_| document.marker.len());
        output.replace_range(offset..offset + length, &notes);
    }
}

fn write_heading_runs(output: &mut String, title: &str, small_caps: &[std::ops::Range<usize>]) {
    for (text, small_caps) in super::heading_runs(title, small_caps) {
        if small_caps {
            output.push_str(r"{\scaps ");
        }
        escape(output, text);
        if small_caps {
            output.push('}');
        }
    }
}

fn write_run_in(output: &mut String, heading: &RunInHeading) {
    output.push_str(r"{\f0\fs32\b ");
    write_heading_runs(output, &heading.line, &heading.small_caps);
    output.push('}');
}

fn notes_paragraph<'a>(
    output: &mut String,
    block: &mut BlockEnd,
    section: &Section<'a>,
    fonts: &BTreeMap<&str, usize>,
    colors: &[[u8; 3]],
    bookmark: &mut Option<&'a str>,
) {
    let heading = section.run_in_for(RunInTarget::Notes);
    let Some(sample) = section.notes_formatting else {
        paragraph(output, block, section.notes, heading, bookmark);
        return;
    };
    let Some(notes) = section.notes.filter(|text| !text.is_empty()) else {
        return;
    };
    start_paragraph(output, block, false);
    if let Some(format) = &sample.paragraph {
        write_paragraph_format(output, format.clone());
    }
    if let Some(heading) = heading {
        write_bookmark(output, bookmark.take());
        write_run_in(output, heading);
        output.push_str(heading.separator());
    }
    let font = sample
        .font
        .as_ref()
        .map(|font| (fonts[font.family.as_str()], font.half_points));
    if sample.character == CharacterFormat::default() {
        if let Some((family, size)) = font {
            let _ = write!(output, r"\f{family}\fs{size} ");
        }
        escape(output, notes);
    } else {
        formatted(output, notes, sample.character, font, colors, &[]);
    }
}

fn paragraph(
    output: &mut String,
    block: &mut BlockEnd,
    text: Option<&str>,
    run_in: Option<&RunInHeading>,
    bookmark: &mut Option<&str>,
) {
    if let Some(text) = text.filter(|text| !text.is_empty()) {
        start_paragraph(output, block, false);
        if let Some(heading) = run_in {
            write_bookmark(output, bookmark.take());
            write_run_in(output, heading);
            output.push_str(heading.separator());
        }
        escape(output, text);
    }
}

fn write_bookmark(output: &mut String, bookmark: Option<&str>) {
    if let Some(bookmark) = bookmark {
        write_bookmark_edge(output, bookmark, true);
        write_bookmark_edge(output, bookmark, false);
    }
}

fn write_bookmark_edge(output: &mut String, bookmark: &str, start: bool) {
    output.push_str(if start {
        r"{\*\bkmkstart "
    } else {
        r"{\*\bkmkend "
    });
    escape(output, bookmark);
    output.push('}');
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockEnd {
    Start,
    Paragraph,
    Table,
    Cell,
}

fn start_paragraph(output: &mut String, block: &mut BlockEnd, heading: bool) {
    if *block == BlockEnd::Paragraph {
        output.push_str("\\par\n");
    }
    *block = BlockEnd::Paragraph;
    if heading {
        output.push_str("\\pard\\plain\\f0\\fs32\\b\\outlinelevel0 ");
    } else {
        output.push_str("\\pard\\plain\\f0\\fs24 ");
    }
}

fn write_paragraph_format(output: &mut String, format: ParagraphFormat) {
    write_paragraph_properties(output, format, "");
}

fn write_paragraph_properties(output: &mut String, format: ParagraphFormat, controls: &str) {
    let alignment = match format.alignment {
        ParagraphAlignment::Left => r"\ql",
        ParagraphAlignment::Center => r"\qc",
        ParagraphAlignment::Right => r"\qr",
        ParagraphAlignment::Justified => r"\qj",
    };
    let _ = write!(
        output,
        r"\pard{controls}{alignment}\li{}\fi{}\sb{}\sa{}",
        format.left_inset_twips,
        format.first_line_offset_twips,
        format.space_before_twips,
        format.space_after_twips,
    );
    if !controls.is_empty() {
        if let Some(height) = format.fixed_line_height_twips {
            let _ = write!(output, r"\sl{}\slmult0", height.saturating_neg());
        } else if let Some(height) = format.minimum_line_height_twips {
            let _ = write!(output, r"\sl{height}\slmult0");
        }
    }
    output.push(' ');
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum CommentBoundary {
    End,
    Start,
    EndPoint,
}

struct BodyStyleTables<'a> {
    colors: &'a [[u8; 3]],
    styles: &'a [&'a crate::rich_text::NamedStyle],
    fonts: &'a BTreeMap<&'a str, usize>,
    table_width: u32,
    raster_grid: bool,
    cell_associations: CellAssociations<'a>,
}

fn body<'a>(
    output: &mut String,
    section: &Section<'a>,
    tables: &BodyStyleTables<'_>,
    comment_count: &mut usize,
    section_index: usize,
    mut package: Option<&mut Package<'a, '_, '_>>,
    block: &mut BlockEnd,
) {
    let BodyStyleTables {
        colors,
        styles,
        fonts,
        ..
    } = *tables;
    let comment_base = *comment_count;
    *comment_count += section.comments.len();
    let in_cell = *block == BlockEnd::Cell;
    let text = section.text.unwrap_or_default();
    let mut boundaries = BTreeSet::from([0, text.len()]);
    let page_breaks: BTreeSet<_> = if package.is_some() {
        text.match_indices(crate::print::MANUSCRIPT_PAGE_BREAK)
            .map(|(offset, _)| offset)
            .collect()
    } else {
        BTreeSet::new()
    };
    for &offset in &page_breaks {
        boundaries.extend([offset, offset + crate::print::MANUSCRIPT_PAGE_BREAK.len()]);
    }
    let bookmark = section.bookmark.zip(section.bookmark_span);
    if let Some((_, range)) = bookmark {
        boundaries.extend([range.start, range.end]);
    }
    let mut spans: Vec<_> = section
        .spans
        .iter()
        .filter(|span| !span.range.is_empty() && text.get(span.range.clone()).is_some())
        .collect();
    spans.sort_by_key(|span| span.range.start);
    let mut links: Vec<_> = section
        .links
        .iter()
        .filter(|link| !link.range.is_empty() && text.get(link.range.clone()).is_some())
        .collect();
    links.sort_by_key(|link| link.range.start);
    let mut inserts: Vec<_> = section
        .inserts
        .iter()
        .filter(|insert| text.is_char_boundary(insert.offset))
        .collect();
    inserts.sort_by_key(|insert| insert.offset);
    let mut images: Vec<_> = section
        .images
        .iter()
        .filter_map(|image| {
            let kind = match image.format {
                image::ImageFormat::Png => "\\pngblip",
                image::ImageFormat::Jpeg => "\\jpegblip",
                _ => return None,
            };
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
            Some((image, kind))
        })
        .collect();
    images.sort_by_key(|(image, _)| image.offset);
    images.dedup_by_key(|(image, _)| image.offset);
    let soft_breaks: BTreeSet<_> = section
        .soft_breaks
        .iter()
        .copied()
        .filter(|offset| text.as_bytes().get(*offset) == Some(&b'\n'))
        .collect();
    for &offset in &soft_breaks {
        boundaries.extend([offset, offset + 1]);
    }
    let run_in = section
        .run_in
        .filter(|heading| heading.target == RunInTarget::Text);
    let start_format = spans
        .first()
        .filter(|span| span.range.contains(&0))
        .map_or_else(CharacterFormat::default, |span| span.format);
    let style_number = run_in
        .and(start_format.paragraph_style_identity())
        .and_then(|id| {
            styles
                .iter()
                .position(|style| style.id == id && style.kind.is_paragraph())
                .map(|index| index + 1)
        });
    let mut hard_breaks = BTreeMap::new();
    let mut paragraph_starts = BTreeSet::new();
    if in_cell
        || !section.paragraph_styles.is_empty()
        || !section.tables.is_empty()
        || style_number.is_some()
    {
        paragraph_starts.insert(0);
        for line_break in
            paragraph_breaks(text).filter(|line_break| !soft_breaks.contains(&line_break.start))
        {
            boundaries.extend([line_break.start, line_break.end]);
            paragraph_starts.insert(line_break.end);
            hard_breaks.insert(line_break.start, line_break.end);
        }
    }
    for span in &spans {
        boundaries.extend([span.range.start, span.range.end]);
    }
    let font_spans: Vec<_> = section
        .fonts
        .iter()
        .filter(|span| !span.range.is_empty() && text.get(span.range.clone()).is_some())
        .collect();
    for span in &font_spans {
        boundaries.extend([span.range.start, span.range.end]);
    }
    for link in &links {
        boundaries.extend([link.range.start, link.range.end]);
    }
    boundaries.extend(inserts.iter().map(|insert| insert.offset));
    boundaries.extend(section.tables.iter().map(|table| table.offset));
    let mut comments = Vec::new();
    for (index, comment) in section.comments.iter().enumerate() {
        if text.get(comment.range.clone()).is_none() {
            continue;
        }
        let end = if comment.range.is_empty() {
            CommentBoundary::EndPoint
        } else {
            CommentBoundary::End
        };
        comments.extend([
            (comment.range.start, CommentBoundary::Start, index),
            (comment.range.end, end, index),
        ]);
        boundaries.extend([comment.range.start, comment.range.end]);
    }
    comments.sort_unstable();

    let mut boundaries = boundaries.into_iter().peekable();
    let mut inserts = inserts.into_iter().peekable();
    let mut comments = comments.into_iter().peekable();
    let mut images = images.into_iter().peekable();
    let mut placed_tables = section.tables;
    let mut raster_index = 0;
    let mut open_link = None;
    while let Some(position) = boundaries.next() {
        let bookmark_edge = bookmark.and_then(|(name, range)| {
            if position == range.start {
                Some((name, true))
            } else if position == range.end {
                Some((name, false))
            } else {
                None
            }
        });
        let link_index = links.partition_point(|link| link.range.start <= position);
        let link = link_index
            .checked_sub(1)
            .filter(|&index| links[index].range.contains(&position));
        let (at_position, remaining) =
            placed_tables.split_at(placed_tables.partition_point(|table| table.offset == position));
        placed_tables = remaining;
        let rasters = if section.table_rasters.is_empty() {
            &[][..]
        } else {
            let end = raster_index + at_position.len();
            let rasters = &section.table_rasters[raster_index..end];
            raster_index = end;
            rasters
        };
        let starts_table = !at_position.is_empty();
        if open_link.is_some()
            && (open_link != link
                || starts_table
                || bookmark_edge.is_some()
                || hard_breaks.contains_key(&position)
                || page_breaks.contains(&position)
                || inserts
                    .peek()
                    .is_some_and(|insert| insert.offset == position)
                || comments.peek().is_some_and(|event| event.0 == position))
        {
            output.push_str("}}");
            open_link = None;
        }
        if let Some((name, false)) = bookmark_edge {
            write_bookmark_edge(output, name, false);
        }
        let ends_text = position == text.len();
        let table_needs_break = position == 0 || !paragraph_starts.contains(&position);
        if starts_table && !ends_text {
            // A range ending at this anchor belongs to the text before the table.
            while let Some((_, _, index)) =
                comments.next_if(|event| event.0 == position && event.1 == CommentBoundary::End)
            {
                write_comment(
                    output,
                    comment_base + index + 1,
                    section.comments[index].body,
                );
            }
            write_placed_tables(
                output,
                at_position,
                rasters,
                tables,
                comment_count,
                block,
                table_needs_break,
            );
        }
        if *block == BlockEnd::Table && position < text.len() {
            start_paragraph(output, block, false);
        }
        let ends_with_events = ends_text
            && (inserts
                .peek()
                .is_some_and(|insert| insert.offset == position)
                || comments.peek().is_some_and(|event| event.0 == position));
        if paragraph_starts.contains(&position)
            && *block != BlockEnd::Table
            && (!starts_table || !ends_text || ends_with_events)
        {
            let format = section.paragraph_format(position).unwrap_or_default();
            let controls = if in_cell { r"\plain\f0\fs24\intbl" } else { "" };
            if let Some(style) = style_number.filter(|_| position == 0) {
                write_paragraph_properties(output, format, &format!(r"{controls}\s{style}"));
            } else {
                write_paragraph_properties(output, format, controls);
            }
        }
        if position == 0
            && let Some(heading) = run_in
        {
            write_run_in(output, heading);
            let font = font_spans
                .iter()
                .find(|span| span.range.contains(&0))
                .map(|span| (fonts[span.format.family.as_str()], span.format.half_points));
            if !heading.separator().is_empty() {
                formatted(
                    output,
                    heading.separator(),
                    start_format,
                    font,
                    colors,
                    styles,
                );
            }
        }
        while let Some(insert) = inserts.next_if(|insert| insert.offset == position) {
            if let Some(package) = package.as_deref_mut()
                && matches!(insert.kind, InsertKind::Footnote)
            {
                package.notes.push((section_index, insert.body));
                let _ = write!(output, "{{\\super {}}}", package.notes.len());
            } else {
                write_insert(output, insert);
            }
        }
        while let Some((_, boundary, index)) = comments.next_if(|event| event.0 == position) {
            let id = comment_base + index + 1;
            if boundary == CommentBoundary::Start {
                let _ = write!(output, "{{\\*\\atrfstart {id}}}");
            } else {
                write_comment(output, id, section.comments[index].body);
            }
        }
        let Some(&end) = boundaries.peek() else {
            if starts_table {
                write_placed_tables(
                    output,
                    at_position,
                    rasters,
                    tables,
                    comment_count,
                    block,
                    table_needs_break || ends_with_events,
                );
            }
            break;
        };
        if let Some((name, true)) = bookmark_edge {
            write_bookmark_edge(output, name, true);
        }
        if let Some(package) = package.as_deref_mut()
            && page_breaks.contains(&position)
        {
            package.breaks.push((package.notes.len(), output.len()));
            output.push_str("\\par\n\\page\n");
            continue;
        }
        if let Some(&break_end) = hard_breaks.get(&position) {
            output.push_str("\\par\n");
            while boundaries
                .next_if(|position| *position < break_end)
                .is_some()
            {}
            continue;
        }
        if let Some(index) = link
            && open_link.is_none()
        {
            start_link(output, links[index].href);
            open_link = link;
        }
        if let Some((image, kind)) = images.next_if(|(image, _)| image.offset == position) {
            if let Some(package) = package.as_deref_mut() {
                let extension = if image.format == image::ImageFormat::Png {
                    "png"
                } else {
                    "jpg"
                };
                let name = format!("image-{}.{}", package.assets.len() + 1, extension);
                let (width, height) = image_size(image);
                // Cocoa uses an attachment group followed by the RTF attachment character.
                let _ = write!(
                    output,
                    r"{{{{\NeXTGraphic {name} \width{width} \height{height} \appleattachmentpadding0 \appleembedtype0 \appleaqc}}\'ac}}"
                );
                package.assets.push((name, image.bytes));
            } else {
                write_image(output, image, kind, false);
            }
            continue;
        }
        let format = spans
            .partition_point(|span| span.range.start <= position)
            .checked_sub(1)
            .map(|index| spans[index])
            .filter(|span| span.range.contains(&position))
            .map_or_else(CharacterFormat::default, |span| span.format);
        let end = if text.as_bytes().get(end) == Some(&b'\n')
            && text.as_bytes().get(end - 1) == Some(&b'\r')
        {
            end - 1
        } else {
            end
        };
        if soft_breaks.contains(&position) {
            output.push_str(r"\line ");
        } else {
            let font = font_spans
                .partition_point(|span| span.range.start <= position)
                .checked_sub(1)
                .map(|index| font_spans[index])
                .filter(|span| span.range.contains(&position))
                .map(|span| (fonts[span.format.family.as_str()], span.format.half_points));
            let value = &text[position..end];
            if package.is_some() && value.contains(IMAGE_MARKER) {
                for text in value.split(IMAGE_MARKER).filter(|text| !text.is_empty()) {
                    formatted(output, text, format, font, colors, styles);
                }
            } else {
                formatted(output, value, format, font, colors, styles);
            }
        }
    }
}

fn write_placed_tables(
    output: &mut String,
    tables: &[PlacedTable<'_>],
    rasters: &[super::table_raster::Raster],
    styles: &BodyStyleTables<'_>,
    comment_count: &mut usize,
    block: &mut BlockEnd,
    needs_break: bool,
) {
    if *block == BlockEnd::Paragraph && needs_break {
        output.push_str("\\par\n");
    }
    for (index, placed) in tables.iter().enumerate() {
        if let Some(raster) = rasters.get(index) {
            output.push_str(r"\pard\plain\f0\fs24 ");
            write_image(output, &raster.image(), r"\pngblip", true);
            output.push_str("\\par\n");
            *block = BlockEnd::Table;
            continue;
        }
        if *block == BlockEnd::Table {
            // An ordinary paragraph prevents readers from coalescing adjacent tables.
            output.push_str("\\pard\\plain\\par\n");
        }
        write_table(output, placed.table, styles, comment_count);
        *block = BlockEnd::Table;
    }
}

fn column_widths(table: &Table, default_width: u32) -> impl Iterator<Item = u64> + '_ {
    let columns = table.column_count() as u64;
    let width = u64::from(default_width).max(columns);
    (0..columns).map(move |column| {
        table
            .column_widths_twips()
            .get(column as usize)
            .copied()
            .filter(|&width| width != 0)
            .map_or_else(
                || width * (column + 1) / columns - width * column / columns,
                u64::from,
            )
    })
}

fn write_table(
    output: &mut String,
    table: &Table,
    styles: &BodyStyleTables<'_>,
    comment_count: &mut usize,
) {
    let widths: Vec<_> = column_widths(table, styles.table_width).collect();
    let boundaries = widths
        .iter()
        .scan(0, |boundary, width| {
            *boundary += width;
            Some(*boundary)
        })
        .collect::<Vec<_>>();
    for (row, cells) in table.rows().iter().enumerate() {
        output.push_str("\\trowd\\trgaph0\\trleft0");
        for (column, &boundary) in boundaries.iter().enumerate() {
            let span = table.cell_span(row, column).expect("validated table grid");
            if span.width > 1 {
                output.push_str(if column == span.column {
                    r"\clmgf"
                } else {
                    r"\clmrg"
                });
            }
            if span.height > 1 {
                output.push_str(if row == span.row {
                    r"\clvmgf"
                } else {
                    r"\clvmrg"
                });
            }
            if styles.raster_grid || !table.column_widths_twips().is_empty() {
                // AppKit inherits the final merged slot's preferred width for the entire cell.
                let cell_width = if styles.raster_grid && column + 1 == span.column + span.width {
                    widths[span.column..span.column + span.width].iter().sum()
                } else {
                    widths[column]
                };
                let _ = write!(output, r"\clftsWidth3\clwWidth{cell_width}");
            }
            if styles.raster_grid || table.is_table_separator_row(row) {
                let border = if table.is_table_separator_row(row) {
                    r"\brdrnil"
                } else {
                    r"\brdrs\brdrw15"
                };
                for edge in ["t", "l", "b", "r"] {
                    let _ = write!(output, r"\clbrdr{edge}{border}");
                }
            }
            let _ = write!(output, r"\cellx{boundary}");
        }
        output.push('\n');
        for (column, text) in cells.iter().enumerate() {
            let span = table.cell_span(row, column).expect("validated table grid");
            if (span.row, span.column) == (row, column) {
                let cell = styles
                    .cell_associations
                    .cell(text, table.cell_formatting(row, column));
                body(
                    output,
                    &cell.section(),
                    styles,
                    comment_count,
                    0,
                    None,
                    &mut BlockEnd::Cell,
                );
            } else {
                output.push_str(r"\pard\plain\f0\fs24\intbl ");
            }
            output.push_str(r"\cell ");
        }
        if row + 1 == table.row_count() {
            output.push_str(r"\lastrow");
        }
        output.push_str("\\row\n");
    }
}

fn rgb(color: TextColor) -> [u8; 3] {
    [color.red, color.green, color.blue]
}

fn formatted(
    output: &mut String,
    text: &str,
    format: CharacterFormat,
    font: Option<(usize, u16)>,
    colors: &[[u8; 3]],
    styles: &[&crate::rich_text::NamedStyle],
) {
    let start = output.len();
    output.push('{');
    if let Some(index) = styles
        .iter()
        .position(|style| Some(style.id) == format.named_style)
    {
        let _ = write!(output, "\\cs{}", index + 1);
    }
    if let Some((family, size)) = font {
        let _ = write!(output, "\\f{family}\\fs{size}");
    }
    for (enabled, control) in [
        (format.bold, "\\b"),
        (format.italic, "\\i"),
        (format.underline, "\\ul"),
        (format.strikethrough, "\\strike"),
        (format.small_caps, "\\scaps"),
    ] {
        if enabled {
            output.push_str(control);
        }
    }
    let color_index = |color: TextColor| colors.binary_search(&rgb(color)).ok().map(|i| i + 1);
    if let Some(index) = format.foreground.and_then(color_index) {
        let _ = write!(output, "\\cf{index}");
    }
    if let Some(index) = format.highlight.and_then(color_index) {
        // AppKit reads character backgrounds from cb and ignores highlight.
        // Keep highlight for readers that support the RTF highlight control.
        let _ = write!(output, "\\highlight{index}\\cb{index}");
    }
    if output.len() > start + 1 {
        output.push(' ');
        escape(output, text);
        output.push('}');
    } else {
        output.truncate(start);
        escape(output, text);
    }
}

fn start_link(output: &mut String, href: &str) {
    output.push_str("{\\field{\\*\\fldinst HYPERLINK ");
    let href = if let Some(bookmark) = href.strip_prefix('#') {
        output.push_str("\\\\l ");
        bookmark
    } else {
        href
    };
    output.push('"');
    let instruction = href.replace('\\', "\\\\").replace('"', "\\\"");
    escape(output, &instruction);
    output.push_str("\"}{\\fldrslt ");
}

fn image_size(image: &Image<'_>) -> (u32, u32) {
    let width = f64::from(image.width);
    let height = f64::from(image.height);
    let twips_per_pixel = 15.0_f64.min(9_360.0 / width).min(12_240.0 / height);
    let width_goal = (width * twips_per_pixel).round().max(1.0) as u32;
    let height_goal = (height * twips_per_pixel).round().max(1.0) as u32;
    (width_goal, height_goal)
}

fn write_image(output: &mut String, image: &Image<'_>, kind: &str, at_72_dpi: bool) {
    let (width_goal, height_goal) = if at_72_dpi {
        (image.width * 20, image.height * 20)
    } else {
        image_size(image)
    };
    let _ = writeln!(
        output,
        "{{\\pict{kind}\\picw{}\\pich{}\\picwgoal{width_goal}\\pichgoal{height_goal}",
        image.width, image.height,
    );
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for row in image.bytes.chunks(32) {
        for &byte in row {
            output.push(char::from(HEX[usize::from(byte >> 4)]));
            output.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        output.push('\n');
    }
    output.push('}');
}

fn write_insert(output: &mut String, insert: &Insert<'_>) {
    match insert.kind {
        InsertKind::Footnote => {
            output.push_str("{\\super\\chftn}{\\footnote\\pard\\plain\\f0\\fs20 {\\super\\chftn} ");
            escape(output, insert.body);
            output.push('}');
        }
        InsertKind::InlineAnnotation => escape(output, insert.body),
    }
}

fn write_comment(output: &mut String, id: usize, body: &str) {
    let _ = write!(
        output,
        "{{\\*\\atrfend {id}}}\\chatn{{\\*\\annotation{{\\*\\atnref {id}}}\\pard\\plain\\f0\\fs20 "
    );
    escape(output, body);
    output.push('}');
}

fn escape(output: &mut String, text: &str) {
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' | '{' | '}' => {
                output.push('\\');
                output.push(ch);
            }
            '\r' | '\n' => {
                if ch == '\r' {
                    chars.next_if_eq(&'\n');
                }
                output.push_str("\\par\n");
            }
            '\t' => output.push_str("\\tab "),
            ' '..='~' => output.push(ch),
            _ => {
                for &mut unit in ch.encode_utf16(&mut [0; 2]) {
                    let _ = write!(output, "\\u{}?", unit as i16);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::word_processing::{Comment, Link};
    use super::*;
    use crate::rich_text::FormatSpan;

    fn section(text: &str) -> Section<'_> {
        Section::plain(text)
    }

    fn labeled_grid() -> Table {
        let mut table = Table::new(3, 3).unwrap();
        for row in 0..3 {
            for column in 0..3 {
                table.set_cell(row, column, format!("Row{}Col{}", row + 1, column + 1));
            }
        }
        table
    }

    #[cfg(target_os = "macos")]
    fn appkit_html(rtf: &str) -> String {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };

        let mut child = Command::new("/usr/bin/textutil")
            .args(["-convert", "html", "-format", "rtf", "-stdin", "-stdout"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(rtf.as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout).unwrap()
    }

    #[test]
    fn ste_t01_rtf_preserves_order_empty_cells_and_direct_styles() {
        use crate::rich_text::{FontFormat, FormatChange};

        let mut table = labeled_grid();
        let text = "Café 😀\n\nRight";
        table.set_cell(0, 1, text);
        table.set_cell(2, 2, String::new());
        let mut rich = RichText::default();
        let run = 0.."Café 😀".len();
        rich.apply(text, run.clone(), FormatChange::Bold(true));
        rich.apply(text, run.clone(), FormatChange::Italic(true));
        rich.apply(
            text,
            run.clone(),
            FormatChange::Foreground(Some(TextColor::rgb(12, 34, 56))),
        );
        rich.apply_font(
            text,
            run,
            FontFormat {
                family: "Courier New".into(),
                half_points: 32,
            },
        );
        rich.apply_paragraph_style(
            0,
            ParagraphFormat {
                alignment: ParagraphAlignment::Center,
                space_before_twips: 60,
                space_after_twips: 120,
                ..Default::default()
            },
        );
        rich.apply_paragraph_style(
            "Café 😀\n\n".len(),
            ParagraphFormat {
                alignment: ParagraphAlignment::Right,
                ..Default::default()
            },
        );
        table.set_cell_formatting(0, 1, rich);
        let mut second = Table::new(1, 1).unwrap();
        second.set_cell(0, 0, "Separate cell");
        let text = "Before table\nAfter table\n";
        let placements = [
            PlacedTable {
                offset: "Before table\n".len(),
                table: &table,
            },
            PlacedTable {
                offset: text.len(),
                table: &second,
            },
        ];
        let output = document(&[Section {
            tables: &placements,
            ..section(text)
        }]);
        assert_eq!(output.matches(r"\trowd").count(), 4);
        assert_eq!(output.matches(r"\lastrow\row").count(), 2);
        assert_eq!(output.matches(r"\cellx").count(), 10);
        assert!(output.contains(r"{\f1\fnil Courier New;}"));
        assert!(output.contains(r"\red12\green34\blue56;"));
        assert!(output.contains(
            r"\intbl\qc\li0\fi0\sb60\sa120 {\f1\fs32\b\i\cf1 Caf\u233? \u-10179?\u-8704?}"
        ));
        assert!(output.contains(concat!(
            "\\par\n",
            r"\pard\plain\f0\fs24\intbl\ql\li0\fi0\sb0\sa0 ",
            "\\par\n",
            r"\pard\plain\f0\fs24\intbl\qr\li0\fi0\sb0\sa0 Right\cell "
        )));
        assert!(output.contains(r"\intbl\ql\li0\fi0\sb0\sa0 \cell \lastrow"));
        let positions = ["Before table", "Row1Col1", "After table", "Separate cell"]
            .map(|value| output.find(value).unwrap());
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
        #[cfg(target_os = "macos")]
        {
            let html = appkit_html(&output);
            assert_eq!(html.matches("<table ").count(), 2);
            assert!(html.contains("Café 😀"));
            assert!(html.contains("Courier New"));
            assert!(html.contains("color: #0c2238"));
            assert!(html.contains("text-align: center"));
            assert!(html.contains("text-align: right"));
        }
    }

    fn assert_rtf_merge(height: usize, width: usize) {
        let mut table = labeled_grid();
        let text = "Origin first\nOrigin second\nSoft continuation";
        table.set_cell(0, 0, text);
        let mut rich = RichText::default();
        rich.mark_soft_break(text, "Origin first\nOrigin second".len());
        table.set_cell_formatting(0, 0, rich);
        let cells: Vec<_> = (0..height)
            .flat_map(|row| (0..width).map(move |column| (row, column)))
            .collect();
        assert_eq!(table.merge_cells(&cells), Some((0, 0)));
        let placements = [PlacedTable {
            offset: 0,
            table: &table,
        }];
        let output = document(&[Section {
            tables: &placements,
            ..section("")
        }]);
        let rows: Vec<_> = output.split(r"\trowd").skip(1).collect();
        assert_eq!(rows.len(), 3);
        for (row_index, row) in rows.iter().enumerate() {
            let (definitions, contents) = row.split_once('\n').unwrap();
            let flags: Vec<_> = definitions
                .trim_start_matches(r"\trgaph0\trleft0")
                .split(r"\cellx")
                .collect();
            assert_eq!(flags.len(), 4);
            let cells: Vec<_> = contents.split(r"\cell ").collect();
            assert_eq!(cells.len(), 4);
            for column in 0..3 {
                let controls = flags[column].trim_start_matches(|ch: char| ch.is_ascii_digit());
                let mut expected = String::new();
                if row_index < height && column < width {
                    if width > 1 {
                        expected.push_str(if column == 0 { r"\clmgf" } else { r"\clmrg" });
                    }
                    if height > 1 {
                        expected.push_str(if row_index == 0 {
                            r"\clvmgf"
                        } else {
                            r"\clvmrg"
                        });
                    }
                    if (row_index, column) != (0, 0) {
                        assert_eq!(cells[column], r"\pard\plain\f0\fs24\intbl ");
                    }
                } else {
                    let label = format!("Row{}Col{}", row_index + 1, column + 1);
                    assert!(cells[column].ends_with(&label));
                }
                assert_eq!(controls, expected);
            }
        }
        assert_eq!(output.matches("Origin first").count(), 1);
        assert!(output.contains("Origin first\\par\n"));
        assert!(output.contains(r"Origin second\line Soft continuation"));
        #[cfg(target_os = "macos")]
        {
            let html = appkit_html(&output);
            assert!(html.contains("Origin second<br>"));
            if height > 1 {
                assert!(html.contains(&format!("rowspan=\"{height}\"")));
            }
            if width > 1 {
                assert!(html.contains(&format!("colspan=\"{width}\"")));
            }
        }
        for row in 0..3 {
            for column in 0..3 {
                if (row, column) != (0, 0) {
                    assert_eq!(
                        output
                            .matches(&format!("Row{}Col{}", row + 1, column + 1))
                            .count(),
                        1
                    );
                }
            }
        }
    }

    #[test]
    fn ste_t02_rtf_preserves_rectangular_merge_origins_and_continuations() {
        for (height, width) in [(1, 2), (2, 1), (2, 2)] {
            assert_rtf_merge(height, width);
        }
    }

    #[test]
    fn ste_t03_rtf_preserves_full_width_vertical_continuation_row() {
        assert_rtf_merge(2, 3);
    }

    #[test]
    fn ste_t04_rtf_default_keeps_adjacent_same_width_tables_separate() {
        let table = labeled_grid();
        let text = "Before\nAfter";
        let placements = [
            PlacedTable {
                offset: "Before\n".len(),
                table: &table,
            },
            PlacedTable {
                offset: "Before\n".len(),
                table: &table,
            },
        ];
        let output = document(&[Section {
            tables: &placements,
            ..section(text)
        }]);
        assert_eq!(output.matches(r"\lastrow\row").count(), 2);
        assert!(output.contains("\\lastrow\\row\n\\pard\\plain\\par\n\\trowd"));
    }

    #[test]
    fn rtf_keeps_text_boundary_notes_outside_an_anchored_table() {
        let table = labeled_grid();
        for text in ["Before", "Before\nAfter"] {
            let offset = if text == "Before" {
                text.len()
            } else {
                "Before\n".len()
            };
            let placements = [PlacedTable {
                offset,
                table: &table,
            }];
            let inserts = [Insert {
                offset,
                body: "Boundary footnote",
                kind: InsertKind::Footnote,
            }];
            let comments = [Comment {
                range: 0..offset,
                body: "Boundary comment",
            }];
            let output = document(&[Section {
                tables: &placements,
                inserts: &inserts,
                comments: &comments,
                ..section(text)
            }]);
            let table_start = output.find(r"\trowd").unwrap();
            let table_end = output.find(r"\lastrow\row").unwrap();
            let footnote = output.find("Boundary footnote").unwrap();
            assert!(output.find("Boundary comment").unwrap() < table_start);
            if offset == text.len() {
                assert!(footnote < table_start);
            } else {
                assert!(table_end < footnote);
                assert!(footnote < output.find("After").unwrap());
            }
        }
    }

    #[test]
    fn default_body_separator_preserves_authored_blank_paragraphs_and_other_layouts() {
        let first = Section {
            default_body_separator: true,
            ..section("First")
        };
        let second = Section {
            default_body_separator: true,
            ..section("Second")
        };
        assert_eq!(
            section_separator(&first, &second),
            Some(ParagraphFormat::default())
        );
        for (previous, current) in [
            ("First\n", "Second"),
            ("First", "\nSecond"),
            ("First\n \t", "Second"),
            ("First", " \r\nSecond"),
        ] {
            let previous = Section {
                default_body_separator: true,
                ..section(previous)
            };
            let current = Section {
                default_body_separator: true,
                ..section(current)
            };
            assert_eq!(section_separator(&previous, &current), None);
        }
        assert_eq!(section_separator(&first, &section("Other layout")), None);
    }

    #[test]
    fn rtf_encodes_unicode_styles_hyperlinks_and_native_notes() {
        let text = "Café 😀{\\}\r\nNext";
        let end = "Café".len();
        let spans = [FormatSpan {
            range: 0..end,
            format: CharacterFormat {
                bold: true,
                italic: true,
                underline: true,
                strikethrough: true,
                foreground: Some(TextColor::rgb(1, 2, 3)),
                highlight: Some(TextColor::rgb(240, 230, 100)),
                ..Default::default()
            },
        }];
        let links = [Link {
            range: 0..end,
            href: "https://example.test/",
        }];
        let inserts = [
            Insert {
                offset: end,
                body: "Footnote body",
                kind: InsertKind::Footnote,
            },
            Insert {
                offset: text.len(),
                body: "[Annotation]",
                kind: InsertKind::InlineAnnotation,
            },
        ];
        let comments = [
            Comment {
                range: 0..end,
                body: "Margin comment",
            },
            Comment {
                range: text.len()..text.len(),
                body: "Point comment",
            },
        ];
        let output = document(&[
            Section {
                title: Some("Title"),
                synopsis: Some("Synopsis"),
                notes: Some("Notes after body"),
                notes_after_text: true,
                spans: &spans,
                links: &links,
                inserts: &inserts,
                comments: &comments,
                ..section(text)
            },
            Section {
                comments: &comments[1..],
                ..section(text)
            },
        ]);
        assert!(output.contains("\\outlinelevel0 Title"));
        assert!(output.contains("\\red1\\green2\\blue3;\\red240\\green230\\blue100;"));
        assert!(output.contains(
            "{\\field{\\*\\fldinst HYPERLINK \"https://example.test/\"}{\\fldrslt {\\b\\i\\ul\\strike\\cf1\\highlight2\\cb2 Caf\\u233?}}}"
        ));
        assert!(output.contains("\\u-10179?\\u-8704?\\{\\\\\\}\\par\nNext"));
        assert!(output.contains("{\\super\\chftn}{\\footnote"));
        assert!(output.contains("Footnote body"));
        assert!(output.contains("{\\*\\atrfstart 1}"));
        assert!(output.contains("{\\*\\atrfend 1}\\chatn{\\*\\annotation{\\*\\atnref 1}"));
        assert!(output.contains("{\\*\\atrfstart 2}{\\*\\atrfend 2}"));
        assert!(output.contains("{\\*\\atrfstart 3}{\\*\\atrfend 3}"));
        assert!(output.find("[Annotation]").unwrap() < output.find("Notes after body").unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn appkit_rtf_round_trip_preserves_highlight_range() {
        use crate::rich_text::{FormatChange, RichText};

        let text = "before café after";
        let range = 7..12;
        let mut rich = RichText::default();
        rich.apply(
            text,
            range.clone(),
            FormatChange::Highlight(Some(TextColor::rgb(255, 255, 0))),
        );

        let data = encode_sync_rtf(text, Some(&rich), None, false).unwrap();
        let (decoded, rich) = crate::interchange::decode_rtf_text(&data).unwrap();

        assert_eq!(decoded, text);
        let rich = rich.unwrap();
        let highlights = rich
            .spans()
            .iter()
            .filter(|span| span.format.highlight.is_some())
            .map(|span| span.range.clone())
            .collect::<Vec<_>>();
        assert_eq!(highlights, [range]);
    }

    #[test]
    fn rtf_embeds_images_inside_links_and_writes_bookmarks_at_section_starts() {
        let text = "a\u{fffc}b";
        let styles = [FormatSpan {
            range: 0..text.len(),
            format: CharacterFormat {
                italic: true,
                ..Default::default()
            },
        }];
        let image = Image {
            offset: 1,
            bytes: &[0x89, 0x50, 0x4e, 0x47],
            format: image::ImageFormat::Png,
            width: 1280,
            height: 640,
        };
        let link = Link {
            range: 0..text.len(),
            href: "#section_two",
        };
        let note = Insert {
            offset: 4,
            body: "After image",
            kind: InsertKind::Footnote,
        };
        let output = document(&[
            Section {
                title: Some("Heading"),
                bookmark: Some("section_one"),
                spans: &styles,
                links: std::slice::from_ref(&link),
                images: std::slice::from_ref(&image),
                inserts: std::slice::from_ref(&note),
                ..section(text)
            },
            Section {
                bookmark: Some("section_two"),
                ..section("Target")
            },
        ]);
        assert!(output.contains(
            "\\outlinelevel0 {\\*\\bkmkstart section_one}{\\*\\bkmkend section_one}Heading"
        ));
        assert!(
            output.contains("\\fs24 {\\*\\bkmkstart section_two}{\\*\\bkmkend section_two}Target")
        );
        let link_field = "{\\field{\\*\\fldinst HYPERLINK \\\\l \"section_two\"}{\\fldrslt ";
        assert!(output.contains(&format!(
            "{link_field}{{\\i a}}{{\\pict\\pngblip\\picw1280\\pich640\\picwgoal9360\\pichgoal4680\n89504e47\n}}}}}}"
        )));
        let after_image = output.find("After image").unwrap();
        assert!(output[after_image..].contains(&format!("{link_field}{{\\i b}}}}}}")));
        assert!(!output.contains("\\u-4?"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rtf_opened_by_apple_importer_preserves_visible_unicode_and_lines() {
        let path = std::env::temp_dir().join(format!("scribbler-{}.rtf", uuid::Uuid::new_v4()));
        let link = Link {
            range: 0..4,
            href: "https://example.test/",
        };
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let image = Image {
            offset: "Body ".len(),
            bytes: png.get_ref(),
            format: image::ImageFormat::Png,
            width: 1,
            height: 1,
        };
        write(
            &[Section {
                title: Some("Café"),
                links: std::slice::from_ref(&link),
                images: std::slice::from_ref(&image),
                ..section("Body \u{fffc}😀\r\n{next} \\ tab\tend")
            }],
            false,
            None,
            &[],
            &path,
        )
        .unwrap();
        let imported = std::process::Command::new("/usr/bin/textutil")
            .args(["-convert", "txt", "-stdout"])
            .arg(&path)
            .output();
        let html = std::process::Command::new("/usr/bin/textutil")
            .args(["-convert", "html", "-stdout"])
            .arg(&path)
            .output();
        std::fs::remove_file(path).unwrap();
        let imported = imported.unwrap();
        assert!(imported.status.success());
        assert_eq!(
            String::from_utf8(imported.stdout)
                .unwrap()
                .replace(IMAGE_MARKER, "")
                .trim_end(),
            "Café\nBody 😀\n{next} \\ tab\tend"
        );
        let html = html.unwrap();
        assert!(html.status.success());
        assert!(
            String::from_utf8(html.stdout)
                .unwrap()
                .contains("href=\"https://example.test/\"")
        );
    }
}
