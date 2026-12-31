pub(super) mod table_options;

use crate::{
    organization::ReferenceTarget,
    rich_text::{
        AnnotationKind, FontSpan, FormatSpan, ParagraphFormat, ParagraphStyle, RichText, Table,
        paragraph_breaks,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use uuid::Uuid;

pub(super) fn first_word(text: &str) -> Option<Range<usize>> {
    let mut chars = text.char_indices();
    let (start, _) = chars.find(|(_, character)| character.is_alphanumeric())?;
    let end = chars
        .find(|(_, character)| !character.is_alphanumeric() && !is_combining_mark(*character))
        .map_or(text.len(), |(index, _)| index);
    Some(start..end)
}

pub(super) fn title_bookmark(title: &str, used: &mut BTreeSet<String>) -> Option<String> {
    const MAX_BOOKMARK_BYTES: usize = 40;
    let mut base = String::new();
    let mut space = false;
    for character in title.nfd() {
        if character.is_ascii_alphanumeric() {
            if space && !base.is_empty() {
                base.push('_');
            }
            base.push(character);
            space = false;
        } else if character.is_whitespace() || character == '_' {
            space = true;
        }
    }
    if base.is_empty() {
        return None;
    }
    let mut candidate = base[..base.len().min(MAX_BOOKMARK_BYTES)].to_owned();
    let mut count = 1;
    while !used.insert(candidate.to_ascii_lowercase()) {
        let suffix = format!("-{count}");
        candidate = format!(
            "{}{suffix}",
            &base[..base.len().min(MAX_BOOKMARK_BYTES - suffix.len())]
        );
        count += 1;
    }
    Some(candidate)
}

#[derive(Clone, Copy, Default)]
pub(super) enum TitleRole {
    #[default]
    Standard,
    Part,
    Chapter,
}

#[derive(Default)]
pub(super) struct PageBreaks {
    has_content: bool,
    pending: bool,
}

impl PageBreaks {
    pub fn before(&self, layout: super::SectionLayout) -> bool {
        self.has_content && (self.pending || layout.break_before())
    }

    pub fn advance(&mut self, layout: super::SectionLayout, populated: bool) -> bool {
        if !populated {
            return false;
        }
        let break_before = self.before(layout);
        self.has_content = true;
        self.pending = layout.break_after();
        break_before
    }
}

pub(super) fn page_geometry(layout: &crate::print::PageLayout) -> (u32, u32, [u32; 4]) {
    let (width, height) = layout.dimensions();
    let margins = if layout.margins.is_some() {
        layout.fitted_margins()
    } else {
        [f64::from(layout.margin_points); 4]
    };
    let twips = |points: f64| (points * 20.0).round() as u32;
    (twips(width), twips(height), margins.map(twips))
}

pub(super) fn page_font(layout: &crate::print::PageLayout) -> &'static str {
    use crate::print::PageFont;
    match layout.font {
        PageFont::Serif => "Times New Roman",
        PageFont::Courier => "Courier New",
        PageFont::SansSerif => "Arial",
    }
}

pub(super) struct Section<'a> {
    pub title: Option<&'a str>,
    pub title_role: TitleRole,
    pub title_small_caps: &'a [Range<usize>],
    pub run_in: Option<&'a super::RunInHeading>,
    pub subtitle: Option<&'a str>,
    pub page_break_before: bool,
    pub column_layout: Option<super::text_columns::ColumnLayout>,
    pub text: Option<&'a str>,
    pub synopsis: Option<&'a str>,
    pub notes: Option<&'a str>,
    pub notes_formatting: Option<&'a super::NotesFormatting>,
    pub notes_after_text: bool,
    pub default_body_separator: bool,
    pub spans: &'a [FormatSpan],
    pub paragraph_styles: &'a [ParagraphStyle],
    pub fonts: &'a [FontSpan],
    pub soft_breaks: &'a [usize],
    pub links: &'a [Link<'a>],
    pub inserts: &'a [Insert<'a>],
    pub comments: &'a [Comment<'a>],
    pub bookmark: Option<&'a str>,
    pub bookmark_span: Option<&'a Range<usize>>,
    pub images: &'a [Image<'a>],
    pub tables: &'a [PlacedTable<'a>],
    pub table_rasters: &'a [super::table_raster::Raster],
    pub cell_associations: CellAssociations<'a>,
}

pub(super) struct PlacedTable<'a> {
    pub offset: usize,
    pub table: &'a Table,
}

pub(super) fn normalize_table_offsets(
    tables: &mut [PlacedTable<'_>],
    text: &str,
    soft_breaks: &[usize],
) {
    if tables.is_empty() {
        return;
    }
    let breaks: Vec<_> = paragraph_breaks(text)
        .filter(|range| soft_breaks.binary_search(&range.start).is_err())
        .collect();
    for table in tables.iter_mut() {
        let offset = table.offset;
        if offset >= text.len() {
            table.offset = text.len();
            continue;
        }
        let index = breaks.partition_point(|range| range.end <= offset);
        let start = index.checked_sub(1).map_or(0, |index| breaks[index].end);
        table.offset = if offset != start
            && let Some(range) = breaks.get(index)
            && range.contains(&offset)
        {
            range.end
        } else {
            start
        };
    }
    tables.sort_by_key(|table| table.offset);
}

impl<'a> Section<'a> {
    pub fn plain(text: &'a str) -> Self {
        Self {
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
            spans: &[],
            paragraph_styles: &[],
            fonts: &[],
            soft_breaks: &[],
            links: &[],
            inserts: &[],
            comments: &[],
            bookmark: None,
            bookmark_span: None,
            images: &[],
            tables: &[],
            table_rasters: &[],
            cell_associations: CellAssociations::default(),
        }
    }

    pub(super) fn run_in_for(&self, target: super::RunInTarget) -> Option<&'a super::RunInHeading> {
        self.run_in.filter(|heading| heading.target == target)
    }

    pub(super) fn starting_character_format(&self) -> crate::rich_text::CharacterFormat {
        self.spans
            .iter()
            .find(|span| span.range.contains(&0))
            .map_or_else(Default::default, |span| span.format)
    }

    pub(super) fn starting_font(&self) -> Option<&'a crate::rich_text::FontFormat> {
        self.fonts
            .iter()
            .find(|span| span.range.contains(&0))
            .map(|span| &span.format)
    }

    pub fn paragraph_format(&self, start: usize) -> Option<ParagraphFormat> {
        self.paragraph_styles
            .binary_search_by_key(&start, |style| style.start)
            .ok()
            .map(|index| self.paragraph_styles[index].format.clone())
    }
}

pub(super) fn section_separator(
    previous: &Section<'_>,
    current: &Section<'_>,
) -> Option<ParagraphFormat> {
    if !previous.default_body_separator || !current.default_body_separator {
        return None;
    }
    let previous_text = previous.text?;
    let current_text = current.text?;
    let final_start = paragraph_breaks(previous_text)
        .rfind(|line_break| {
            previous
                .soft_breaks
                .binary_search(&line_break.start)
                .is_err()
        })
        .map_or(0, |line_break| line_break.end);
    let initial_end = paragraph_breaks(current_text)
        .find(|line_break| {
            current
                .soft_breaks
                .binary_search(&line_break.start)
                .is_err()
        })
        .map_or(current_text.len(), |line_break| line_break.start);
    if previous_text[final_start..].trim().is_empty()
        || current_text[..initial_end].trim().is_empty()
    {
        return None;
    }
    let inherited = previous.paragraph_format(final_start).unwrap_or_default();
    Some(ParagraphFormat {
        alignment: inherited.alignment,
        left_inset_twips: inherited.left_inset_twips,
        ..ParagraphFormat::default()
    })
}

pub(super) struct Link<'a> {
    pub range: Range<usize>,
    pub href: &'a str,
}

pub(super) fn link_href<'a>(
    target: &'a ReferenceTarget,
    bookmarks: &'a BTreeMap<Uuid, String>,
) -> Option<&'a str> {
    match target {
        ReferenceTarget::External(href) if target.validate().is_ok() => Some(href),
        ReferenceTarget::Item(id) => bookmarks.get(id).map(String::as_str),
        _ => None,
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct CellAssociations<'a> {
    pub bookmarks: Option<&'a BTreeMap<Uuid, String>>,
    pub include_comments: bool,
}

impl<'a> CellAssociations<'a> {
    pub fn cell(self, text: &'a str, rich: Option<&'a RichText>) -> Cell<'a> {
        let links = self
            .bookmarks
            .into_iter()
            .flat_map(|bookmarks| {
                rich.into_iter()
                    .flat_map(RichText::links)
                    .filter_map(|link| {
                        Some(Link {
                            range: link.range.clone(),
                            href: link_href(&link.target, bookmarks)?,
                        })
                    })
            })
            .collect();
        let comments = rich
            .filter(|_| self.include_comments)
            .into_iter()
            .flat_map(RichText::annotations)
            .filter(|note| note.kind == AnnotationKind::Comment && !note.range.is_empty())
            .map(|note| Comment {
                range: note.range.clone(),
                body: &note.body,
            })
            .collect();
        Cell {
            text,
            rich,
            links,
            comments,
        }
    }
}

pub(super) struct Cell<'a> {
    text: &'a str,
    rich: Option<&'a RichText>,
    links: Vec<Link<'a>>,
    comments: Vec<Comment<'a>>,
}

impl Cell<'_> {
    pub fn section(&self) -> Section<'_> {
        Section {
            spans: self.rich.map_or(&[], RichText::spans),
            paragraph_styles: self.rich.map_or(&[], RichText::paragraph_styles),
            fonts: self.rich.map_or(&[], RichText::fonts),
            soft_breaks: self.rich.map_or(&[], RichText::soft_breaks),
            links: &self.links,
            comments: &self.comments,
            ..Section::plain(self.text)
        }
    }
}

pub(super) struct Insert<'a> {
    pub offset: usize,
    pub body: &'a str,
    pub kind: InsertKind,
}

pub(super) struct Comment<'a> {
    pub range: Range<usize>,
    pub body: &'a str,
}

pub(super) struct Image<'a> {
    pub offset: usize,
    pub bytes: &'a [u8],
    pub format: image::ImageFormat,
    pub width: u32,
    pub height: u32,
}

pub(super) enum InsertKind {
    Footnote,
    InlineAnnotation,
}

#[cfg(test)]
mod cell_association_tests;
