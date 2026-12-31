mod authors;
mod comment_date;
mod comment_templates;
mod converter;
mod counters;
mod custom_formats;
mod document_variables;
#[cfg(test)]
mod italic_override_tests;
pub use custom_formats::{
    CustomFormat, CustomFormatKey, CustomFormatScope, CustomSectionLayout, HeadingCase,
    LayoutFormattingSample,
};
mod docx;
mod docx_package;
mod ebook_catalog;
pub(crate) mod final_draft;
mod fountain;
pub use fountain::{FountainMetadataRow, FountainSettings};
mod formats;
mod includes;
mod kindle;
pub use kindle::{KindleConverter, KindleOptions};
mod legacy_presets;
pub use legacy_presets::{LegacyCompileArchive, LegacyCompileOptions};
mod markdown;
mod markdown_annotations;
mod markdown_footnotes;
mod markdown_links;
mod markdown_lists;
mod markdown_rich_text;
mod markdown_selection;
pub use markdown_selection::copy_selection_markdown;
mod opening_words;
mod script_numbering;
mod script_prefix;
mod section_separators;
pub(crate) use markdown_rich_text::remap_spans;
pub use section_separators::{SectionSeparator, SectionSeparatorSet, SectionSeparators};
mod markdown_styles;
mod markdown_tables;
mod multimarkdown_html;
mod multimarkdown_latex;
mod multimarkdown_odt;
mod named_footnotes;
mod pandoc_docbook;
mod pandoc_epub;
mod pandoc_word;
mod replacements;
mod rich_html;
mod rich_odt;
mod rtf;
mod rtfd;
mod table_raster;
mod text_columns;
pub use rtf::comment_export::{CommentExportOptions, write_comments_and_annotations};
pub use rtf::encode_sync_rtf;
mod statistics;
pub(crate) mod stored_zip;
mod word_processing;

#[cfg(target_os = "macos")]
pub(crate) use counters::roman;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    io,
    ops::Range,
    path::{Path, PathBuf},
};
use uuid::Uuid;

use self::{comment_templates::CommentOutput, named_footnotes::NamedFootnotes};

pub use crate::ebook::EbookSeparator;
pub use authors::AuthorInfo;
pub use markdown::{MarkdownMetadataRow, MarkdownSyntax};
pub use markdown_styles::MarkdownStyleRule;
pub use multimarkdown_html::MultiMarkdownWebPage;
pub use multimarkdown_latex::{LatexFraming, LatexSettings, MultiMarkdownLatex};
pub use multimarkdown_odt::MultiMarkdownOpenDocument;
pub use pandoc_docbook::{PandocDocBook, PandocDocBookSettings};
pub use pandoc_epub::{PandocEpub, PandocEpubDesign, PandocEpubSettings, PandocEpubVersion};
pub use rich_html::{WebPage, WebPageCss, WebPageDocumentType, WebPageSettings};
pub use rich_odt::{OdtFallback, OdtMetadata};
pub use rtfd::{RtfdEndnotePlacement, RtfdEndnotes, RtfdMetadata};
pub use text_columns::{ColumnStart, TextColumns};

use crate::{
    ebook::{
        self, EbookChapterMarkup, EbookFootnote, EbookIllustratedChapter, EbookImage, EbookLink,
        EbookPresentation, EbookSeparatorRef,
    },
    organization::ReferenceTarget,
    print::PageLayout,
    project::{Attachment, Item, Kind, Project},
    rich_text::{
        AnnotationKind, DEFAULT_INLINE_ANNOTATION_COLOR, FontFormat, FontSpan, FormatSpan,
        IMAGE_MARKER, InlineImage, ParagraphFormat, ParagraphStyle, TextLink,
        remap_paragraph_styles,
    },
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompileFormat {
    #[default]
    Print,
    Pdf,
    Rtf,
    Rtfd,
    #[serde(alias = "legacy_word")]
    Docx,
    Odt,
    WebPage,
    PlainText,
    Markdown,
    PandocWord,
    PandocDocBook,
    PandocEpub,
    MultiMarkdownWebPage,
    MultiMarkdownOdt,
    MultiMarkdownFodt,
    MultiMarkdownLatex,
    MultiMarkdownPdf,
    Ebook,
    Epub2,
    Kindle,
    LegacyMobi,
    FinalDraft,
    Fountain,
}

// An old active format falls back to DOCX. Obsolete per-format entries must
// not replace preferences already saved for DOCX.
pub(crate) fn deserialize_destination_map<'de, D, V>(
    deserializer: D,
) -> Result<BTreeMap<CompileFormat, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    V: Deserialize<'de>,
{
    BTreeMap::<String, V>::deserialize(deserializer)?
        .into_iter()
        .filter(|(name, _)| name != "legacy_word")
        .map(|(name, value)| {
            CompileFormat::deserialize(serde::de::value::StringDeserializer::<D::Error>::new(name))
                .map(|format| (format, value))
        })
        .collect()
}

impl CompileFormat {
    pub fn supports_table_stitching(self) -> bool {
        matches!(self, Self::Docx | Self::Rtf | Self::Rtfd)
    }

    pub fn supports_table_rasterization(self) -> bool {
        matches!(self, Self::Docx | Self::Rtf)
    }

    pub fn has_paper_dimensions(self) -> bool {
        matches!(
            self,
            Self::Print | Self::Pdf | Self::Rtf | Self::Rtfd | Self::Docx | Self::Odt
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Print => "Print",
            Self::Pdf => "PDF",
            Self::Rtf => "Rich Text Format (RTF)",
            Self::Rtfd => "Rich Text with Attachments (RTFD)",
            Self::Docx => "Word Document (DOCX)",
            Self::Odt => "OpenDocument Text (ODT)",
            Self::WebPage => "Web Page",
            Self::PlainText => "Plain Text",
            Self::Markdown => "Markdown",
            Self::PandocWord => "Pandoc Word Document (DOCX)",
            Self::PandocDocBook => "Pandoc DocBook (XML)",
            Self::PandocEpub => "Pandoc EPUB",
            Self::MultiMarkdownWebPage => "MultiMarkdown Web Page (HTML5)",
            Self::MultiMarkdownOdt => "MultiMarkdown OpenOffice (ODT)",
            Self::MultiMarkdownFodt => "MultiMarkdown Flat XML (FODT)",
            Self::MultiMarkdownLatex => "MultiMarkdown LaTeX (TEX)",
            Self::MultiMarkdownPdf => "MultiMarkdown LaTeX (PDF)",
            Self::Ebook => "EPUB 3",
            Self::Epub2 => "EPUB 2",
            Self::Kindle => "Kindle ebook",
            Self::LegacyMobi => "Kindle Mobi (Legacy)",
            Self::FinalDraft => "Final Draft (FDX)",
            Self::Fountain => "Fountain Screenplay",
        }
    }

    pub fn is_kindle(self) -> bool {
        matches!(self, Self::Kindle | Self::LegacyMobi)
    }

    pub fn is_ebook(self) -> bool {
        matches!(self, Self::Ebook | Self::Epub2) || self.is_kindle()
    }

    pub fn is_word_processing(self) -> bool {
        matches!(self, Self::Rtf | Self::Rtfd | Self::Docx | Self::Odt)
    }

    pub fn is_multimarkdown_opendocument(self) -> bool {
        matches!(self, Self::MultiMarkdownOdt | Self::MultiMarkdownFodt)
    }

    pub fn is_multimarkdown_latex(self) -> bool {
        matches!(self, Self::MultiMarkdownLatex | Self::MultiMarkdownPdf)
    }

    pub fn is_markdown(self) -> bool {
        matches!(
            self,
            Self::Markdown
                | Self::PandocWord
                | Self::PandocDocBook
                | Self::PandocEpub
                | Self::MultiMarkdownWebPage
        ) || self.is_multimarkdown_opendocument()
            || self.is_multimarkdown_latex()
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Print | Self::Pdf | Self::MultiMarkdownPdf => "pdf",
            Self::MultiMarkdownLatex => "tex",
            Self::Rtf => "rtf",
            Self::Rtfd => "rtfd",
            Self::Docx | Self::PandocWord => "docx",
            Self::PlainText => "txt",
            Self::Markdown => "md",
            Self::PandocDocBook => "xml",
            Self::WebPage | Self::MultiMarkdownWebPage => "html",
            Self::Odt | Self::MultiMarkdownOdt => "odt",
            Self::MultiMarkdownFodt => "fodt",
            Self::Ebook | Self::Epub2 | Self::PandocEpub => "epub",
            Self::Kindle | Self::LegacyMobi => "mobi",
            Self::FinalDraft => "fdx",
            Self::Fountain => "fountain",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompilePreset {
    #[default]
    Default,
    Manuscript,
    TitledText,
    EnumeratedOutline,
    FullIndentedOutline,
    ManuscriptCourier,
    ManuscriptTimes,
    Modern,
    OutlineDocument,
    PaperbackFiveByEight,
    PaperbackSixByNine,
    ProofCopy,
    ScriptOrScreenplay,
    MarkdownOutline,
    PlainTextManuscript,
    PlainTextScreenplay,
    Ebook,
    EbookScreenplay,
    EbookOutlineDocument,
    Vellum,
    BasicMultiMarkdown,
    BasicPandoc,
    PandocWordDocument,
    MmdOpenOfficeDocument,
    LatexBasic,
    LatexManuscriptCourier,
    LatexMarkdownOutline,
    LatexArticleMemoir,
    LatexBookMemoir,
    LatexBookTufte,
    LatexModern,
}

impl CompilePreset {
    fn is_markdown_outline(self) -> bool {
        matches!(self, Self::MarkdownOutline | Self::LatexMarkdownOutline)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Manuscript => "Manuscript",
            Self::TitledText => "Titles and Text",
            Self::EnumeratedOutline => "Enumerated Outline",
            Self::FullIndentedOutline => "Full Indented Outline",
            Self::ManuscriptCourier | Self::LatexManuscriptCourier => "Manuscript (Courier)",
            Self::ManuscriptTimes => "Manuscript (Times)",
            Self::Modern => "Modern",
            Self::OutlineDocument => "Outline Document",
            Self::PaperbackFiveByEight => "Paperback (5 × 8 in)",
            Self::PaperbackSixByNine => "Paperback (6 × 9 in)",
            Self::ProofCopy => "Proof Copy",
            Self::ScriptOrScreenplay => "Script or Screenplay",
            Self::MarkdownOutline | Self::LatexMarkdownOutline => "Markdown Outline",
            Self::PlainTextManuscript => "Plain Text Manuscript",
            Self::PlainTextScreenplay => "Plain Text Screenplay",
            Self::Ebook => "Ebook",
            Self::EbookScreenplay => "Ebook Screenplay",
            Self::EbookOutlineDocument => "Outline Document",
            Self::Vellum => "Vellum",
            Self::BasicMultiMarkdown | Self::LatexBasic => "Basic MultiMarkdown",
            Self::BasicPandoc => "Basic Pandoc",
            Self::PandocWordDocument => "Pandoc Word Document",
            Self::MmdOpenOfficeDocument => "MMD OpenOffice Document",
            Self::LatexArticleMemoir => "Article (Memoir)",
            Self::LatexBookMemoir => "Book (Memoir)",
            Self::LatexBookTufte => "Book (Tufte)",
            Self::LatexModern => "Modern (Custom LaTeX)",
        }
    }
}

macro_rules! rich_presets {
    ($($additional:ident),*) => {
        &[
            CompilePreset::Default,
            CompilePreset::EnumeratedOutline,
            CompilePreset::FullIndentedOutline,
            CompilePreset::ManuscriptCourier,
            CompilePreset::ManuscriptTimes,
            CompilePreset::Modern,
            CompilePreset::OutlineDocument,
            CompilePreset::PaperbackFiveByEight,
            CompilePreset::PaperbackSixByNine,
            CompilePreset::ProofCopy,
            CompilePreset::ScriptOrScreenplay,
            $(CompilePreset::$additional,)*
        ]
    };
}

impl CompileFormat {
    pub const ALL: [Self; 23] = [
        Self::Print,
        Self::Pdf,
        Self::Rtf,
        Self::Rtfd,
        Self::Docx,
        Self::Odt,
        Self::WebPage,
        Self::PlainText,
        Self::Markdown,
        Self::PandocWord,
        Self::PandocDocBook,
        Self::PandocEpub,
        Self::MultiMarkdownWebPage,
        Self::MultiMarkdownOdt,
        Self::MultiMarkdownFodt,
        Self::MultiMarkdownLatex,
        Self::MultiMarkdownPdf,
        Self::Ebook,
        Self::Epub2,
        Self::Kindle,
        Self::LegacyMobi,
        Self::FinalDraft,
        Self::Fountain,
    ];

    fn default_preset(self) -> CompilePreset {
        if self.is_multimarkdown_latex() {
            CompilePreset::LatexBasic
        } else if self == Self::Fountain {
            CompilePreset::ScriptOrScreenplay
        } else {
            CompilePreset::Default
        }
    }

    fn accepts_preset(self, preset: CompilePreset) -> bool {
        self.presets().contains(&preset)
            || matches!(
                (self, preset),
                (Self::Print, CompilePreset::Manuscript)
                    | (
                        Self::PlainText | Self::Markdown | Self::PandocWord,
                        CompilePreset::TitledText
                    )
            )
    }

    pub fn preset_name(self, preset: CompilePreset) -> &'static str {
        if matches!(
            self,
            Self::Pdf | Self::Rtf | Self::Rtfd | Self::Docx | Self::Odt
        ) && preset == CompilePreset::PaperbackFiveByEight
        {
            "Paperback (5.06 × 7.81 in)"
        } else {
            preset.name()
        }
    }

    pub fn presets(self) -> &'static [CompilePreset] {
        use CompilePreset::*;
        match self {
            Self::Print | Self::Odt | Self::Rtfd => rich_presets!(),
            Self::WebPage => &[
                Default,
                EnumeratedOutline,
                FullIndentedOutline,
                ManuscriptCourier,
                ManuscriptTimes,
                Modern,
                OutlineDocument,
                ProofCopy,
                ScriptOrScreenplay,
            ],
            Self::Pdf => rich_presets!(Manuscript),
            Self::Rtf => rich_presets!(TitledText),
            Self::Docx => rich_presets!(Vellum, TitledText),
            Self::PlainText => &[
                Default,
                EnumeratedOutline,
                MarkdownOutline,
                PlainTextManuscript,
                PlainTextScreenplay,
            ],
            Self::Markdown => &[Default, BasicMultiMarkdown, BasicPandoc, MarkdownOutline],
            Self::PandocWord => &[Default, BasicPandoc, MarkdownOutline, PandocWordDocument],
            Self::PandocDocBook | Self::PandocEpub => &[Default, BasicPandoc, MarkdownOutline],
            Self::MultiMarkdownWebPage => &[Default, BasicMultiMarkdown, MarkdownOutline],
            Self::MultiMarkdownOdt | Self::MultiMarkdownFodt => &[
                Default,
                BasicMultiMarkdown,
                MmdOpenOfficeDocument,
                MarkdownOutline,
            ],
            Self::MultiMarkdownLatex | Self::MultiMarkdownPdf => &[
                LatexArticleMemoir,
                LatexBasic,
                LatexBookMemoir,
                LatexBookTufte,
                LatexManuscriptCourier,
                LatexMarkdownOutline,
                LatexModern,
            ],
            Self::Ebook | Self::Epub2 | Self::Kindle | Self::LegacyMobi => {
                &[Default, Ebook, EbookScreenplay, EbookOutlineDocument]
            }
            Self::FinalDraft => &[Default, ScriptOrScreenplay],
            Self::Fountain => &[ScriptOrScreenplay],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EbookCoverSource {
    #[default]
    FrontMatter,
    None,
    Item(Uuid),
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct PlainTextNotes {
    pub inline: bool,
    pub period_numbering: bool,
    pub separator: bool,
    pub prefix: String,
    pub suffix: String,
    pub paragraph_prefix: String,
    pub paragraph_suffix: String,
}

impl PlainTextNotes {
    fn write_inline(&self, output: &mut String, body: &str) {
        output.push_str(&self.prefix);
        let normalized = body.replace("\r\n", "\n").replace('\r', "\n");
        for (index, line) in normalized.split('\n').enumerate() {
            if index > 0 {
                output.push('\n');
            }
            output.push_str(&self.paragraph_prefix);
            output.push_str(line);
            output.push_str(&self.paragraph_suffix);
        }
        output.push_str(&self.suffix);
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct MarkdownSettings {
    pub heading_level: Option<u8>,
    pub closing_hashes: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub layout_headings: BTreeMap<SectionLayout, MarkdownHeadingLevel>,
    pub syntax: MarkdownSyntax,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub convert_links: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub convert_rich_text: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub convert_tables_and_lists: bool,
    pub escape_special_characters: bool,
    pub html_inline_annotations: bool,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub raw_markup_styles: BTreeSet<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_caption_style: Option<Uuid>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub style_rules: BTreeMap<Uuid, MarkdownStyleRule>,
    pub metadata: Vec<MarkdownMetadataRow>,
    /// Number of format rows before project and document metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_insertion: Option<usize>,
}

impl Default for MarkdownSettings {
    fn default() -> Self {
        Self {
            heading_level: None,
            closing_hashes: false,
            layout_headings: BTreeMap::new(),
            syntax: MarkdownSyntax::default(),
            convert_links: false,
            convert_rich_text: false,
            convert_tables_and_lists: false,
            escape_special_characters: true,
            html_inline_annotations: false,
            raw_markup_styles: BTreeSet::new(),
            table_caption_style: None,
            style_rules: BTreeMap::new(),
            metadata: Vec::new(),
            metadata_insertion: Some(0),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkdownHeadingLevel {
    Automatic,
    Fixed(u8),
}

impl MarkdownSettings {
    fn converts_tables_and_lists(&self) -> bool {
        self.convert_rich_text || self.convert_tables_and_lists
    }

    fn heading(
        &self,
        project: &Project,
        item: &Item,
        layout: SectionLayout,
        title: &str,
    ) -> Option<String> {
        let level = self.effective_heading_level(project, item, layout);
        (level > 0 && !title.is_empty()).then(|| self.format_heading(level, title))
    }

    fn effective_heading_level(
        &self,
        project: &Project,
        item: &Item,
        layout: SectionLayout,
    ) -> usize {
        let fixed = match self.layout_headings.get(&layout) {
            Some(MarkdownHeadingLevel::Automatic) => None,
            Some(MarkdownHeadingLevel::Fixed(level)) => Some(*level),
            None => self.heading_level,
        };
        fixed.map_or_else(
            || {
                crate::project_search::ancestor_path(project, item.id)
                    .map_or(1, |path| path.len().clamp(1, 6))
            },
            |level| usize::from(level.min(6)),
        )
    }

    fn format_heading(&self, level: usize, title: &str) -> String {
        let hashes = "#".repeat(level);
        if self.closing_hashes {
            format!("{hashes} {title} {hashes}")
        } else {
            format!("{hashes} {title}")
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompileInclusion {
    #[default]
    Included,
    Excluded,
    All,
}

impl CompileInclusion {
    pub fn accepts(self, included: bool) -> bool {
        match self {
            Self::Included => included,
            Self::Excluded => !included,
            Self::All => true,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Included => "Included",
            Self::Excluded => "Excluded",
            Self::All => "All",
        }
    }
}

fn use_format_paper_size(use_default: &bool) -> bool {
    !*use_default
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct TableOptions {
    pub stitch: bool,
    pub restrict_to_page_width: bool,
    pub blank_separator_row: bool,
    pub rasterize: bool,
    #[serde(default)]
    pub maximum_image_width: Option<i32>,
}

impl Default for TableOptions {
    fn default() -> Self {
        Self {
            stitch: false,
            restrict_to_page_width: false,
            blank_separator_row: false,
            rasterize: false,
            maximum_image_width: Some(600),
        }
    }
}

impl TableOptions {
    pub fn effective_image_width(self) -> u32 {
        self.maximum_image_width
            .filter(|width| *width > 0)
            .map_or(1_000, |width| width as u32)
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct CompileSettings {
    pub format: CompileFormat,
    #[serde(skip_serializing_if = "TableOptions::is_default")]
    pub table_options: TableOptions,
    #[serde(skip_serializing_if = "TextColumns::is_default")]
    pub text_columns: TextColumns,
    #[serde(skip)]
    project_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "PageLayout::is_default")]
    pub page_layout: PageLayout,
    pub use_project_page_setup: bool,
    #[serde(skip_serializing_if = "use_format_paper_size")]
    pub use_default_paper_size: bool,
    pub paged_endnotes: bool,
    #[serde(deserialize_with = "deserialize_destination_map")]
    presets: BTreeMap<CompileFormat, CompilePreset>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    preset_layouts: BTreeMap<CompilePreset, BTreeMap<Uuid, SectionLayout>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    markdown_outline_layouts: BTreeMap<Uuid, SectionLayout>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    markdown_item_layouts: BTreeMap<CompilePreset, BTreeMap<Uuid, SectionLayout>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    markdown_custom_item_layouts: BTreeMap<Uuid, BTreeMap<Uuid, SectionLayout>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    project_formats: Vec<CustomFormat>,
    #[serde(skip)]
    shared_formats: Vec<CustomFormat>,
    #[serde(skip)]
    custom_key_changes: Vec<(CustomFormatKey, Option<CustomFormatKey>)>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[serde(deserialize_with = "deserialize_destination_map")]
    custom_selections: BTreeMap<CompileFormat, CustomFormatKey>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    custom_layouts: BTreeMap<Uuid, BTreeMap<Uuid, SectionLayout>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_design: Option<Box<formats::SavedFormat>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    saved_formats: BTreeMap<String, formats::SavedFormat>,
    pub scope: Option<Uuid>,
    pub inclusion: CompileInclusion,
    pub include_scope_heading: bool,
    pub front: Option<Uuid>,
    pub back: Option<Uuid>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub project_replacements: Vec<Replacement>,
    pub replacements: Vec<Replacement>,
    pub book_title: String,
    pub statistics_options: StatisticsOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overview_font_family: Option<String>,
    pub notes_after_text: bool,
    pub suppress_section_subtitles: bool,
    pub abbreviated_title: String,
    pub book_author: String,
    pub book_forename: String,
    pub book_surname: String,
    pub book_language: String,
    pub ebook_separators: EbookSeparatorSettings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section_separators: Option<SectionSeparators>,
    pub ebook_contents: ebook::ContentsOptions,
    pub ebook_metadata: ebook::EbookMetadata,
    pub ebook_cover: EbookCoverSource,
    pub ebook_cover_page: bool,
    pub ebook_cover_title: String,
    pub convert_ebook_links: bool,
    pub ebook_mathml: bool,
    #[serde(skip_serializing_if = "ebook::Epub2Options::is_default")]
    pub epub2: ebook::Epub2Options,
    pub remove_hyperlinks: bool,
    #[serde(
        alias = "rtf_bookmark_exclusions",
        skip_serializing_if = "BTreeSet::is_empty"
    )]
    pub word_bookmark_exclusions: BTreeSet<SectionLayout>,
    #[serde(skip_serializing_if = "OdtMetadata::is_empty")]
    pub odt_metadata: OdtMetadata,
    #[serde(skip_serializing_if = "RtfdMetadata::is_empty")]
    pub rtfd_metadata: RtfdMetadata,
    #[serde(skip_serializing_if = "RtfdEndnotes::is_default")]
    pub rtfd_endnotes: RtfdEndnotes,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rtfd_embed_linked_images: bool,
    #[serde(skip_serializing_if = "WebPageSettings::is_default")]
    pub web_page: WebPageSettings,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub odt_flatten_annotations: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    odt_type_layouts: BTreeMap<CompilePreset, BTreeMap<Uuid, SectionLayout>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    odt_item_layouts: BTreeMap<Uuid, SectionLayout>,
    pub omit_footnotes: bool,
    pub omit_comments: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_template: Option<String>,
    pub include_inline_annotations: bool,
    pub include_revision_colors: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fdx_first_document_title_page: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fdx_scene_titles: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fdx_scene_summaries: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fdx_screenplay_revisions: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fdx_keep_sentences_together: Option<bool>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    fdx_screenplay_layouts: BTreeMap<Uuid, SectionLayout>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_annotation_markers: Option<[String; 2]>,
    #[serde(skip_serializing_if = "FountainSettings::is_default")]
    pub fountain: FountainSettings,
    pub plain_text_notes: PlainTextNotes,
    pub pdf_section_links: bool,
    pub plain_text_section_references: bool,
    pub plain_text_identifiers_only: bool,
    pub markdown: MarkdownSettings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pandoc_word_toc_depth: Option<u8>,
    #[serde(skip_serializing_if = "PandocDocBookSettings::is_default")]
    pub pandoc_docbook: PandocDocBookSettings,
    #[serde(skip_serializing_if = "PandocEpubSettings::is_default")]
    pub pandoc_epub: PandocEpubSettings,
    #[serde(skip_serializing_if = "KindleOptions::is_default")]
    pub kindle: KindleOptions,
    #[serde(skip_serializing_if = "PandocEpubDesign::is_default")]
    pub pandoc_epub_design: PandocEpubDesign,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub multimarkdown_compatibility: bool,
    #[serde(skip_serializing_if = "LatexSettings::is_default")]
    pub latex: LatexSettings,
    pub markdown_project_metadata: markdown::ProjectMarkdownMetadata,
    pub section_layouts: BTreeMap<Uuid, SectionLayout>,
    pub section_type_layouts: BTreeMap<Uuid, SectionLayout>,
}

impl CompileSettings {
    pub fn with_project_path(mut self, path: Option<&Path>) -> Self {
        self.project_path = path.map(Path::to_path_buf);
        self
    }

    fn includes_footnotes(&self) -> bool {
        if self.format == CompileFormat::Fountain {
            self.fountain.include_footnotes
        } else {
            !self.omit_footnotes
        }
    }

    pub fn default_comment_template(&self) -> &'static str {
        match self.format {
            CompileFormat::PandocWord
            | CompileFormat::PandocDocBook
            | CompileFormat::PandocEpub => comment_templates::PANDOC_WORD_TEMPLATE,
            CompileFormat::Markdown
            | CompileFormat::MultiMarkdownWebPage
            | CompileFormat::MultiMarkdownOdt
            | CompileFormat::MultiMarkdownFodt
            | CompileFormat::MultiMarkdownLatex
            | CompileFormat::MultiMarkdownPdf => "{==<$lnk>==}{>><$cmt><<}",
            _ => "<$lnk> [<$cmt>]",
        }
    }

    pub fn default_annotation_markers(&self) -> [&'static str; 2] {
        if self.format.is_markdown() {
            ["{>>", "<<}"]
        } else {
            ["[", "]"]
        }
    }

    fn write_inline_annotation(&self, output: &mut String, body: &str) {
        let [prefix, suffix] = self.inline_annotation_markers.as_ref().map_or_else(
            || self.default_annotation_markers(),
            |markers| markers.each_ref().map(String::as_str),
        );
        output.push_str(prefix);
        output.push_str(body);
        output.push_str(suffix);
    }

    fn counts_annotation(&self, kind: AnnotationKind) -> bool {
        match kind {
            AnnotationKind::Footnote | AnnotationKind::InlineFootnote => {
                self.statistics_options.footnotes
            }
            AnnotationKind::Comment | AnnotationKind::InlineAnnotation => {
                self.statistics_options.comments
            }
        }
    }

    pub fn gathers_paged_endnotes(&self) -> bool {
        self.paged_endnotes && matches!(self.format, CompileFormat::Print | CompileFormat::Pdf)
    }

    pub fn preset(&self) -> CompilePreset {
        if let Some(design) = self.selected_custom_design() {
            return design.preset(self.format);
        }
        if self.custom_selections.contains_key(&self.format) {
            return CompilePreset::Default;
        }
        self.presets
            .get(&self.format)
            .copied()
            .filter(|preset| self.format.accepts_preset(*preset))
            .unwrap_or_else(|| self.format.default_preset())
    }

    pub fn set_preset(&mut self, preset: CompilePreset) {
        if self.format.accepts_preset(preset) {
            self.leave_custom_design();
            self.custom_selections.remove(&self.format);
            self.presets.insert(self.format, preset);
        }
    }

    pub fn is_fdx_screenplay(&self) -> bool {
        self.format == CompileFormat::FinalDraft
            && self.preset() == CompilePreset::ScriptOrScreenplay
    }

    pub fn fdx_allows_title_page(&self, project: &Project) -> bool {
        self.scope.is_none_or(|scope| {
            project
                .items
                .iter()
                .find(|item| item.kind == Kind::Draft)
                .is_some_and(|draft| draft.id == scope)
        })
    }

    pub fn fdx_include_revisions(&self) -> bool {
        if self.is_fdx_screenplay() {
            self.fdx_screenplay_revisions.unwrap_or(true)
        } else {
            self.include_revision_colors
        }
    }

    pub fn fdx_keep_sentences_together(&self) -> bool {
        self.fdx_keep_sentences_together
            .unwrap_or_else(|| self.is_fdx_screenplay())
    }

    pub fn fixed_markdown_syntax(&self) -> Option<MarkdownSyntax> {
        match (self.format, self.preset()) {
            (
                CompileFormat::PandocWord
                | CompileFormat::PandocDocBook
                | CompileFormat::PandocEpub,
                _,
            )
            | (CompileFormat::Markdown, CompilePreset::BasicPandoc) => Some(MarkdownSyntax::Pandoc),
            (
                CompileFormat::MultiMarkdownWebPage
                | CompileFormat::MultiMarkdownOdt
                | CompileFormat::MultiMarkdownFodt
                | CompileFormat::MultiMarkdownLatex
                | CompileFormat::MultiMarkdownPdf,
                _,
            )
            | (CompileFormat::Markdown, CompilePreset::BasicMultiMarkdown) => {
                Some(MarkdownSyntax::MultiMarkdown)
            }
            _ => None,
        }
    }

    fn markdown_catalog_layouts(&self) -> Option<&'static [SectionLayout]> {
        use SectionLayout::*;
        if !self.format.is_markdown() {
            return None;
        }
        match self.preset() {
            preset if self.format.is_multimarkdown_latex() && !preset.is_markdown_outline() => {
                Some(&[Title, TitleAndText, Text, TitleAndSynopsis, TextOnNewPage])
            }
            CompilePreset::BasicMultiMarkdown
            | CompilePreset::BasicPandoc
            | CompilePreset::PandocWordDocument
            | CompilePreset::MmdOpenOfficeDocument => Some(&[Title, TitleAndText, Text]),
            CompilePreset::MarkdownOutline | CompilePreset::LatexMarkdownOutline => Some(&[
                Title,
                TitleAndSynopsis,
                DecimalTitle,
                DecimalTitleAndSynopsis,
            ]),
            _ => None,
        }
    }

    pub fn rich_section_layouts(&self) -> Option<&'static [SectionLayout]> {
        use SectionLayout::*;
        if let Some(layouts) = self.markdown_catalog_layouts() {
            return Some(layouts);
        }
        if self.is_fdx_screenplay() || self.format == CompileFormat::Fountain {
            return Some(&[Text, TextOnNewPage, ScriptTitlePage]);
        }
        if !matches!(
            self.format,
            CompileFormat::Pdf
                | CompileFormat::Rtf
                | CompileFormat::Rtfd
                | CompileFormat::Docx
                | CompileFormat::Odt
        ) {
            return None;
        }
        match self.preset() {
            CompilePreset::OutlineDocument => Some(&[
                Synopsis,
                TitleAndSynopsis,
                Title,
                NumberedSynopsis,
                RestartNumberedSynopsis,
            ]),
            CompilePreset::ScriptOrScreenplay => Some(&[Text, TextOnNewPage, ScriptTitlePage]),
            CompilePreset::Vellum => Some(&[
                PartTitleAndText,
                PartTitleSubtitleAndText,
                ChapterTitleAndText,
                ChapterTitleSubtitleAndText,
            ]),
            _ => None,
        }
    }

    pub fn section_type_layout(&self, section: Uuid) -> Option<SectionLayout> {
        self.active_layouts()
            .and_then(|layouts| layouts.get(&section).copied())
    }

    fn active_layouts(&self) -> Option<&BTreeMap<Uuid, SectionLayout>> {
        if let Some(design) = self.selected_custom_design() {
            return self.custom_layouts.get(&design.id).or_else(|| {
                (self.format == CompileFormat::Epub2).then_some(&design.design.section_type_layouts)
            });
        }
        if self.format == CompileFormat::Fountain {
            return Some(&self.fountain.section_type_layouts);
        }
        if self.is_fdx_screenplay() {
            return Some(&self.fdx_screenplay_layouts);
        }
        if self.format == CompileFormat::Odt {
            return self.odt_type_layouts.get(&self.preset());
        }
        match self.preset() {
            CompilePreset::MarkdownOutline if self.format.is_markdown() => {
                Some(&self.markdown_outline_layouts)
            }
            CompilePreset::Default | CompilePreset::Manuscript | CompilePreset::TitledText => self
                .preset_layouts
                .get(&self.preset())
                .or(Some(&self.section_type_layouts)),
            preset => self.preset_layouts.get(&preset),
        }
    }

    pub fn set_section_type_layout(&mut self, section: Uuid, layout: Option<SectionLayout>) {
        let preset = self.preset();
        let layouts = if let Some(design) = self.selected_custom_design() {
            let id = design.id;
            if self.format == CompileFormat::Epub2 && !self.custom_layouts.contains_key(&id) {
                let defaults = design.design.section_type_layouts.clone();
                self.custom_layouts.insert(id, defaults);
            }
            self.custom_layouts.entry(id).or_default()
        } else if self.format == CompileFormat::Odt {
            self.odt_type_layouts.entry(preset).or_default()
        } else if self.format == CompileFormat::Fountain {
            &mut self.fountain.section_type_layouts
        } else if self.is_fdx_screenplay() {
            &mut self.fdx_screenplay_layouts
        } else if preset == CompilePreset::Default {
            &mut self.section_type_layouts
        } else if preset == CompilePreset::MarkdownOutline && self.format.is_markdown() {
            &mut self.markdown_outline_layouts
        } else {
            self.preset_layouts.entry(preset).or_insert_with(|| {
                if matches!(
                    preset,
                    CompilePreset::Manuscript | CompilePreset::TitledText
                ) {
                    self.section_type_layouts.clone()
                } else {
                    BTreeMap::new()
                }
            })
        };
        if let Some(layout) = layout {
            layouts.insert(section, layout);
        } else {
            layouts.remove(&section);
        }
    }

    pub fn resolved_page_layout(&self, project: &Project) -> PageLayout {
        let mut layout = self.effective_page_layout();
        if self.use_project_page_setup {
            let project_layout = &project.direct_page_layout;
            layout.paper = project_layout.paper;
            layout.paper_size_millipoints = project_layout.paper_size_millipoints;
            layout.landscape = project_layout.landscape;
            layout.margin_points = project_layout.margin_points;
            layout.margins = project_layout.margins;
        } else if self.use_default_paper_size {
            layout.use_system_paper_size();
        }
        layout
    }

    pub fn for_draft_page_measurement(&self) -> Self {
        let mut settings = self.clone();
        if !matches!(self.format, CompileFormat::Print | CompileFormat::Pdf) {
            let preset = self.preset();
            let layouts = self.active_layouts().cloned().unwrap_or_default();
            settings.format = CompileFormat::Print;
            settings.custom_selections.remove(&CompileFormat::Print);
            settings.presets.insert(CompileFormat::Print, preset);
            settings.preset_layouts.insert(preset, layouts);
        }
        settings
    }

    pub fn effective_page_layout(&self) -> PageLayout {
        use crate::print::{PageFont, Paper};
        use CompilePreset::*;

        let mut layout = self.page_layout.clone();
        if self.custom_format().is_some() {
            return layout;
        }
        let defaults = PageLayout::default();
        if layout.paper == defaults.paper {
            layout.paper = match self.preset() {
                PaperbackFiveByEight
                    if matches!(
                        self.format,
                        CompileFormat::Pdf
                            | CompileFormat::Rtf
                            | CompileFormat::Rtfd
                            | CompileFormat::Docx
                            | CompileFormat::Odt
                    ) =>
                {
                    Paper::PaperbackFivePointZeroSixBySevenPointEightOne
                }
                PaperbackFiveByEight => Paper::PaperbackFiveByEight,
                PaperbackSixByNine => Paper::PaperbackSixByNine,
                _ => layout.paper,
            };
        }
        if layout.margins.is_none() && layout.margin_points == defaults.margin_points {
            layout.margin_points = match self.preset() {
                ManuscriptCourier | ManuscriptTimes | ScriptOrScreenplay => 90,
                Modern | PaperbackFiveByEight => 42,
                PaperbackSixByNine => 48,
                _ => layout.margin_points,
            };
        }
        if layout.font == defaults.font {
            layout.font = match self.preset() {
                ManuscriptCourier | ScriptOrScreenplay => PageFont::Courier,
                Modern => PageFont::SansSerif,
                _ => layout.font,
            };
        }
        if layout.footer.is_empty()
            && matches!(
                self.preset(),
                ManuscriptCourier | ManuscriptTimes | ProofCopy
            )
        {
            layout.footer = "Page <$p>".into();
        }
        if layout.header.is_empty() && self.preset() == ProofCopy {
            layout.header = "Proof Copy".into();
        }
        layout
    }

    pub fn export_rtf_with_author_defaults<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
        destination: &Path,
    ) -> io::Result<()> {
        if self.format != CompileFormat::Rtf {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select Rich Text Format for RTF export.",
            ));
        }
        self.export_word_processing_with_author_defaults(
            project,
            items,
            title_fallback,
            author_defaults,
            destination,
        )
    }

    pub fn export_word_processing_with_author_defaults<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
        destination: &Path,
    ) -> io::Result<()> {
        if !matches!(
            self.format,
            CompileFormat::Rtf | CompileFormat::Rtfd | CompileFormat::Docx
        ) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select RTF, RTFD, or DOCX for word-processing export.",
            ));
        }
        self.renderer_with_author_defaults(project, title_fallback, author_defaults)
            .export_word_processing(&items.collect::<Vec<_>>(), destination, None, &mut |_| {
                false
            })
            .map(|_| ())
    }

    pub fn export_odt_with_author_defaults<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
        destination: &Path,
        allow_fallback: impl FnMut(OdtFallback) -> bool,
    ) -> io::Result<bool> {
        self.renderer_with_author_defaults(project, title_fallback, author_defaults)
            .export_odt_with_packager(
                &items.collect::<Vec<_>>(),
                destination,
                rich_odt::preferred_packager(),
                allow_fallback,
            )
    }

    pub fn pandoc_word_available() -> bool {
        pandoc_word::discover().is_some()
    }

    pub fn export_pandoc_word_with_author_defaults<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
        destination: &Path,
    ) -> io::Result<Option<String>> {
        let executable = pandoc_word::discover().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Install Pandoc and make it available on PATH to compile a Pandoc Word document.",
            )
        })?;
        let mut settings = self.clone();
        settings.format = CompileFormat::PandocWord;
        let mut images = Vec::new();
        let markdown = settings
            .renderer_with_author_defaults(project, title_fallback, author_defaults)
            .render_sections_with_images(&items.collect::<Vec<_>>(), &mut images)
            .join("\n\n");
        let images = images
            .into_iter()
            .map(|(name, image)| {
                Ok((
                    name,
                    PreparedWordImage::load_in_project(0, image, Some(project))?.bytes,
                ))
            })
            .collect::<io::Result<Vec<_>>>()?;
        pandoc_word::write(
            &executable,
            &markdown,
            &images,
            settings.pandoc_word_toc_depth,
            destination,
        )
    }

    pub fn export_ebook<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        destination: &Path,
    ) -> io::Result<()> {
        self.export_ebook_with_author_defaults(project, items, title_fallback, None, destination)
    }

    pub fn export_ebook_with_author_defaults<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
        destination: &Path,
    ) -> io::Result<()> {
        self.render_ebook(
            project,
            items,
            title_fallback,
            author_defaults,
            |chapters, title, language, authors, presentation| {
                ebook::write_epub_with_layout(
                    chapters,
                    title,
                    language,
                    authors,
                    presentation,
                    destination,
                )
            },
        )
    }

    pub fn export_kindle<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
        converter: &KindleConverter,
        destination: &Path,
    ) -> io::Result<()> {
        kindle::publish(self.format, self.kindle, converter, destination, |source| {
            self.render_ebook(
                project,
                items,
                title_fallback,
                author_defaults,
                |chapters, title, language, authors, presentation| {
                    ebook::write_ebook_package(
                        chapters,
                        title,
                        language,
                        authors,
                        presentation,
                        source,
                    )
                },
            )
        })
    }

    fn render_ebook<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
        write: impl FnOnce(
            &[ebook::EbookIllustratedChapter<'_>],
            &str,
            &str,
            &str,
            EbookPresentation<'_>,
        ) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut items = items.collect::<Vec<_>>();
        let mut renderer =
            self.renderer_with_author_defaults(project, title_fallback, author_defaults);
        let mut previous = None;
        let mut chapter_count = 0;
        let mut contents_after = None;
        let mut authored_contents = None;
        let mut formal_sections = BTreeMap::new();
        let mut parent_items = BTreeMap::new();
        collect_ebook_parents(&project.items, None, &mut parent_items);
        let mut navigation = Vec::with_capacity(items.len());
        items.retain(|section| {
            let item = section.item;
            let layout = self.layout(project, item);
            let current = (layout, item.kind);
            let inclusion = self.layout_inclusion(layout);
            if !inclusion.title
                && !inclusion.text
                && !inclusion.metadata
                && !inclusion.synopsis
                && !inclusion.notes
                && self
                    .layout_definition(layout)
                    .is_some_and(|definition| !definition.has_visible_title_affixes())
            {
                return false;
            }
            let separator = previous.map_or(EbookSeparatorRef::NewSection, |previous| {
                self.ebook_separator(previous, current).as_join()
            });
            let new_section = matches!(separator, EbookSeparatorRef::NewSection);
            if new_section
                && self.ebook_contents.visible
                && contents_after.is_none()
                && inclusion.text
                && item.title == self.ebook_contents.title()
            {
                let marker = !inclusion.title && item.text.trim() == "<$toc>";
                authored_contents = parse_authored_contents(project, item, inclusion.title);
                if marker || authored_contents.is_some() {
                    contents_after = Some(chapter_count);
                    previous = None;
                    return false;
                }
            }
            if new_section {
                chapter_count += 1;
            }
            let chapter_index = chapter_count - 1;
            previous = Some(current);
            let id = item.id;
            renderer
                .ebook_destinations
                .insert(id, ebook::item_reference(chapter_index, id));
            let parent = if new_section {
                let mut ancestor = parent_items.get(&id).copied();
                let mut parent = None;
                while let Some(item) = ancestor {
                    if let Some(&(index, role)) = formal_sections.get(&item)
                        && role == section.role
                    {
                        parent = Some(index);
                        break;
                    }
                    ancestor = parent_items.get(&item).copied();
                }
                formal_sections.insert(id, (chapter_index, section.role));
                parent
            } else {
                None
            };
            navigation.push((separator, parent));
            true
        });
        let authored_contents = authored_contents
            .map(|(heading, links)| {
                let mut entries = Vec::with_capacity(links.len());
                for (label, id, parent) in links {
                    let href = renderer.ebook_destinations.get(&id).ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("Contents link {label:?} points outside the compiled book."),
                        )
                    })?;
                    entries.push(ebook::EbookContentsEntry {
                        label,
                        href: href.clone(),
                        parent,
                    });
                }
                Ok::<_, io::Error>(ebook::EbookAuthoredContents { heading, entries })
            })
            .transpose()?;
        let named_notes = renderer.named_footnotes(&items);
        renderer.prepare(&items, |renderer, item| {
            let chapter = renderer
                .prepare_chapter(item, &named_notes, false, |_| Ok(EbookAsset::default()))?;
            let mut counts = renderer.measure_parts(
                chapter.visible_title(),
                chapter.has_body.then_some(chapter.text.as_str()),
                chapter.synopsis.as_deref(),
                chapter.notes.as_deref(),
            );
            let options = renderer.settings.statistics_options;
            for note in chapter.footnotes {
                if renderer.settings.counts_annotation(note.kind) {
                    counts.add_text(note.body, options.omit_spaces);
                }
            }
            Ok::<_, io::Error>(counts)
        })?;
        let mut layout_number = 0;
        let chapters = items
            .into_iter()
            .zip(&navigation)
            .map(|(section, (separator, _))| {
                let mut chapter =
                    renderer.prepare_chapter(section.item, &named_notes, true, |image| {
                        if self.format != CompileFormat::Epub2
                            && self.ebook_mathml
                            && let Some(markup) = image.equation.as_ref().and_then(ebook::mathml)
                        {
                            return Ok(EbookAsset::MathMl(markup));
                        }
                        project.inline_image_bytes(image).map(EbookAsset::Raster)
                    })?;
                let layout = self.layout(project, section.item);
                let after_break = matches!(separator, EbookSeparatorRef::NewSection);
                if let Some(opening) = renderer.opening_words(layout, Some(after_break)) {
                    chapter.format_opening_words(opening);
                }
                if let Some(number) = layout.number_ebook_content(&mut layout_number) {
                    if layout.has_title() {
                        chapter.title = format!("{number}. {}", chapter.title);
                    } else if let Some(synopsis) = &mut chapter.synopsis {
                        *synopsis = Cow::Owned(format!("{number}. {synopsis}"));
                    }
                }
                chapter.include_extra_text(self.notes_after_text);
                Ok(chapter)
            })
            .collect::<io::Result<Vec<_>>>()?;
        let image_refs = chapters
            .iter()
            .map(|chapter| {
                chapter
                    .images
                    .iter()
                    .filter_map(|(anchor, image, asset)| match asset {
                        EbookAsset::Raster(bytes) => Some(EbookImage {
                            anchor: *anchor,
                            alt: &image.name,
                            bytes,
                        }),
                        EbookAsset::MathMl(_) => None,
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let equations = chapters
            .iter()
            .map(|chapter| {
                chapter
                    .images
                    .iter()
                    .filter_map(|(anchor, _, asset)| match asset {
                        EbookAsset::MathMl(markup) => Some((*anchor, markup.as_str())),
                        EbookAsset::Raster(_) => None,
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let contents = chapters
            .iter()
            .zip(&image_refs)
            .map(|(chapter, images)| EbookIllustratedChapter {
                title: &chapter.title,
                text: &chapter.text,
                images,
            })
            .collect::<Vec<_>>();
        let headings = chapters
            .iter()
            .map(|chapter| chapter.visible_title().is_some())
            .collect::<Vec<_>>();
        let mut number = 0;
        let footnotes = chapters
            .iter()
            .map(|chapter| {
                chapter
                    .footnotes
                    .iter()
                    .map(|note| {
                        number += 1;
                        EbookFootnote {
                            offset: note.end,
                            number,
                            body: note.body,
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let markup = chapters
            .iter()
            .zip(navigation)
            .zip(footnotes.iter().zip(&equations))
            .map(
                |((chapter, (separator, parent)), (footnotes, equations))| EbookChapterMarkup {
                    id: Some(chapter.id),
                    heading_override: chapter.heading_override.as_deref(),
                    heading_small_caps: &chapter.heading_small_caps,
                    separate_heading_lines: chapter.run_in.is_some(),
                    preserve_heading_whitespace: chapter.preserve_heading_whitespace,
                    links: &chapter.links,
                    formats: &chapter.formats,
                    script: &chapter.script,
                    footnotes,
                    equations,
                    separator,
                    parent,
                },
            )
            .collect::<Vec<_>>();
        let mut metadata = self.ebook_metadata.clone();
        let mut include_pass = includes::ExpansionPass::default();
        if let Some(description) =
            substitute_placeholders(&metadata.description, |tag, _, escaped| {
                let include = includes::marker(tag)?;
                if escaped {
                    return Some(Cow::Borrowed(""));
                }
                renderer
                    .includes
                    .resolve(&renderer, None, include, None, &mut include_pass)
                    .map(|insertion| Cow::Owned(insertion.text))
            })
        {
            metadata.description = description;
        }
        let cover = self.cover_bytes(project)?;
        write(
            &contents,
            self.full_title(title_fallback),
            &self.book_language,
            &renderer.author.full_name,
            EbookPresentation {
                epub2: (self.format == CompileFormat::Epub2).then_some(&self.epub2),
                headings: &headings,
                markup: &markup,
                contents: self.ebook_contents.clone(),
                contents_after,
                authored_contents,
                metadata,
                cover: cover.as_deref().map(|bytes| ebook::EbookCover {
                    bytes,
                    page_title: self
                        .ebook_cover_page
                        .then_some(self.ebook_cover_title.as_str()),
                }),
            },
        )
    }

    fn cover_bytes(&self, project: &Project) -> io::Result<Option<Vec<u8>>> {
        self.cover_bytes_for(project, self.ebook_cover)
    }

    fn cover_bytes_for(
        &self,
        project: &Project,
        source: EbookCoverSource,
    ) -> io::Result<Option<Vec<u8>>> {
        let items = project.items.iter().filter(|item| item.kind != Kind::Trash);
        let cover = match source {
            EbookCoverSource::None => return Ok(None),
            EbookCoverSource::FrontMatter => self
                .front
                .and_then(|id| items.clone().find_map(|item| item_in_subtree(item, id)))
                .and_then(first_cover_image),
            EbookCoverSource::Item(id) => {
                let attachment = items
                    .clone()
                    .find_map(|item| item_in_subtree(item, id))
                    .and_then(ebook_cover_image)
                    .ok_or_else(|| {
                        io::Error::other("The selected EPUB cover image is unavailable.")
                    })?;
                Some(attachment)
            }
        };
        cover
            .map(|attachment| {
                if attachment.data_base64.len() > crate::rich_text::MAX_IMAGE_BYTES.div_ceil(3) * 4
                {
                    return Err(io::Error::other("The EPUB cover exceeds the 25 MB limit."));
                }
                STANDARD
                    .decode(&attachment.data_base64)
                    .map_err(io::Error::other)
            })
            .transpose()
    }

    pub fn item_layout(&self, item: Uuid) -> Option<SectionLayout> {
        let layouts = if self.format == CompileFormat::Odt {
            Some(&self.odt_item_layouts)
        } else if self.format == CompileFormat::Fountain {
            Some(&self.fountain.item_layouts)
        } else if self.markdown_catalog_layouts().is_none() {
            Some(&self.section_layouts)
        } else if let Some(key) = self.custom_format() {
            self.markdown_custom_item_layouts.get(&key.id)
        } else {
            self.markdown_item_layouts.get(&self.preset())
        };
        layouts.and_then(|layouts| layouts.get(&item).copied())
    }

    pub fn copy_item_layouts(&mut self, original: Uuid, copied: Uuid) {
        for layouts in [
            &mut self.section_layouts,
            &mut self.odt_item_layouts,
            &mut self.fountain.item_layouts,
        ]
        .into_iter()
        .chain(self.markdown_item_layouts.values_mut())
        .chain(self.markdown_custom_item_layouts.values_mut())
        {
            if let Some(layout) = layouts.get(&original).copied() {
                layouts.insert(copied, layout);
            }
        }
    }

    pub fn set_item_layout(&mut self, item: Uuid, layout: Option<SectionLayout>) {
        let layouts = if self.format == CompileFormat::Odt {
            &mut self.odt_item_layouts
        } else if self.format == CompileFormat::Fountain {
            &mut self.fountain.item_layouts
        } else if self.markdown_catalog_layouts().is_none() {
            &mut self.section_layouts
        } else if let Some(key) = self.custom_format() {
            self.markdown_custom_item_layouts.entry(key.id).or_default()
        } else {
            let preset = self.preset();
            self.markdown_item_layouts.entry(preset).or_default()
        };
        if let Some(layout) = layout {
            layouts.insert(item, layout);
        } else {
            layouts.remove(&item);
        }
    }

    fn assigned_layout(&self, project: &Project, item: &Item) -> Option<SectionLayout> {
        self.item_layout(item.id)
            .or_else(|| {
                project
                    .effective_section(item.id)
                    .and_then(|section| self.section_type_layout(section))
            })
            .filter(|layout| {
                if let SectionLayout::Custom(id) = layout {
                    return self.custom_section_layout(*id).is_some();
                }
                *layout == SectionLayout::AsIs
                    || self
                        .markdown_catalog_layouts()
                        .is_none_or(|layouts| layouts.contains(layout))
            })
    }

    fn layout(&self, project: &Project, item: &Item) -> SectionLayout {
        let assigned = self
            .assigned_layout(project, item)
            .map(|layout| match layout {
                SectionLayout::AsIs => SectionLayout::Text,
                layout => layout,
            });
        if self.is_fdx_screenplay() || self.format == CompileFormat::Fountain {
            return match assigned {
                Some(
                    layout @ (SectionLayout::TextOnNewPage
                    | SectionLayout::ScriptTitlePage
                    | SectionLayout::Custom(_)),
                ) => layout,
                _ => SectionLayout::Text,
            };
        }
        assigned.unwrap_or_else(|| {
            if let Some(layout) = self.ebook_default_layout(item) {
                layout
            } else if item.kind == Kind::Folder && item.text.is_empty() {
                SectionLayout::Title
            } else {
                match self.preset() {
                    CompilePreset::EnumeratedOutline
                    | CompilePreset::FullIndentedOutline
                    | CompilePreset::MarkdownOutline
                    | CompilePreset::LatexMarkdownOutline => SectionLayout::Title,
                    CompilePreset::OutlineDocument => SectionLayout::TitleAndSynopsis,
                    CompilePreset::ScriptOrScreenplay if self.format != CompileFormat::Print => {
                        SectionLayout::Text
                    }
                    CompilePreset::Vellum => SectionLayout::ChapterTitleAndText,
                    CompilePreset::Default if !self.format.is_ebook() => SectionLayout::Text,
                    _ => SectionLayout::TitleAndText,
                }
            }
        })
    }

    fn layout_definition(&self, layout: SectionLayout) -> Option<&CustomSectionLayout> {
        match layout {
            SectionLayout::Custom(id) => self.custom_section_layout(id),
            _ => None,
        }
    }

    pub fn supports_overview_font(&self) -> bool {
        self.format.is_word_processing()
            || matches!(
                self.format,
                CompileFormat::WebPage | CompileFormat::Print | CompileFormat::Pdf
            )
    }

    fn layout_inclusion(&self, layout: SectionLayout) -> LayoutInclusion {
        self.layout_definition(layout).map_or_else(
            || LayoutInclusion {
                title: layout.has_title(),
                metadata: false,
                synopsis: layout.has_synopsis(),
                notes: layout.has_notes(),
                text: layout.has_body(),
            },
            |definition| LayoutInclusion {
                title: definition.include_title,
                metadata: definition.include_metadata,
                synopsis: definition.include_synopsis,
                notes: definition.include_notes,
                text: definition.include_text,
            },
        )
    }

    pub fn title_and_text(&self, project: &Project, item: &Item) -> bool {
        self.layout_inclusion(self.layout(project, item)).title
    }

    pub fn full_title<'a>(&'a self, title_fallback: &'a str) -> &'a str {
        if self.book_title.trim().is_empty() {
            title_fallback
        } else {
            &self.book_title
        }
    }

    pub fn renderer<'a>(
        &'a self,
        project: &'a Project,
        title_fallback: &'a str,
    ) -> CompileRenderer<'a> {
        self.renderer_with_author_defaults(project, title_fallback, None)
    }

    pub fn renderer_with_author_defaults<'a>(
        &'a self,
        project: &'a Project,
        title_fallback: &'a str,
        author_defaults: Option<&AuthorInfo>,
    ) -> CompileRenderer<'a> {
        let full_title = self.full_title(title_fallback);
        let abbreviated_title = if self.abbreviated_title.trim().is_empty() {
            full_title
        } else {
            &self.abbreviated_title
        };
        let mut markdown = Cow::Borrowed(&self.markdown);
        if let Some(syntax) = self.fixed_markdown_syntax()
            && syntax != markdown.syntax
        {
            markdown.to_mut().syntax = syntax;
        }
        CompileRenderer {
            markdown,
            decimal_outline: Default::default(),
            outline_number: 0,
            synopsis_number: 0,
            page_breaks: word_processing::PageBreaks::default(),
            settings: self,
            project,
            full_title,
            abbreviated_title,
            replacements: replacements::ReplacementRule::for_settings(self),
            author: AuthorInfo::effective(
                (&self.book_author, &self.book_forename, &self.book_surname),
                author_defaults,
            ),
            counters: counters::Counters::default(),
            includes: includes::Includes::default(),
            statistics: statistics::Statistics::default(),
            ebook_destinations: BTreeMap::new(),
            page_footnotes: Vec::new(),
            page_formats: Vec::new(),
            page_paragraphs: Vec::new(),
            page_fonts: Vec::new(),
            page_script_numbers: Vec::new(),
            pdf_proof_path: None,
            pdf_proof_links: Vec::new(),
            found_endnotes_marker: false,
            endnotes_at_marker: None,
            odt_index: None,
            latex_styles: None,
        }
    }
}

type ContentsLinks<'a> = Vec<(&'a str, Uuid, Option<usize>)>;

fn parse_authored_contents<'a>(
    project: &Project,
    item: &'a Item,
    layout_heading: bool,
) -> Option<(&'a str, ContentsLinks<'a>)> {
    let rich = item.rich_text.as_ref()?;
    let mut lines = item
        .text
        .split_inclusive('\n')
        .scan(0, |offset, line| {
            let start = *offset;
            *offset += line.len();
            let label = line.trim();
            let leading = line.len() - line.trim_start().len();
            Some((start + leading, label, &line[..leading]))
        })
        .filter(|(_, line, _)| !line.is_empty());
    let heading = if layout_heading {
        item.title.as_str()
    } else {
        let (start, label, _) = lines.next()?;
        let style_id = rich.format_at(start).paragraph_style_identity()?;
        project.formatting.styles.iter().find(|style| {
            style.id == style_id
                && style.kind.is_paragraph()
                && style.name.strip_prefix("Heading ").is_some_and(|level| {
                    level
                        .parse::<u8>()
                        .is_ok_and(|level| (1..=6).contains(&level))
                })
        })?;
        label
    };

    let mut links = rich.links().iter();
    let mut entries = Vec::new();
    let mut ancestors = Vec::<(usize, usize)>::new();
    for (start, label, indent) in lines {
        let link = links.next()?;
        if link.range != (start..start + label.len()) {
            return None;
        }
        let ReferenceTarget::Item(id) = link.target else {
            return None;
        };
        let indent = indent
            .chars()
            .map(|ch| if ch == '\t' { 4 } else { 1 })
            .sum();
        while ancestors.last().is_some_and(|&(depth, _)| depth >= indent) {
            ancestors.pop();
        }
        let parent = ancestors.last().map(|&(_, index)| index);
        ancestors.push((indent, entries.len()));
        entries.push((label, id, parent));
    }
    (!entries.is_empty() && links.next().is_none()).then_some((heading, entries))
}

fn collect_ebook_parents(items: &[Item], parent: Option<Uuid>, map: &mut BTreeMap<Uuid, Uuid>) {
    for item in items {
        if let Some(parent) = parent {
            map.insert(item.id, parent);
        }
        collect_ebook_parents(&item.children, Some(item.id), map);
    }
}

pub fn ebook_cover_image(item: &Item) -> Option<&Attachment> {
    item.attachments.iter().find(|attachment| {
        Path::new(&attachment.name)
            .extension()
            .is_some_and(|extension| {
                ["png", "jpg", "jpeg"]
                    .iter()
                    .any(|format| extension.eq_ignore_ascii_case(format))
            })
    })
}

fn first_cover_image(item: &Item) -> Option<&Attachment> {
    ebook_cover_image(item).or_else(|| item.children.iter().find_map(first_cover_image))
}

fn item_in_subtree(item: &Item, id: Uuid) -> Option<&Item> {
    if item.id == id {
        Some(item)
    } else {
        item.children
            .iter()
            .find_map(|child| item_in_subtree(child, id))
    }
}

struct RenderInput<'a> {
    text: Cow<'a, str>,
    links: Vec<BodyLink>,
    images: Vec<(usize, &'a InlineImage)>,
    annotations: Vec<OutputAnnotation<'a>>,
    formats: Vec<FormatSpan>,
    paragraph_styles: Vec<ParagraphStyle>,
    fonts: Vec<FontSpan>,
    soft_breaks: Vec<usize>,
    script_paragraphs: Vec<(usize, crate::scriptwriting::Element)>,
    preserved: Vec<Range<usize>>,
    lists: markdown_lists::Lists,
    tables: Vec<markdown_tables::Placement<'a>>,
    word_tables: Vec<word_processing::PlacedTable<'a>>,
    named_styles: markdown_styles::NamedStyles,
    affixes: Vec<markdown_styles::Affix>,
}

struct OutputAnnotation<'a> {
    end: usize,
    anchor_start: Option<usize>,
    kind: AnnotationKind,
    body: &'a str,
    html: Option<markdown_annotations::HtmlAnnotation>,
}

type PlaceholderEdit = (Range<usize>, usize, Option<includes::InsertionFormatting>);

struct BodyLink {
    range: Range<usize>,
    target: ReferenceTarget,
    complete: bool,
}

impl<'a> RenderInput<'a> {
    fn plain(text: &'a str) -> Self {
        Self {
            text: Cow::Borrowed(text),
            links: Vec::new(),
            images: Vec::new(),
            annotations: Vec::new(),
            formats: Vec::new(),
            paragraph_styles: Vec::new(),
            fonts: Vec::new(),
            soft_breaks: Vec::new(),
            script_paragraphs: Vec::new(),
            preserved: Vec::new(),
            lists: Default::default(),
            tables: Vec::new(),
            word_tables: Vec::new(),
            named_styles: Default::default(),
            affixes: Vec::new(),
        }
    }

    fn capture_images(&mut self, item: &'a Item) {
        self.images = item
            .rich_text
            .iter()
            .flat_map(|rich| rich.images())
            .filter(|image| image.is_anchored_in(&item.text))
            .map(|image| (image.anchor, image))
            .collect();
        self.images.sort_by_key(|(offset, _)| *offset);
    }

    fn strip_image_markers(&mut self) {
        let markers = self
            .text
            .match_indices(IMAGE_MARKER)
            .filter(|(start, _)| {
                self.images
                    .binary_search_by_key(start, |(offset, _)| *offset)
                    .is_err()
            })
            .map(|(start, marker)| start..start + marker.len())
            .collect::<Vec<_>>();
        self.replace_matches(&markers, "", false);
    }

    fn replace_matches(&mut self, matches: &[Range<usize>], replacement: &str, keep_links: bool) {
        for edit in matches.iter().rev() {
            self.replace_match(edit, replacement, keep_links);
        }
    }

    fn replace_match(&mut self, edit: &Range<usize>, replacement: &str, keep_links: bool) {
        if self.text[edit.clone()] != *replacement {
            self.text.to_mut().replace_range(edit.clone(), replacement);
            self.remap_anchors(edit, replacement.len(), keep_links, keep_links);
        }
    }

    fn remap_anchors(
        &mut self,
        edit: &Range<usize>,
        new_len: usize,
        keep_enclosing: bool,
        keep_exact: bool,
    ) {
        self.annotations.retain_mut(|note| {
            if note.end >= edit.end {
                note.end = note.end - edit.len() + new_len;
            } else if note.end > edit.start {
                note.end = edit.start + new_len;
            }
            let Some(start) = &mut note.anchor_start else {
                return true;
            };
            if *start >= edit.end {
                *start = *start - edit.len() + new_len;
            } else if *start > edit.start {
                *start = edit.start;
            }
            *start < note.end
        });

        self.images.retain_mut(|(offset, _)| {
            if *offset >= edit.end {
                *offset = *offset - edit.len() + new_len;
                true
            } else {
                *offset + IMAGE_MARKER.len_utf8() <= edit.start
            }
        });
        markdown_rich_text::remap_spans(&mut self.formats, edit, new_len);
        remap_paragraph_styles(&mut self.paragraph_styles, edit, new_len);
        markdown_rich_text::remap_spans(&mut self.fonts, edit, new_len);
        self.soft_breaks.retain_mut(|offset| {
            if *offset >= edit.end {
                *offset = *offset - edit.len() + new_len;
                true
            } else {
                *offset < edit.start
            }
        });
        for (start, _) in &mut self.script_paragraphs {
            if *start > edit.start {
                *start = if *start >= edit.end {
                    *start - edit.len() + new_len
                } else {
                    edit.start
                };
            }
        }
        crate::rich_text::remap_preserved_ranges(&mut self.preserved, edit, new_len);
        self.lists.remap(edit, new_len);
        self.named_styles.remap(edit, new_len);
        for affix in &mut self.affixes {
            affix.remap(edit, new_len);
        }
        for table in &mut self.tables {
            table.remap(edit, new_len);
        }
        for table in &mut self.word_tables {
            if table.offset != usize::MAX && table.offset > edit.start {
                table.offset = if table.offset >= edit.end {
                    table.offset - edit.len() + new_len
                } else {
                    edit.start
                };
            }
        }

        self.links.retain_mut(|link| {
            let anchor = &mut link.range;
            if anchor.end <= edit.start {
                return true;
            }
            if anchor.start >= edit.end {
                anchor.start = anchor.start - edit.len() + new_len;
                anchor.end = anchor.end - edit.len() + new_len;
                return true;
            }
            if keep_enclosing
                && anchor.start <= edit.start
                && anchor.end >= edit.end
                && (keep_exact || anchor != edit)
            {
                anchor.end = anchor.end - edit.len() + new_len;
                return anchor.start < anchor.end;
            }
            false
        });
    }
}

#[derive(Clone, Copy)]
pub struct CompileSection<'a> {
    pub item: &'a Item,
    pub role: CompileSectionRole,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum CompileSectionRole {
    FrontMatter,
    MainText,
    BackMatter,
}

#[derive(Default)]
struct DecimalOutline {
    positions: BTreeMap<Uuid, usize>,
    sibling_counts: BTreeMap<Option<Uuid>, usize>,
}

impl DecimalOutline {
    fn title(&mut self, project: &Project, item: &Item, title: &mut Cow<'_, str>, numbered: bool) {
        let ancestors = crate::project_search::ancestor_path(project, item.id).unwrap_or_default();
        let mut included = ancestors
            .into_iter()
            .filter_map(|id| self.positions.get(&id).map(|position| (id, *position)))
            .collect::<Vec<_>>();
        let siblings = self
            .sibling_counts
            .entry(included.last().map(|(id, _)| *id))
            .or_default();
        *siblings += 1;
        self.positions.insert(item.id, *siblings);
        if numbered {
            included.push((item.id, *siblings));
            let mut heading = String::new();
            for (_, position) in included {
                write!(heading, "{position}.").expect("writing to a String succeeds");
            }
            heading.push(' ');
            heading.push_str(title);
            *title = Cow::Owned(heading);
        }
    }
}

pub struct CompileRenderer<'a> {
    markdown: Cow<'a, MarkdownSettings>,
    decimal_outline: DecimalOutline,
    outline_number: usize,
    synopsis_number: usize,
    page_breaks: word_processing::PageBreaks,
    settings: &'a CompileSettings,
    project: &'a Project,
    full_title: &'a str,
    abbreviated_title: &'a str,
    replacements: Vec<replacements::ReplacementRule<'a>>,
    author: AuthorInfo,
    counters: counters::Counters,
    includes: includes::Includes<'a>,
    statistics: statistics::Statistics,
    ebook_destinations: BTreeMap<Uuid, String>,
    page_footnotes: Vec<crate::print::Footnote>,
    page_formats: Vec<FormatSpan>,
    page_paragraphs: Vec<ParagraphStyle>,
    page_fonts: Vec<FontSpan>,
    page_script_numbers: Vec<crate::print::ScriptMarginNumber>,
    pdf_proof_path: Option<PathBuf>,
    pdf_proof_links: Vec<crate::print::PdfProofLink>,
    found_endnotes_marker: bool,
    endnotes_at_marker: Option<String>,
    odt_index: Option<multimarkdown_odt::IndexMarks>,
    latex_styles: Option<multimarkdown_latex::Styles>,
}

impl CompileRenderer<'_> {
    fn named_footnotes<'a>(&self, items: &[CompileSection<'a>]) -> NamedFootnotes<'a> {
        if !self.settings.includes_footnotes() {
            return NamedFootnotes::default();
        }
        NamedFootnotes::new(items.iter().filter_map(|section| {
            let item = section.item;
            self.settings
                .layout_inclusion(self.settings.layout(self.project, item))
                .text
                .then_some(item)
        }))
    }

    fn prepare<'a, E>(
        &mut self,
        items: &[CompileSection<'a>],
        mut measure: impl FnMut(&mut Self, &'a Item) -> Result<statistics::Totals, E>,
    ) -> Result<(), E> {
        self.counters = counters::Counters::default();
        self.statistics = statistics::Statistics {
            documents: items.len(),
            totals: None,
        };
        let has_replacements = !self.replacements.is_empty();
        let source_matches = |predicate: fn(&str) -> bool| {
            (self.settings.format.is_markdown()
                && self
                    .settings
                    .markdown
                    .style_rules
                    .values()
                    .any(|rule| rule.matches(predicate)))
                || items.iter().any(|section| {
                    let item = section.item;
                    let inclusion = self
                        .settings
                        .layout_inclusion(self.settings.layout(self.project, item));
                    predicate(&item.title)
                        || (inclusion.text
                            && (predicate(&item.text)
                                || (self.settings.format.is_markdown()
                                    && self.settings.markdown.converts_tables_and_lists()
                                    && markdown_tables::tables(item).any(|table| {
                                        table.rows().iter().flatten().any(|cell| predicate(cell))
                                    }))))
                        || (inclusion.synopsis && item.synopsis.as_deref().is_some_and(predicate))
                        || (inclusion.notes && item.notes.as_deref().is_some_and(predicate))
                })
        };
        if has_replacements || source_matches(|text| text.contains("<$") && text.contains('#')) {
            for section in items {
                measure(self, section.item)?;
            }
            self.counters.rewind_for_output();
        }
        let counts_requested = |text: &str| text.contains("<$wc") || text.contains("<$cc");
        let running_counts = matches!(
            self.settings.format,
            CompileFormat::Print | CompileFormat::Pdf
        ) && {
            let layout = self.settings.effective_page_layout();
            [&layout.header, &layout.footer]
                .into_iter()
                .any(|text| counts_requested(text))
        };
        if has_replacements || running_counts || source_matches(counts_requested) {
            let mut totals = statistics::Totals::default();
            let mut counted_section = false;
            for section in items {
                let output = measure(self, section.item)?;
                if self.settings.statistics_options.counts(section.role) {
                    if counted_section {
                        totals.separate();
                    }
                    totals.merge(output);
                    counted_section = true;
                }
            }
            self.statistics.totals = Some(totals);
            self.counters.rewind_for_output();
        }
        Ok(())
    }

    fn prepare_text_sections<'a>(
        &mut self,
        sections: &[CompileSection<'a>],
        named_notes: &NamedFootnotes<'a>,
    ) {
        self.prepare(sections, |renderer, item| {
            let layout = renderer.settings.layout(renderer.project, item);
            let section = renderer.render_parts(item, layout, named_notes, None);
            let body = section.text.as_deref().map(without_image_markers);
            let mut counts = renderer.measure_parts(
                section.title.as_deref(),
                body.as_deref(),
                section.synopsis.as_deref(),
                section.notes.as_deref(),
            );
            for note in section.annotations {
                if renderer.settings.counts_annotation(note.kind) {
                    counts.add_text(note.body, renderer.settings.statistics_options.omit_spaces);
                }
            }
            Ok::<_, std::convert::Infallible>(counts)
        })
        .unwrap_or_else(|never| match never {});
    }

    #[doc(hidden)]
    pub fn export_odt_with_packager(
        &mut self,
        items: &[CompileSection<'_>],
        destination: &Path,
        packager: Option<&Path>,
        mut allow_fallback: impl FnMut(OdtFallback) -> bool,
    ) -> io::Result<bool> {
        if self.settings.format != CompileFormat::Odt {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select OpenDocument Text for ODT export.",
            ));
        }
        self.export_word_processing(items, destination, packager, &mut allow_fallback)
    }

    fn export_word_processing(
        &mut self,
        sections: &[CompileSection<'_>],
        destination: &Path,
        packager: Option<&Path>,
        allow_fallback: &mut dyn FnMut(OdtFallback) -> bool,
    ) -> io::Result<bool> {
        self.outline_number = 0;
        self.synopsis_number = 0;
        self.page_breaks = word_processing::PageBreaks::default();
        let named_notes = self.named_footnotes(sections);
        self.prepare_text_sections(sections, &named_notes);
        let marker = (self.settings.format == CompileFormat::Rtfd)
            .then(|| format!("ScribblerEndnotes{}", Uuid::new_v4().simple()));
        self.endnotes_at_marker.clone_from(&marker);
        let use_columns =
            self.settings.text_columns.enabled && self.settings.format.supports_text_columns();
        let mut first = true;
        let mut rendered = sections
            .iter()
            .map(|section| {
                let layout = self.settings.layout(self.project, section.item);
                let eligible = first || self.page_breaks.before(layout);
                let mut rendered =
                    self.render_parts(section.item, layout, &named_notes, Some(eligible));
                let prefix = self.decorate_title(section.item, &mut rendered.title);
                rendered.shift_title_small_caps(prefix);
                self.number_synopsis(layout, &mut rendered.synopsis);
                rendered.run_in = RunInHeading::split(
                    rendered.run_in_target,
                    &mut rendered.title,
                    &mut rendered.title_small_caps,
                );
                rendered.page_break_before = self.page_breaks.advance(
                    layout,
                    if use_columns {
                        rendered.has_word_content()
                    } else {
                        rendered.has_content()
                    },
                );
                first &= !rendered.has_word_content();
                let unassigned = self
                    .settings
                    .assigned_layout(self.project, section.item)
                    .is_none();
                rendered.default_body_separator = self.settings.preset() == CompilePreset::Default
                    && section.role == CompileSectionRole::MainText
                    && section.item.kind == Kind::Text
                    && layout == SectionLayout::Text
                    && (matches!(
                        self.settings.format,
                        CompileFormat::Rtf | CompileFormat::Rtfd | CompileFormat::Odt
                    ) || unassigned);
                if rendered.default_body_separator && unassigned {
                    rendered.bookmark_span = rendered
                        .text
                        .as_deref()
                        .and_then(word_processing::first_word);
                }
                (section.item.id, rendered)
            })
            .collect::<Vec<_>>();
        if use_columns {
            self.settings.text_columns.apply(sections, &mut rendered);
        }
        let mut used_bookmarks = sections
            .iter()
            .map(|section| format!("item_{}", section.item.id.simple()))
            .collect::<BTreeSet<_>>();
        let bookmarks = sections
            .iter()
            .zip(&rendered)
            .filter_map(|(section, (_, rendered))| {
                let layout = self.settings.layout(self.project, section.item);
                (!self.settings.word_bookmark_exclusions.contains(&layout)
                    && (self.settings.layout_definition(layout).is_none()
                        || rendered.has_word_content()))
                .then(|| {
                    let name = rendered
                        .bookmark_span
                        .as_ref()
                        .and_then(|_| {
                            word_processing::title_bookmark(
                                &section.item.title,
                                &mut used_bookmarks,
                            )
                        })
                        .unwrap_or_else(|| format!("item_{}", section.item.id.simple()));
                    (section.item.id, format!("#{name}"))
                })
            })
            .collect::<BTreeMap<_, _>>();
        let odt = (self.settings.format == CompileFormat::Odt).then(|| rich_odt::Export {
            title: self.full_title,
            author: &self.author.full_name,
            layout: self.settings.resolved_page_layout(self.project),
            packager,
            allow_fallback,
        });
        let rtfd = marker.as_deref().map(|marker| rtfd::Document {
            title: self.full_title,
            author: &self.author.full_name,
            metadata: &self.settings.rtfd_metadata,
            endnotes: self.settings.rtfd_endnotes,
            marker,
            section_titles: sections
                .iter()
                .map(|section| section.item.title.as_str())
                .collect(),
        });
        self.endnotes_at_marker = None;
        self.settings
            .write_word_processing(
                &rendered,
                &bookmarks,
                Some(self.project),
                destination,
                odt,
                rtfd,
            )
            .map_err(|error| {
                if self.settings.format == CompileFormat::Odt {
                    rich_odt::describe_error(error)
                } else {
                    error
                }
            })
    }
}

pub(crate) fn export_individual_docx(
    project: Option<&Project>,
    item: &Item,
    remove_comments_and_annotations: bool,
    destination: &Path,
) -> io::Result<()> {
    let settings = CompileSettings {
        format: CompileFormat::Docx,
        omit_comments: remove_comments_and_annotations,
        include_inline_annotations: !remove_comments_and_annotations,
        ..CompileSettings::default()
    };
    let mut input = CompileRenderer::body_input(item, &item.text, 0);
    if let Some(rich) = &item.rich_text {
        input.formats = rich.spans().to_vec();
        input.soft_breaks = rich.soft_breaks().to_vec();
    }
    input.capture_images(item);
    CompileRenderer::extract_notes(&settings, item, &mut input, 0, &NamedFootnotes::default());
    input.strip_image_markers();
    let body = RenderedSection {
        text: Some(input.text),
        annotations: input.annotations,
        links: input.links,
        images: input.images,
        formats: input.formats,
        soft_breaks: input.soft_breaks,
        ..RenderedSection::default()
    };
    settings
        .write_word_processing(
            &[(item.id, body)],
            &BTreeMap::new(),
            project,
            destination,
            None,
            None,
        )
        .map(|_| ())
}

impl CompileSettings {
    fn write_word_processing(
        &self,
        rendered: &[(Uuid, RenderedSection<'_>)],
        bookmarks: &BTreeMap<Uuid, String>,
        project: Option<&Project>,
        destination: &Path,
        odt: Option<rich_odt::Export<'_>>,
        rtfd: Option<rtfd::Document<'_>>,
    ) -> io::Result<bool> {
        if rendered
            .iter()
            .flat_map(|(_, section)| &section.word_tables)
            .any(|placed| !placed.table.is_valid())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "A manuscript table has invalid cells or merged spans.",
            ));
        }
        let images = rendered
            .iter()
            .map(|(_, section)| {
                section
                    .images
                    .iter()
                    .filter(|(_, image)| {
                        rtfd.is_none()
                            || self.rtfd_embed_linked_images
                            || !matches!(image.source, crate::rich_text::ImageSource::Linked(_))
                    })
                    .map(|(offset, image)| {
                        if rtfd.is_some()
                            && let crate::rich_text::ImageSource::Linked(path) = &image.source
                            && path.is_relative()
                            && let Some(project_path) = &self.project_path
                        {
                            let base = if project_path.is_dir() {
                                project_path.as_path()
                            } else {
                                project_path.parent().unwrap_or_else(|| Path::new("."))
                            };
                            let mut resolved = (*image).clone();
                            resolved.source =
                                crate::rich_text::ImageSource::Linked(base.join(path));
                            return PreparedWordImage::load(*offset, &resolved);
                        }
                        PreparedWordImage::load_in_project(*offset, image, project)
                    })
                    .collect::<io::Result<Vec<_>>>()
            })
            .collect::<io::Result<Vec<_>>>()?;
        let image_refs = images
            .iter()
            .map(|images| {
                images
                    .iter()
                    .map(|image| word_processing::Image {
                        offset: image.offset,
                        bytes: &image.bytes,
                        format: image.format,
                        width: image.width,
                        height: image.height,
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let links = rendered
            .iter()
            .map(|(_, section)| {
                section
                    .links
                    .iter()
                    .filter(|link| link.complete)
                    .filter_map(|link| {
                        let href = word_processing::link_href(&link.target, bookmarks)?;
                        Some(word_processing::Link {
                            range: link.range.clone(),
                            href,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let inline_annotations = rendered
            .iter()
            .map(|(_, section)| {
                section
                    .annotations
                    .iter()
                    .filter(|note| note.kind == AnnotationKind::InlineAnnotation)
                    .map(|note| {
                        let mut marked = String::new();
                        self.write_inline_annotation(&mut marked, note.body);
                        marked
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let inserts = rendered
            .iter()
            .zip(&inline_annotations)
            .map(|((_, section), marked)| {
                let mut marked = marked.iter();
                section
                    .annotations
                    .iter()
                    .filter_map(|note| {
                        let (kind, body) = match note.kind {
                            AnnotationKind::Footnote | AnnotationKind::InlineFootnote => {
                                (word_processing::InsertKind::Footnote, note.body)
                            }
                            AnnotationKind::InlineAnnotation
                                if self.inline_annotation_markers.is_some() =>
                            {
                                (
                                    word_processing::InsertKind::InlineAnnotation,
                                    marked.next()?.as_str(),
                                )
                            }
                            _ => return None,
                        };
                        Some(word_processing::Insert {
                            offset: note.end,
                            body,
                            kind,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let comments = rendered
            .iter()
            .map(|(_, section)| {
                section
                    .annotations
                    .iter()
                    .filter_map(|note| {
                        let start = match note.kind {
                            AnnotationKind::Comment => note.anchor_start?,
                            AnnotationKind::InlineAnnotation
                                if self.inline_annotation_markers.is_none() =>
                            {
                                note.end
                            }
                            _ => return None,
                        };
                        Some(word_processing::Comment {
                            range: start..note.end,
                            body: note.body,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let cell_associations = if matches!(self.format, CompileFormat::Docx | CompileFormat::Rtf) {
            word_processing::CellAssociations {
                bookmarks: (!self.remove_hyperlinks).then_some(bookmarks),
                include_comments: !self.omit_comments,
            }
        } else {
            word_processing::CellAssociations::default()
        };
        let mut output = rendered
            .iter()
            .enumerate()
            .map(|(index, (id, section))| word_processing::Section {
                title: section.title.as_deref(),
                title_role: section.title_role,
                title_small_caps: &section.title_small_caps,
                run_in: section.run_in.as_ref(),
                subtitle: section.subtitle.as_deref(),
                page_break_before: section.page_break_before,
                column_layout: section.column_layout,
                text: section.text.as_deref(),
                synopsis: section.synopsis.as_deref(),
                notes: section.notes.as_deref(),
                notes_formatting: section.notes_formatting.as_ref(),
                notes_after_text: self.notes_after_text,
                default_body_separator: section.default_body_separator,
                spans: &section.formats,
                paragraph_styles: &section.paragraph_styles,
                fonts: &section.fonts,
                soft_breaks: &section.soft_breaks,
                links: &links[index],
                inserts: &inserts[index],
                comments: &comments[index],
                bookmark: bookmarks.get(id).map(|name| &name[1..]),
                bookmark_span: section.bookmark_span.as_ref(),
                images: &image_refs[index],
                tables: &section.word_tables,
                table_rasters: &[],
                cell_associations,
            })
            .collect::<Vec<_>>();
        let stitch = self.format.supports_table_stitching() && self.table_options.stitch;
        let design_layout = project
            .filter(|_| {
                self.preset() == CompilePreset::Vellum
                    || (self.preset() != CompilePreset::Default
                        && CompileFormat::Print.presets().contains(&self.preset()))
            })
            .map(|project| self.resolved_page_layout(project));
        let stitched;
        let placed;
        if stitch {
            let width_limit_layout = self.table_options.restrict_to_page_width.then(|| {
                project.map_or_else(
                    || self.effective_page_layout(),
                    |project| self.resolved_page_layout(project),
                )
            });
            stitched = word_processing::table_options::stitch(
                &output,
                self.table_options,
                self.format,
                design_layout.as_ref(),
                width_limit_layout.as_ref(),
            )?;
            placed = stitched
                .iter()
                .map(|tables| {
                    tables
                        .iter()
                        .map(|(offset, table)| word_processing::PlacedTable {
                            offset: *offset,
                            table: table.as_ref(),
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            for (section, tables) in output.iter_mut().zip(&placed) {
                section.tables = tables;
            }
        }
        if let Some(export) = odt {
            return rich_odt::write(
                &output,
                export,
                &self.odt_metadata,
                self.odt_flatten_annotations,
                destination,
            );
        }
        if let Some(rtfd) = rtfd {
            return rtfd::write(
                &output,
                self.preset() == CompilePreset::Default,
                design_layout.as_ref(),
                &rtfd,
                destination,
            )
            .map(|()| true);
        }
        let rasters = if self.table_options.rasterize && self.format.supports_table_rasterization()
        {
            let width = self.table_options.effective_image_width();
            output
                .iter()
                .map(|section| {
                    section
                        .tables
                        .iter()
                        .map(|placed| {
                            table_raster::render(placed.table, width, design_layout.as_ref())
                        })
                        .collect::<io::Result<Vec<_>>>()
                })
                .collect::<io::Result<Vec<_>>>()?
        } else {
            Vec::new()
        };
        for (section, rasters) in output.iter_mut().zip(&rasters) {
            section.table_rasters = rasters;
        }
        if self.format == CompileFormat::Docx {
            let default_page_layout = design_layout.is_none()
                && self.page_layout.is_default()
                && !output.is_empty()
                && output.iter().all(|section| section.default_body_separator);
            docx::write(
                &output,
                default_page_layout,
                design_layout.as_ref(),
                destination,
            )
        } else {
            rtf::write(
                &output,
                self.preset() == CompilePreset::Default,
                design_layout.as_ref(),
                project.map_or(&[], |project| project.formatting.styles.as_slice()),
                destination,
            )
        }
        .map(|()| true)
    }
}

pub(crate) fn clear_print_format(spans: &mut Vec<FormatSpan>, range: Range<usize>) {
    includes::replace_formats(spans, range, Vec::new());
}

impl CompileRenderer<'_> {
    pub fn export_plain_text(
        &mut self,
        items: &[CompileSection<'_>],
        destination: &Path,
    ) -> io::Result<()> {
        if self.settings.format != CompileFormat::PlainText {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select Plain Text for text export.",
            ));
        }
        let sections = self.render_sections(items);
        let default_body = |section: &CompileSection<'_>| {
            let item = section.item;
            section.role == CompileSectionRole::MainText
                && item.kind == Kind::Text
                && self.settings.layout(self.project, item) == SectionLayout::Text
                && item
                    .rich_text
                    .as_ref()
                    .is_none_or(|rich| rich.annotations().is_empty())
        };
        let proof_references = self.settings.plain_text_section_references
            && self.settings.plain_text_identifiers_only;
        let blank_lines = proof_references || self.settings.preset() == CompilePreset::Default;
        let mut output = String::new();
        let mut previous_rules = None;
        let mut previous_index: Option<usize> = None;
        for (index, section) in sections.iter().enumerate() {
            if section.is_empty()
                && items.get(index).is_some_and(|source| {
                    let layout = self.settings.layout(self.project, source.item);
                    self.settings.layout_definition(layout).is_some()
                })
            {
                continue;
            }
            if let Some(rules) = &self.settings.section_separators {
                if let Some(item) = items.get(index) {
                    if section.is_empty() {
                        continue;
                    }
                    let incoming = self.separator_rules(rules, item.item);
                    if let Some(previous) = &previous_rules {
                        incoming
                            .boundary_after(previous)
                            .append(&mut output, section, false);
                    }
                    previous_rules = Some(incoming);
                } else if !output.is_empty() {
                    output.push('\n');
                }
            } else if let Some(previous_index) = previous_index {
                let previous = &sections[previous_index];
                output.push('\n');
                if (blank_lines
                    && items.get(previous_index).is_some_and(default_body)
                    && items.get(index).is_some_and(default_body)
                    || matches!(
                        self.settings.preset(),
                        CompilePreset::PlainTextManuscript | CompilePreset::PlainTextScreenplay
                    ))
                    && !previous.is_empty()
                    && !section.is_empty()
                    && !previous.ends_with(['\r', '\n'])
                    && !section.starts_with(['\r', '\n'])
                {
                    output.push('\n');
                }
            }
            previous_index = Some(index);
            // Plain Text renders one entry per item, then any endnotes.
            if proof_references
                && !section.is_empty()
                && let Some(source) = items.get(index)
                && source.role == CompileSectionRole::MainText
                && source.item.kind == Kind::Text
                && !source.item.text.is_empty()
                && self.project.binder_parent_is_in_draft(source.item.id)
            {
                writeln!(output, "<ID:{:X}>", source.item.id.hyphenated())
                    .expect("writing to a String succeeds");
            }
            output.push_str(section);
        }
        crate::writing::write_output(output.as_bytes(), destination)
    }

    pub fn enable_pdf_proof_links(&mut self, path: PathBuf) {
        if self.settings.format == CompileFormat::Pdf {
            self.pdf_proof_path = Some(path);
        }
    }

    pub fn pdf_proof_links(&self) -> &[crate::print::PdfProofLink] {
        &self.pdf_proof_links
    }

    pub fn render_sections<'a>(&mut self, items: &[CompileSection<'a>]) -> Vec<Cow<'a, str>> {
        self.render_sections_with_images(items, &mut Vec::new())
    }

    fn render_sections_with_images<'a>(
        &mut self,
        items: &[CompileSection<'a>],
        images: &mut Vec<(String, &'a InlineImage)>,
    ) -> Vec<Cow<'a, str>> {
        self.decimal_outline = DecimalOutline::default();
        self.outline_number = 0;
        self.synopsis_number = 0;
        self.page_breaks = word_processing::PageBreaks::default();
        self.endnotes_at_marker = None;
        self.page_footnotes.clear();
        self.page_formats.clear();
        self.page_paragraphs.clear();
        self.page_fonts.clear();
        self.page_script_numbers.clear();
        self.pdf_proof_links.clear();
        let markdown = self.settings.format.is_markdown();
        let metadata_document = markdown
            .then(|| items.first())
            .flatten()
            .map(|section| section.item)
            .filter(|item| markdown::is_metadata_document(item));
        let body = if metadata_document.is_some() {
            &items[1..]
        } else {
            items
        };
        let named_notes = self.named_footnotes(body);
        self.prepare_text_sections(body, &named_notes);
        self.found_endnotes_marker = false;
        let mut endnotes = Vec::new();
        let mut comments = CommentOutput::default();
        let mut section_start = 0;
        let mut sections = Vec::with_capacity(items.len());
        if markdown
            && let Some(first) = items.first()
            && let Some(header) = self.markdown_header(first.item, metadata_document)
        {
            sections.push(Cow::Owned(header));
        }
        if markdown
            && (matches!(
                self.settings.format,
                CompileFormat::PandocWord
                    | CompileFormat::PandocDocBook
                    | CompileFormat::PandocEpub
                    | CompileFormat::MultiMarkdownWebPage
                    | CompileFormat::MultiMarkdownOdt
                    | CompileFormat::MultiMarkdownFodt
                    | CompileFormat::MultiMarkdownLatex
                    | CompileFormat::MultiMarkdownPdf
            ) || self.settings.markdown.convert_links
                || self.settings.markdown.converts_tables_and_lists()
                || !self.settings.markdown.style_rules.is_empty()
                || (!self.settings.omit_footnotes && markdown_footnotes::has_footnotes(body))
                || self.settings.include_inline_annotations
                || (!self.settings.omit_comments && self.settings.comment_template.is_some()))
        {
            let header = sections.first().map(Cow::as_ref);
            sections.extend(self.render_markdown_sections(body, header, &named_notes, images));
            return sections;
        }
        let mut previous = None;
        for section in body {
            let rendered = self.render_section(
                section.item,
                previous,
                &named_notes,
                &mut endnotes,
                &mut comments,
                section_start,
            );
            if !rendered.is_empty() {
                previous = Some(section.item);
            }
            section_start += rendered.len() + 1;
            sections.push(rendered);
        }
        if !endnotes.is_empty() {
            let options = (self.settings.format == CompileFormat::PlainText)
                .then_some(&self.settings.plain_text_notes);
            let mut list = String::new();
            if options.is_some_and(|options| options.separator) {
                list.push_str("--------\n\n");
            }
            for (index, note) in endnotes.into_iter().enumerate() {
                if index > 0 {
                    list.push('\n');
                }
                let number = index + 1;
                if options.is_some_and(|options| options.period_numbering) {
                    write!(list, "{number}. {note}").expect("writing to a String succeeds");
                } else {
                    write!(list, "[{number}] {note}").expect("writing to a String succeeds");
                }
            }
            if self.found_endnotes_marker {
                self.endnotes_at_marker = Some(list);
                self.counters.rewind_for_output();
                self.page_footnotes.clear();
                self.page_formats.clear();
                self.page_paragraphs.clear();
                self.page_fonts.clear();
                self.pdf_proof_links.clear();
                endnotes = Vec::new();
                comments.number = 0;
                section_start = 0;
                self.decimal_outline = DecimalOutline::default();
                self.outline_number = 0;
                self.synopsis_number = 0;
                self.page_breaks = word_processing::PageBreaks::default();
                let mut previous = None;
                let sections: Vec<_> = items
                    .iter()
                    .map(|section| {
                        let rendered = self.render_section(
                            section.item,
                            previous,
                            &named_notes,
                            &mut endnotes,
                            &mut comments,
                            section_start,
                        );
                        if !rendered.is_empty() {
                            previous = Some(section.item);
                        }
                        section_start += rendered.len() + 1;
                        rendered
                    })
                    .collect();
                self.number_script_ranges(items, &sections);
                return self.apply_paged_separators(items, sections);
            }
            sections.push(Cow::Owned(list));
        }
        self.number_script_ranges(items, &sections);
        self.apply_paged_separators(items, sections)
    }

    pub fn page_footnotes(&self) -> &[crate::print::Footnote] {
        &self.page_footnotes
    }

    pub fn page_formats(&self) -> &[FormatSpan] {
        &self.page_formats
    }

    pub fn page_paragraphs(&self) -> &[ParagraphStyle] {
        &self.page_paragraphs
    }

    fn render_section<'a>(
        &mut self,
        item: &'a Item,
        previous: Option<&Item>,
        named_notes: &NamedFootnotes<'a>,
        endnotes: &mut Vec<&'a str>,
        comments: &mut CommentOutput,
        section_start: usize,
    ) -> Cow<'a, str> {
        let first_note = self.page_footnotes.len();
        let first_format = self.page_formats.len();
        let first_paragraph = self.page_paragraphs.len();
        let first_font = self.page_fonts.len();
        let layout = self.settings.layout(self.project, item);
        let separator_break = self
            .settings
            .section_separators
            .as_ref()
            .is_some_and(|rules| {
                self.settings.format.supports_section_separators()
                    && previous.is_some_and(|previous| {
                        matches!(
                            self.separator_rules(rules, item)
                                .boundary_after(&self.separator_rules(rules, previous)),
                            SectionSeparator::PageBreak
                        )
                    })
            });
        let paged = matches!(
            self.settings.format,
            CompileFormat::Print | CompileFormat::Pdf
        );
        let eligible =
            separator_break || (paged && self.page_breaks.before(layout)) || previous.is_none();
        let rendered = self.render_parts(item, layout, named_notes, Some(eligible));
        let page_break_before = paged && self.page_breaks.advance(layout, rendered.has_content());
        let break_marker = if page_break_before {
            crate::print::MANUSCRIPT_PAGE_BREAK
        } else {
            ""
        };
        let section_start = section_start + break_marker.len();
        let RenderedSection {
            mut title,
            mut title_small_caps,
            run_in_target,
            mut text,
            mut synopsis,
            notes,
            notes_formatting,
            mut annotations,
            mut formats,
            mut paragraph_styles,
            mut fonts,
            ..
        } = rendered;
        self.number_markdown_title(item, layout, &mut title);
        self.decorate_title(item, &mut title);
        let run_in = RunInHeading::split(run_in_target, &mut title, &mut title_small_caps);
        if self.settings.format.is_markdown()
            && let Some(markup) = title.as_deref().and_then(|title| {
                self.settings
                    .markdown
                    .heading(self.project, item, layout, title)
            })
        {
            title = Some(Cow::Owned(markup));
        }
        self.number_synopsis(layout, &mut synopsis);
        if let Some(body) = &mut text
            && let Some(template) = &self.settings.comment_template
        {
            let edits = comments.edits(
                body,
                &annotations,
                template,
                &self.author.full_name,
                |range| range.start,
            );
            if !edits.is_empty() {
                let mut input = RenderInput::plain("");
                input.text = std::mem::take(body);
                annotations.retain(|note| note.kind != AnnotationKind::Comment);
                input.annotations = annotations;
                input.formats = formats;
                input.paragraph_styles = paragraph_styles;
                input.fonts = fonts;
                for edit in edits.into_iter().rev() {
                    input
                        .text
                        .to_mut()
                        .replace_range(edit.range.clone(), &edit.replacement);
                    input.remap_anchors(&edit.range, edit.replacement.len(), true, true);
                }
                *body = input.text;
                annotations = input.annotations;
                formats = input.formats;
                paragraph_styles = input.paragraph_styles;
                fonts = input.fonts;
            }
        }
        let mut body_start = section_start
            + [
                title.as_deref(),
                synopsis.as_deref(),
                notes.as_deref().filter(|_| !self.settings.notes_after_text),
            ]
            .into_iter()
            .flatten()
            .map(|part| part.len() + 2)
            .sum::<usize>();
        let mut run_in_start = None;
        if let Some(heading) = &run_in {
            body_start = section_start
                + title
                    .as_deref()
                    .map_or(0, |title| title.len() + heading.line_break.len());
            for (target, part) in RunInTarget::ordered(
                synopsis.as_deref(),
                notes.as_deref(),
                text.as_deref(),
                self.settings.notes_after_text,
            ) {
                if target == heading.target {
                    run_in_start = Some(body_start);
                    body_start += heading.line.len() + heading.separator().len();
                }
                if target == RunInTarget::Text {
                    break;
                }
                body_start += part
                    .filter(|part| !part.is_empty())
                    .map_or(0, |part| part.len() + 2);
            }
        }
        if let Some(body) = &mut text
            && !annotations.is_empty()
        {
            let mut rendered = String::new();
            let mut insertions = Vec::new();
            let mut cursor = 0;
            for note in annotations {
                rendered.push_str(&body[cursor..note.end]);
                let start = rendered.len();
                match note.kind {
                    AnnotationKind::Footnote | AnnotationKind::InlineFootnote => {
                        let options = &self.settings.plain_text_notes;
                        if self.settings.format == CompileFormat::PlainText && options.inline {
                            options.write_inline(&mut rendered, note.body);
                        } else if matches!(
                            self.settings.format,
                            CompileFormat::Print | CompileFormat::Pdf
                        ) && !self.settings.gathers_paged_endnotes()
                        {
                            let number = self.page_footnotes.len() + 1;
                            self.page_footnotes.push(crate::print::Footnote {
                                offset: body_start + rendered.len(),
                                number,
                                body: note.body.to_owned(),
                            });
                            write!(rendered, "{number}").expect("writing to a String succeeds");
                        } else {
                            endnotes.push(note.body);
                            write!(rendered, "[{}]", endnotes.len())
                                .expect("writing to a String succeeds");
                        }
                    }
                    AnnotationKind::Comment => {
                        write!(rendered, " [{}]", note.body).expect("writing to a String succeeds");
                    }
                    AnnotationKind::InlineAnnotation => self
                        .settings
                        .write_inline_annotation(&mut rendered, note.body),
                }
                if !formats.is_empty() || !paragraph_styles.is_empty() || !fonts.is_empty() {
                    insertions.push((note.end, rendered.len() - start));
                }
                cursor = note.end;
            }
            for (offset, length) in insertions.into_iter().rev() {
                markdown_rich_text::remap_spans(&mut formats, &(offset..offset), length);
                remap_paragraph_styles(&mut paragraph_styles, &(offset..offset), length);
                includes::replace_formats(&mut formats, offset..offset + length, Vec::new());
                markdown_rich_text::remap_spans(&mut fonts, &(offset..offset), length);
                includes::replace_formats(&mut fonts, offset..offset + length, Vec::new());
            }
            rendered.push_str(&body[cursor..]);
            *body = Cow::Owned(rendered);
        }
        if matches!(
            self.settings.format,
            CompileFormat::Print | CompileFormat::Pdf
        ) {
            if let Some((heading, start)) = run_in.as_ref().zip(run_in_start) {
                self.page_formats.push(FormatSpan {
                    range: start..start + heading.line.len(),
                    format: crate::rich_text::CharacterFormat {
                        bold: true,
                        ..Default::default()
                    },
                });
                if heading.target == RunInTarget::Text && !heading.separator().is_empty() {
                    if let Some(span) = formats.first().filter(|span| span.range.contains(&0)) {
                        self.page_formats.push(FormatSpan {
                            range: body_start - 1..body_start,
                            format: span.format,
                        });
                    }
                    if let Some(span) = fonts.first().filter(|span| span.range.contains(&0)) {
                        self.page_fonts.push(FontSpan {
                            range: body_start - 1..body_start,
                            format: span.format.clone(),
                        });
                    }
                }
            }
            if let Some(body) = text.as_deref() {
                self.page_paragraphs.extend(
                    paragraph_styles
                        .into_iter()
                        .filter(|style| style.start < body.len())
                        .map(|mut style| {
                            style.start = if style.start == 0
                                && let Some(heading) = run_in
                                    .as_ref()
                                    .filter(|heading| heading.target == RunInTarget::Text)
                            {
                                body_start - heading.line.len() - heading.separator().len()
                            } else {
                                style.start + body_start
                            };
                            style
                        }),
                );
            }
            if let Some((notes, sample)) = notes
                .as_deref()
                .filter(|notes| !notes.is_empty())
                .zip(notes_formatting.as_ref())
            {
                let mut start = section_start + title.as_ref().map_or(0, |title| title.len() + 2);
                if let Some(heading) = &run_in {
                    start = section_start
                        + title.as_ref().map_or(0, |title| title.len())
                        + heading.line_break.len();
                }
                for (target, part) in RunInTarget::ordered(
                    synopsis.as_deref(),
                    Some(notes),
                    text.as_deref(),
                    self.settings.notes_after_text,
                ) {
                    let heading_length = run_in
                        .as_ref()
                        .filter(|heading| heading.target == target)
                        .map_or(0, |heading| heading.line.len() + heading.separator().len());
                    if target == RunInTarget::Notes {
                        let notes_start = start + heading_length;
                        if sample.character != crate::rich_text::CharacterFormat::default() {
                            self.page_formats.push(FormatSpan {
                                range: notes_start..notes_start + notes.len(),
                                format: sample.character,
                            });
                        }
                        if let Some(font) = &sample.font {
                            self.page_fonts.push(FontSpan {
                                range: notes_start..notes_start + notes.len(),
                                format: font.clone(),
                            });
                        }
                        if let Some(format) = &sample.paragraph {
                            self.page_paragraphs.extend(
                                crate::ebook::paragraph_starts(notes)
                                    .filter(|offset| *offset < notes.len())
                                    .map(|offset| ParagraphStyle {
                                        start: if offset == 0 {
                                            start
                                        } else {
                                            notes_start + offset
                                        },
                                        format: format.clone(),
                                    }),
                            );
                        }
                        break;
                    }
                    if let Some(part) = part.filter(|part| run_in.is_none() || !part.is_empty()) {
                        start += part.len() + 2 + heading_length;
                    }
                }
            }
            self.page_fonts.extend(fonts.into_iter().map(|mut span| {
                span.range.start += body_start;
                span.range.end += body_start;
                span
            }));
            self.page_formats
                .extend(formats.into_iter().map(|mut span| {
                    span.range.start += body_start;
                    span.range.end += body_start;
                    span
                }));
            self.page_formats[first_format..].sort_by_key(|span| span.range.start);
            self.page_fonts[first_font..].sort_by_key(|span| span.range.start);
            self.page_paragraphs[first_paragraph..].sort_by_key(|style| style.start);
        }
        let mut section = assemble_section(
            title,
            text,
            synopsis,
            notes,
            self.settings.notes_after_text,
            run_in.as_ref(),
        );
        if let Some(path) = &self.pdf_proof_path
            && !section.trim().is_empty()
        {
            use crate::pdf_proof::{Destination, LABEL};
            let offset = section.trim_start_matches(['\u{c}', '\r', '\n']);
            let offset = section.len() - offset.len();
            let start = section_start + offset;
            let label_end = start + LABEL.len();
            section.to_mut().insert_str(offset, LABEL);
            section.to_mut().insert(offset + LABEL.len(), '\n');
            let added = LABEL.len() + 1;
            for note in &mut self.page_footnotes[first_note..] {
                if note.offset >= start {
                    note.offset += added;
                }
            }
            for style in &mut self.page_paragraphs[first_paragraph..] {
                if style.start >= start {
                    style.start += added;
                }
            }
            for span in &mut self.page_formats[first_format..] {
                if span.range.start >= start {
                    span.range.start += added;
                }
                if span.range.end > start {
                    span.range.end += added;
                }
            }
            for span in &mut self.page_fonts[first_font..] {
                if span.range.start >= start {
                    span.range.start += added;
                }
                if span.range.end > start {
                    span.range.end += added;
                }
            }
            includes::replace_formats(
                &mut self.page_formats,
                start..label_end + 1,
                vec![FormatSpan {
                    range: 0..LABEL.len(),
                    format: crate::rich_text::CharacterFormat {
                        underline: true,
                        ..Default::default()
                    },
                }],
            );
            self.pdf_proof_links.push(crate::print::PdfProofLink {
                start,
                destination: Destination {
                    path: path.clone(),
                    project: self.project.id,
                    item: item.id,
                },
            });
        }
        if page_break_before {
            section.to_mut().insert_str(0, break_marker);
        }
        section
    }

    fn number_markdown_title(
        &mut self,
        item: &Item,
        layout: SectionLayout,
        title: &mut Option<Cow<'_, str>>,
    ) {
        if self.settings.format.is_markdown()
            && self.settings.preset().is_markdown_outline()
            && let Some(title) = title.as_mut().filter(|title| !title.is_empty())
        {
            self.decimal_outline.title(
                self.project,
                item,
                title,
                matches!(
                    layout,
                    SectionLayout::DecimalTitle | SectionLayout::DecimalTitleAndSynopsis
                ),
            );
        }
    }

    fn decorate_title(&mut self, item: &Item, title: &mut Option<Cow<'_, str>>) -> usize {
        if let Some(value) = title
            && matches!(
                self.settings.format,
                CompileFormat::Print
                    | CompileFormat::Pdf
                    | CompileFormat::PlainText
                    | CompileFormat::Rtf
                    | CompileFormat::Rtfd
                    | CompileFormat::Docx
                    | CompileFormat::Odt
                    | CompileFormat::WebPage
            )
        {
            let preset = self.settings.preset();
            let marker = match preset {
                CompilePreset::EnumeratedOutline => {
                    self.outline_number += 1;
                    format!("{}. ", self.outline_number)
                }
                CompilePreset::FullIndentedOutline | CompilePreset::MarkdownOutline => {
                    let mut depth = 0usize;
                    let mut current = item.id;
                    while let Some(parent) = crate::project::parent_of(&self.project.items, current)
                    {
                        if parent.kind == Kind::Draft || depth >= self.project.items.len() {
                            break;
                        }
                        depth += 1;
                        current = parent.id;
                    }
                    let prefix = if preset == CompilePreset::MarkdownOutline {
                        "- "
                    } else {
                        "• "
                    };
                    format!("{}{prefix}", "  ".repeat(depth))
                }
                CompilePreset::PlainTextScreenplay | CompilePreset::ScriptOrScreenplay
                    if matches!(
                        self.settings.format,
                        CompileFormat::PlainText | CompileFormat::Print
                    ) && self
                        .settings
                        .layout_definition(self.settings.layout(self.project, item))
                        .is_none_or(|layout| !layout.has_heading_case_override(&item.title)) =>
                {
                    *value = Cow::Owned(value.to_uppercase());
                    String::new()
                }
                _ => String::new(),
            };
            if !marker.is_empty() {
                *value = Cow::Owned(format!("{marker}{value}"));
                return marker.len();
            }
        }
        0
    }

    fn number_synopsis(&mut self, layout: SectionLayout, synopsis: &mut Option<Cow<'_, str>>) {
        if layout == SectionLayout::RestartNumberedSynopsis {
            self.synopsis_number = 0;
        }
        if matches!(
            layout,
            SectionLayout::NumberedSynopsis | SectionLayout::RestartNumberedSynopsis
        ) && let Some(synopsis) = synopsis
        {
            self.synopsis_number += 1;
            *synopsis = Cow::Owned(format!("{}. {synopsis}", self.synopsis_number));
        }
    }

    fn section_subtitle<'a>(
        &mut self,
        item: &'a Item,
        layout: SectionLayout,
    ) -> Option<Cow<'a, str>> {
        if !matches!(
            self.settings.format,
            CompileFormat::Docx | CompileFormat::Odt
        ) || self.settings.suppress_section_subtitles
            || !layout.has_subtitle()
        {
            return None;
        }
        let field = self.project.metadata.fields.iter().find(|field| {
            field.kind == crate::metadata::FieldKind::Text
                && field.name.eq_ignore_ascii_case("Subtitle")
        })?;
        let crate::metadata::FieldValue::Text(subtitle) = item.metadata.custom.get(&field.id)?
        else {
            return None;
        };
        (!subtitle.trim().is_empty()).then(|| self.render(item, subtitle))
    }

    fn can_run_in_heading(
        &self,
        layout: SectionLayout,
        inclusion: &LayoutInclusion,
        title: Option<&str>,
    ) -> bool {
        if matches!(
            self.settings.format,
            CompileFormat::FinalDraft | CompileFormat::Fountain
        ) {
            return false;
        }
        self.settings
            .layout_definition(layout)
            .is_some_and(|definition| {
                definition.run_in_heading
                    && !inclusion.metadata
                    && (self.settings.suppress_section_subtitles
                        || [inclusion.synopsis, inclusion.notes, inclusion.text]
                            .into_iter()
                            .filter(|included| *included)
                            .count()
                            < 2)
            })
            && title.is_some_and(|title| {
                let start = crate::rich_text::paragraph_breaks(title)
                    .next_back()
                    .map_or(0, |line| line.end);
                !title[start..].trim().is_empty()
            })
    }

    fn render_parts<'a>(
        &mut self,
        item: &'a Item,
        layout: SectionLayout,
        named_notes: &NamedFootnotes<'a>,
        after_break: Option<bool>,
    ) -> RenderedSection<'a> {
        let inclusion = self.settings.layout_inclusion(layout);
        let layout_formatting = self
            .settings
            .supports_overview_font()
            .then(|| self.settings.layout_definition(layout))
            .flatten()
            .filter(|layout| layout.override_text_and_notes);
        let overview_family = self
            .settings
            .overview_font_family
            .as_deref()
            .filter(|family| self.settings.supports_overview_font() && !family.is_empty());
        let main_text_sample = layout_formatting.map(|layout| layout.main_text_sample.clone());
        let inherited_half_points = match self.settings.format {
            CompileFormat::Rtf
            | CompileFormat::Rtfd
            | CompileFormat::Print
            | CompileFormat::Pdf => 24,
            _ => 0,
        };
        let notes_formatting = layout_formatting
            .map(|layout| NotesFormatting {
                font: layout.notes_sample.font.clone(),
                character: layout.notes_sample.character_format(),
                paragraph: Some(layout.notes_sample.paragraph.clone()),
            })
            .or_else(|| {
                overview_family.map(|family| NotesFormatting {
                    character: crate::rich_text::CharacterFormat::default(),
                    font: Some(FontFormat {
                        family: family.to_owned(),
                        half_points: inherited_half_points,
                    }),
                    paragraph: None,
                })
            });
        let (title, title_small_caps) = self.render_layout_title(item, layout, inclusion.title);
        let subtitle = self.section_subtitle(item, layout);
        let run_in = self.can_run_in_heading(layout, &inclusion, title.as_deref());
        let synopsis = self.render_layout_context(item, &inclusion, run_in);
        let mut notes = None;
        if !self.settings.notes_after_text {
            notes = self.render_extra(
                item,
                inclusion.notes,
                "Notes",
                item.notes.as_deref(),
                run_in,
            );
        }
        let mut annotations = Vec::new();
        let mut links = Vec::new();
        let mut images = Vec::new();
        let mut formats = Vec::new();
        let mut soft_breaks = Vec::new();
        let mut list_edits = Vec::new();
        let mut tables = Vec::new();
        let mut word_tables = Vec::new();
        let mut html_lists = Vec::new();
        let mut affixes = Vec::new();
        let mut paragraph_styles = Vec::new();
        let mut script_paragraphs = Vec::new();
        let mut preserved = Vec::new();
        let mut fonts = Vec::new();
        let text = inclusion.text.then(|| {
            let mut input = Self::body_input(item, &item.text, 0);
            if self.settings.format == CompileFormat::Fountain {
                if let Some(script) = item.script.as_ref().filter(|script| script.enabled()) {
                    input.script_paragraphs = crate::ebook::paragraph_starts(&item.text)
                        .enumerate()
                        .filter_map(|(row, start)| {
                            script.fountain_role(row).map(|role| (start, role))
                        })
                        .collect();
                    if let Some(rich) = &item.rich_text {
                        input.preserved = rich.preserved_ranges().to_vec();
                    }
                }
            } else if self.settings.is_fdx_screenplay() {
                input.script_paragraphs = self::ebook_catalog::script_paragraphs(item);
            }
            if self.settings.format.is_markdown()
                && let Some(rich) = &item.rich_text
            {
                let markdown = &self.settings.markdown;
                input.named_styles = markdown_styles::NamedStyles::new(
                    rich,
                    &item.text,
                    &self.project.formatting.styles,
                    &markdown.style_rules,
                    if let Some(styles) = &self.latex_styles {
                        styles.ids()
                    } else {
                        self.odt_index.as_ref().map_or(&[], |index| index.styles())
                    },
                );
                if markdown.convert_rich_text {
                    input.formats = markdown_rich_text::spans(
                        rich.spans(),
                        &item.text,
                        &markdown.raw_markup_styles,
                    );
                }
                if markdown.converts_tables_and_lists() {
                    input.lists = markdown_lists::Lists::from_rich_text(rich);
                    let caption_style = markdown.table_caption_style.filter(|id| {
                        (!markdown.convert_rich_text || !markdown.raw_markup_styles.contains(id))
                            && self
                                .project
                                .formatting
                                .styles
                                .iter()
                                .any(|style| style.id == *id && style.kind.is_paragraph())
                    });
                    input.tables = markdown_tables::placements(item, rich, caption_style);
                }
            }
            if self.settings.format.supports_table_stitching()
                && let Some(rich) = &item.rich_text
            {
                input.word_tables = rich
                    .tables()
                    .iter()
                    .map(|table| word_processing::PlacedTable {
                        offset: table
                            .anchor()
                            .filter(|&offset| rich.is_table_boundary(&item.text, offset))
                            .unwrap_or(usize::MAX),
                        table,
                    })
                    .collect();
                input.word_tables.sort_by_key(|table| table.offset);
            }
            let web_page = self.settings.format == CompileFormat::WebPage;
            if web_page && let Some(rich) = &item.rich_text {
                input.lists = markdown_lists::Lists::from_rich_text(rich);
                input.tables = markdown_tables::placements(item, rich, None);
            }
            if (web_page
                || self.settings.format.is_word_processing()
                || matches!(
                    self.settings.format,
                    CompileFormat::Print
                        | CompileFormat::Pdf
                        | CompileFormat::FinalDraft
                        | CompileFormat::Fountain
                ))
                && let Some(rich) = &item.rich_text
            {
                input.formats = rich.spans().to_vec();
                if matches!(
                    self.settings.format,
                    CompileFormat::Print | CompileFormat::Pdf
                ) {
                    input.paragraph_styles = rich.paragraph_styles().to_vec();
                    input.fonts = rich.fonts().to_vec();
                    input.soft_breaks = rich.soft_breaks().to_vec();
                    input.preserved = rich.preserved_ranges().to_vec();
                }
                if web_page || self.settings.format.is_word_processing() {
                    input.soft_breaks = rich.soft_breaks().to_vec();
                    input.paragraph_styles = rich.paragraph_styles().to_vec();
                    input.fonts = rich.fonts().to_vec();
                    input.preserved = rich.preserved_ranges().to_vec();
                }
            }
            let include_images = web_page
                || self.settings.format.is_word_processing()
                || matches!(
                    self.settings.format,
                    CompileFormat::PandocWord
                        | CompileFormat::PandocDocBook
                        | CompileFormat::PandocEpub
                        | CompileFormat::MultiMarkdownWebPage
                        | CompileFormat::MultiMarkdownOdt
                        | CompileFormat::MultiMarkdownFodt
                        | CompileFormat::MultiMarkdownLatex
                        | CompileFormat::MultiMarkdownPdf
                );
            if include_images {
                input.capture_images(item);
            }
            let removals = Self::collect_notes(self.settings, item, &mut input, 0, named_notes);
            let prefixes = self.script_prefixes(item);
            input.apply_script_prefixes(&prefixes, 0, &removals);
            input.strip_image_markers();
            let removals = input
                .named_styles
                .removals(&self.settings.markdown.style_rules);
            input.replace_matches(&removals, "", false);
            self.resolve_input(item, &mut input);
            if let Some(index) = &mut self.odt_index {
                index.mark(&mut input);
            }
            if let Some(styles) = &mut self.latex_styles {
                styles.mark(&mut input);
            }
            if include_images {
                input.strip_image_markers();
            }
            if let Some(sample) = &main_text_sample {
                apply_layout_sample(&mut input, sample);
            } else if let Some(family) = overview_family {
                input.fonts = fonts_with_family(
                    &input.fonts,
                    input.text.len(),
                    family,
                    inherited_half_points,
                );
            }
            if let Some(opening) = self.opening_words(layout, after_break) {
                let range = opening_words::range(&input.text, opening.count);
                if !range.is_empty() && opening.small_caps {
                    opening_words::small_caps(&mut input.formats, range);
                } else {
                    for (edit, replacement) in opening_words::uppercase_edits(&input.text, range) {
                        input.replace_match(&edit, &replacement, true);
                    }
                }
            }
            if web_page {
                html_lists = input.lists.into_prefixes(&input.text);
            } else {
                list_edits = input.lists.edits(&input.text, &input.formats);
            }
            tables = markdown_tables::output_edits(input.tables, &input.text, &self.markdown);
            word_tables = input.word_tables;
            word_processing::normalize_table_offsets(
                &mut word_tables,
                &input.text,
                &input.soft_breaks,
            );
            annotations = input.annotations;
            formats = input.formats;
            paragraph_styles = input.paragraph_styles;
            script_paragraphs = input.script_paragraphs;
            preserved = input.preserved;
            fonts = input.fonts;
            soft_breaks = input.soft_breaks;
            images = input.images;
            affixes = input.affixes;
            if web_page
                || (self.settings.format.is_markdown() && self.settings.markdown.convert_links)
                || (self.settings.format.is_word_processing() && !self.settings.remove_hyperlinks)
            {
                links = input.links;
            }
            input.text
        });
        if self.settings.notes_after_text {
            notes = self.render_extra(
                item,
                inclusion.notes,
                "Notes",
                item.notes.as_deref(),
                run_in,
            );
        }
        let run_in_target = run_in
            .then(|| {
                RunInTarget::first(
                    synopsis.as_deref(),
                    notes.as_deref(),
                    text.as_deref(),
                    self.settings.notes_after_text,
                )
            })
            .flatten();
        RenderedSection {
            title,
            run_in_target,
            run_in: None,
            title_role: layout.title_role(),
            title_small_caps,
            subtitle,
            page_break_before: false,
            column_layout: None,
            text,
            synopsis,
            notes,
            notes_formatting,
            default_body_separator: false,
            bookmark_span: None,
            annotations,
            links,
            images,
            formats,
            paragraph_styles,
            script_paragraphs,
            preserved,
            fonts,
            soft_breaks,
            list_edits,
            tables,
            word_tables,
            html_lists,
            affixes,
        }
    }

    fn render_layout_title<'a>(
        &mut self,
        item: &'a Item,
        layout: SectionLayout,
        include_title: bool,
    ) -> (Option<Cow<'a, str>>, Vec<Range<usize>>) {
        let title = include_title.then(|| self.render(item, &item.title));
        let Some(definition) = self.settings.layout_definition(layout) else {
            return (title, Vec::new());
        };
        if !include_title && !definition.has_visible_title_affixes() {
            return (None, Vec::new());
        }
        if definition.title_prefix.is_empty()
            && definition.title_suffix.is_empty()
            && definition.title_case == HeadingCase::Normal
        {
            return (title.filter(|title| !title.is_empty()), Vec::new());
        }
        let preserve_small_caps = matches!(
            self.settings.format,
            CompileFormat::Ebook
                | CompileFormat::Epub2
                | CompileFormat::Docx
                | CompileFormat::Rtf
                | CompileFormat::Rtfd
                | CompileFormat::Odt
        ) || (self.settings.format == CompileFormat::WebPage
            && self.settings.web_page.css != WebPageCss::None);
        let mut heading = String::new();
        let mut small_caps = Vec::new();
        for (text, choice) in [
            (
                definition.title_prefix.as_str(),
                definition.title_prefix_case,
            ),
            (title.as_deref().unwrap_or_default(), definition.title_case),
            (
                definition.title_suffix.as_str(),
                definition.title_suffix_case,
            ),
        ] {
            if text.is_empty() {
                continue;
            }
            match choice {
                HeadingCase::Normal => heading.push_str(text),
                HeadingCase::SmallCaps if preserve_small_caps => {
                    let start = heading.len();
                    heading.push_str(text);
                    small_caps.push(start..heading.len());
                }
                HeadingCase::Uppercase | HeadingCase::SmallCaps => {
                    heading.push_str(&text.to_uppercase());
                }
                HeadingCase::Lowercase => heading.push_str(&text.to_lowercase()),
            }
        }
        (
            (!heading.is_empty()).then_some(Cow::Owned(heading)),
            small_caps,
        )
    }

    fn render_layout_context<'a>(
        &mut self,
        item: &'a Item,
        inclusion: &LayoutInclusion,
        omit_subtitle: bool,
    ) -> Option<Cow<'a, str>> {
        let synopsis = self.render_extra(
            item,
            inclusion.synopsis,
            "Synopsis",
            item.synopsis.as_deref(),
            omit_subtitle,
        );
        if !inclusion.metadata {
            return synopsis;
        }
        let metadata = &self.project.metadata;
        let mut lines = Vec::new();
        for (name, value) in [
            ("Label", metadata.label_name(item)),
            (&metadata.status_field_name, metadata.status_name(item)),
        ] {
            if let Some(value) = value {
                lines.push(format!("{name}: {value}"));
            }
        }
        use crate::metadata::FieldValue;
        for field in &metadata.fields {
            let value = match item.metadata.custom.get(&field.id) {
                Some(FieldValue::Text(value) | FieldValue::Date(value)) => value.as_str(),
                Some(FieldValue::Checkbox(true)) => "Yes",
                Some(FieldValue::Checkbox(false)) => "No",
                Some(FieldValue::List(id)) => {
                    let Some(choice) = field.options.iter().find(|choice| choice.id == *id) else {
                        continue;
                    };
                    &choice.name
                }
                None => continue,
            };
            lines.push(format!("{}: {value}", field.name));
        }
        if lines.is_empty() {
            return synopsis;
        }
        let mut rendered = lines.join("\n");
        if let Some(synopsis) = synopsis {
            rendered.push_str("\n\n");
            rendered.push_str(&synopsis);
        }
        Some(Cow::Owned(rendered))
    }

    fn render_extra<'a>(
        &mut self,
        item: &Item,
        enabled: bool,
        subtitle: &str,
        text: Option<&'a str>,
        omit_subtitle: bool,
    ) -> Option<Cow<'a, str>> {
        let text = text.filter(|text| enabled && !text.is_empty())?;
        let links = if subtitle == "Notes" {
            item.note_links()
        } else {
            &[]
        };
        let mut input = Self::linked_input(text, links, 0);
        input.strip_image_markers();
        let text = self.render_input(item, input);
        Some(
            if omit_subtitle
                || self.settings.suppress_section_subtitles
                || (subtitle == "Synopsis"
                    && ((self.settings.preset().is_markdown_outline()
                        && self.settings.format.is_markdown())
                        || (self.settings.preset() == CompilePreset::OutlineDocument
                            && matches!(
                                self.settings.format,
                                CompileFormat::Pdf
                                    | CompileFormat::Rtf
                                    | CompileFormat::Rtfd
                                    | CompileFormat::Docx
                                    | CompileFormat::Odt
                            ))))
            {
                text
            } else {
                Cow::Owned(format!("{subtitle}\n{text}"))
            },
        )
    }

    fn measure_parts(
        &self,
        title: Option<&str>,
        text: Option<&str>,
        synopsis: Option<&str>,
        notes: Option<&str>,
    ) -> statistics::Totals {
        let options = self.settings.statistics_options;
        let mut counts = statistics::Totals::default();
        let mut parts = [
            title.filter(|_| options.main_text),
            text.filter(|_| options.main_text),
            synopsis.filter(|_| options.synopsis),
            notes.filter(|_| options.notes),
        ]
        .into_iter()
        .flatten()
        .peekable();
        while let Some(part) = parts.next() {
            counts.add_text(part, options.omit_spaces);
            if parts.peek().is_some() {
                counts.separate();
                counts.separate();
            }
        }
        counts
    }

    fn prepare_chapter<'a>(
        &mut self,
        item: &'a Item,
        named_notes: &NamedFootnotes<'a>,
        render_inline_annotations: bool,
        mut load_image: impl FnMut(&InlineImage) -> io::Result<EbookAsset>,
    ) -> io::Result<PreparedChapter<'a>> {
        let layout = self.settings.layout(self.project, item);
        let inclusion = self.settings.layout_inclusion(layout);
        let (heading, heading_small_caps) = self.render_layout_title(item, layout, inclusion.title);
        let run_in = self.can_run_in_heading(layout, &inclusion, heading.as_deref());
        let preserve_heading_whitespace =
            self.settings
                .layout_definition(layout)
                .is_some_and(|definition| {
                    !definition.title_prefix.is_empty() || !definition.title_suffix.is_empty()
                });
        let has_layout_heading = heading.is_some();
        let (title, heading_override) = if inclusion.title {
            (heading.unwrap_or_default().into_owned(), None)
        } else {
            (item.title.clone(), heading)
        };
        let synopsis = self.render_layout_context(item, &inclusion, run_in);
        let mut notes = None;
        if !self.settings.notes_after_text {
            notes = self.render_extra(
                item,
                inclusion.notes,
                "Notes",
                item.notes.as_deref(),
                run_in,
            );
        }
        let mut chapter = PreparedChapter {
            id: item.id,
            title,
            heading: inclusion.title && has_layout_heading,
            heading_small_caps,
            heading_override,
            run_in: None,
            preserve_heading_whitespace,
            has_body: inclusion.text,
            text: String::new(),
            synopsis,
            notes,
            images: Vec::new(),
            links: Vec::new(),
            formats: Vec::new(),
            script: Vec::new(),
            footnotes: Vec::new(),
        };
        if inclusion.text {
            let script = if self.settings.preset() == CompilePreset::EbookScreenplay
                || (self.settings.format == CompileFormat::Epub2
                    && matches!(
                        layout,
                        SectionLayout::EbookScriptText | SectionLayout::EbookScriptTitlePage
                    )) {
                ebook_catalog::script_paragraphs(item)
            } else {
                Vec::new()
            };
            let mut include_pass = includes::ExpansionPass::default();
            let body = EbookChapterBody {
                item,
                script,
                prefixes: self.script_prefixes(item),
            };
            let mut cursor = 0;
            for image in item.rich_text.iter().flat_map(|rich| rich.images()) {
                if cursor > image.anchor || !image.is_anchored_in(&item.text) {
                    return Err(io::Error::other(format!(
                        "Invalid image position in {}.",
                        item.title
                    )));
                };
                if item
                    .rich_text
                    .iter()
                    .flat_map(|rich| rich.annotations())
                    .any(|note| note.kind.is_inline() && note.range.contains(&image.anchor))
                {
                    continue;
                }
                self.append_chapter_fragment(
                    &body,
                    cursor..image.anchor,
                    named_notes,
                    render_inline_annotations,
                    &mut chapter,
                    &mut include_pass,
                );
                let bytes = load_image(image).map_err(|err| {
                    io::Error::other(format!(
                        "Could not include image {} in {}. {err}",
                        image.name, item.title
                    ))
                })?;
                chapter.images.push((chapter.text.len(), image, bytes));
                chapter.text.push(IMAGE_MARKER);
                cursor = image.anchor + IMAGE_MARKER.len_utf8();
            }
            self.append_chapter_fragment(
                &body,
                cursor..item.text.len(),
                named_notes,
                render_inline_annotations,
                &mut chapter,
                &mut include_pass,
            );
        }
        if self.settings.notes_after_text {
            chapter.notes = self.render_extra(
                item,
                inclusion.notes,
                "Notes",
                item.notes.as_deref(),
                run_in,
            );
        }
        if run_in {
            let target = RunInTarget::first(
                chapter.synopsis.as_deref(),
                chapter.notes.as_deref(),
                Some(&chapter.text),
                self.settings.notes_after_text,
            );
            let mut heading = chapter
                .visible_title()
                .map(|title| Cow::Owned(title.to_owned()));
            chapter.run_in =
                RunInHeading::split(target, &mut heading, &mut chapter.heading_small_caps);
            if chapter.run_in.is_some() {
                chapter.heading = false;
                chapter.heading_override = heading;
            }
        }
        Ok(chapter)
    }

    fn append_chapter_fragment<'a>(
        &mut self,
        body: &EbookChapterBody<'a, '_>,
        range: Range<usize>,
        named_notes: &NamedFootnotes<'a>,
        render_inline_annotations: bool,
        chapter: &mut PreparedChapter<'a>,
        include_pass: &mut includes::ExpansionPass,
    ) {
        let item = body.item;
        let offset = range.start;
        let mut input = Self::body_input(item, &item.text[range.clone()], offset);
        let first = body.script.partition_point(|(start, _)| *start < offset);
        input.script_paragraphs = body.script[first..]
            .iter()
            .take_while(|(start, _)| *start <= range.end)
            .map(|(start, kind)| (start - offset, *kind))
            .collect();
        if let Some(rich) = &item.rich_text {
            let spans = rich.spans();
            let first = spans.partition_point(|span| span.range.end <= offset);
            input.formats = spans[first..]
                .iter()
                .take_while(|span| span.range.start < range.end)
                .map(|span| FormatSpan {
                    range: span.range.start.max(offset) - offset
                        ..span.range.end.min(range.end) - offset,
                    format: span.format,
                })
                .filter(|span| !span.range.is_empty())
                .collect();
        }
        let removals = Self::collect_notes(self.settings, item, &mut input, offset, named_notes);
        input.apply_script_prefixes(&body.prefixes, offset, &removals);
        input.strip_image_markers();
        self.resolve_input_with_includes(item, &mut input, include_pass);
        if render_inline_annotations {
            let mut inline = Vec::new();
            input.annotations.retain(|note| {
                if note.kind == AnnotationKind::InlineAnnotation {
                    inline.push((note.end, note.body));
                    false
                } else {
                    true
                }
            });
            for (position, body) in inline.into_iter().rev() {
                let mut markup = String::new();
                self.settings.write_inline_annotation(&mut markup, body);
                input.text.to_mut().insert_str(position, &markup);
                input.remap_anchors(&(position..position), markup.len(), true, true);
            }
        }
        if !self.settings.remove_hyperlinks {
            chapter
                .links
                .extend(input.links.into_iter().filter_map(|link| {
                    let href = match link.target {
                        ReferenceTarget::Item(id) if self.settings.convert_ebook_links => {
                            self.ebook_destinations.get(&id)?.clone()
                        }
                        ReferenceTarget::External(address)
                            if ReferenceTarget::External(address.clone())
                                .validate()
                                .is_ok() =>
                        {
                            address
                        }
                        _ => return None,
                    };
                    Some(EbookLink {
                        range: link.range.start + chapter.text.len()
                            ..link.range.end + chapter.text.len(),
                        href,
                    })
                }));
        }
        chapter
            .footnotes
            .extend(input.annotations.into_iter().map(|mut note| {
                note.end += chapter.text.len();
                note
            }));
        let offset = chapter.text.len();
        chapter
            .formats
            .extend(input.formats.into_iter().map(|mut span| {
                span.range.start += offset;
                span.range.end += offset;
                span
            }));
        chapter.script.extend(
            input
                .script_paragraphs
                .into_iter()
                .map(|(start, kind)| (start + offset, kind)),
        );
        chapter.text.push_str(&input.text);
    }

    fn extract_notes<'a>(
        settings: &CompileSettings,
        item: &'a Item,
        input: &mut RenderInput<'a>,
        offset: usize,
        named_notes: &NamedFootnotes<'a>,
    ) {
        let removals = Self::collect_notes(settings, item, input, offset, named_notes);
        input.replace_matches(&removals, "", false);
    }

    fn collect_notes<'a>(
        settings: &CompileSettings,
        item: &'a Item,
        input: &mut RenderInput<'a>,
        offset: usize,
        named_notes: &NamedFootnotes<'a>,
    ) -> Vec<Range<usize>> {
        let end = offset + input.text.len();
        let mut removals = Vec::new();
        for note in item.rich_text.iter().flat_map(|rich| rich.annotations()) {
            let Some(source) = item
                .text
                .get(note.range.clone())
                .filter(|text| !text.is_empty())
            else {
                continue;
            };
            if note.kind.is_inline() {
                let start = note.range.start.max(offset);
                let finish = note.range.end.min(end);
                if start >= finish {
                    continue;
                }
                removals.push(start - offset..finish - offset);
                let body = match note.kind {
                    AnnotationKind::InlineFootnote if settings.includes_footnotes() => {
                        named_notes.body(item.id, note.id, source)
                    }
                    AnnotationKind::InlineAnnotation
                        if if settings.format == CompileFormat::Fountain {
                            settings.fountain.include_comments
                        } else if settings.is_fdx_screenplay() {
                            !settings.omit_comments
                        } else {
                            settings.include_inline_annotations
                        } =>
                    {
                        Some(source)
                    }
                    _ => None,
                };
                if note.range.start >= offset
                    && let Some(body) = body
                {
                    input.annotations.push(OutputAnnotation {
                        end: start - offset,
                        anchor_start: None,
                        kind: note.kind,
                        body,
                        html: (note.kind == AnnotationKind::InlineAnnotation
                            && settings.format.is_markdown()
                            && settings.markdown.html_inline_annotations)
                            .then(|| {
                                markdown_annotations::HtmlAnnotation::new(
                                    &item.text,
                                    &note.range,
                                    item.rich_text
                                        .as_ref()
                                        .map_or(&[][..], |rich| rich.soft_breaks()),
                                    note.color.unwrap_or(DEFAULT_INLINE_ANNOTATION_COLOR),
                                )
                            }),
                    });
                }
                continue;
            }
            if note.range.end < offset || note.range.end > end {
                continue;
            }
            let include = match note.kind {
                AnnotationKind::Footnote => settings.includes_footnotes(),
                AnnotationKind::Comment if settings.format == CompileFormat::Fountain => {
                    settings.fountain.include_comments
                }
                AnnotationKind::Comment => {
                    !settings.omit_comments
                        && (matches!(
                            settings.format,
                            CompileFormat::PlainText
                                | CompileFormat::Rtf
                                | CompileFormat::Rtfd
                                | CompileFormat::Docx
                                | CompileFormat::Odt
                                | CompileFormat::WebPage
                                | CompileFormat::FinalDraft
                        ) || (settings.format.is_markdown()
                            && settings.comment_template.is_some()))
                }
                AnnotationKind::InlineFootnote | AnnotationKind::InlineAnnotation => unreachable!(),
            };
            if include {
                input.annotations.push(OutputAnnotation {
                    end: note.range.end - offset,
                    anchor_start: (settings.format.is_markdown()
                        || settings.format == CompileFormat::FinalDraft
                        || (note.kind == AnnotationKind::Comment
                            && (settings.comment_template.is_some()
                                || settings.format.is_word_processing())))
                    .then(|| note.range.start - offset),
                    kind: note.kind,
                    body: &note.body,
                    html: None,
                });
            }
        }
        removals.sort_by_key(|range| range.start);
        input.annotations.sort_by_key(|note| note.end);
        removals
    }

    fn body_input<'a>(item: &Item, text: &'a str, offset: usize) -> RenderInput<'a> {
        let links = item.rich_text.as_ref().map_or(&[][..], |rich| rich.links());
        Self::linked_input(text, links, offset)
    }

    fn linked_input<'a>(text: &'a str, links: &[TextLink], offset: usize) -> RenderInput<'a> {
        let first = links.partition_point(|link| link.range.end <= offset);
        let end = offset + text.len();
        let links = links[first..]
            .iter()
            .take_while(|link| link.range.start < end)
            .filter_map(|link| {
                let start = link.range.start.max(offset) - offset;
                let finish = link.range.end.min(end) - offset;
                text.get(start..finish).filter(|text| !text.is_empty())?;
                Some(BodyLink {
                    range: start..finish,
                    target: link.target.clone(),
                    complete: link.range.start >= offset && link.range.end <= end,
                })
            })
            .collect();
        RenderInput {
            links,
            ..RenderInput::plain(text)
        }
    }

    fn render<'a>(&mut self, item: &Item, text: &'a str) -> Cow<'a, str> {
        self.render_input(item, RenderInput::plain(text))
    }

    fn render_input<'a>(&mut self, item: &Item, mut input: RenderInput<'a>) -> Cow<'a, str> {
        self.resolve_input(item, &mut input);
        input.text
    }

    fn resolve_input(&mut self, item: &Item, input: &mut RenderInput<'_>) {
        self.resolve_input_with_includes(item, input, &mut includes::ExpansionPass::default());
    }

    fn resolve_input_with_includes(
        &mut self,
        item: &Item,
        input: &mut RenderInput<'_>,
        include_pass: &mut includes::ExpansionPass,
    ) {
        let keep_links = self.settings.format.is_markdown() && self.settings.markdown.convert_links;
        for rule in &self.replacements {
            rule.apply(input, keep_links);
        }
        input.affixes = input
            .named_styles
            .affixes(&input.text, &self.settings.markdown.style_rules);
        input
            .affixes
            .retain(|affix| !input.tables.iter().any(|table| table.consumes_affix(affix)));
        let mut edits = Vec::new();
        // Resolve table cells and style affixes in document order relative to body placeholders.
        let mut tables = std::mem::take(&mut input.tables);
        let mut affixes = std::mem::take(&mut input.affixes);
        let mut pending_tables = tables.iter_mut().peekable();
        let mut pending_affixes = affixes.iter_mut().peekable();
        let mut visit = |renderer: &mut Self, offset| {
            loop {
                let table = pending_tables.peek().map(|table| (table.position(), 1));
                let affix = pending_affixes
                    .peek()
                    .map(|affix| (affix.position, if affix.opening { 2 } else { 0 }));
                if let Some(affix) = affix
                    && affix.0 <= offset
                    && table.is_none_or(|table| affix < table)
                {
                    let affix = pending_affixes.next().expect("affix was just peeked");
                    let input = RenderInput::plain(&affix.text);
                    if let Some(expanded) = renderer.expand(
                        item,
                        &input,
                        &mut includes::ExpansionPass::default(),
                        &mut Vec::new(),
                        |_, _| {},
                    ) {
                        affix.text = expanded;
                    }
                } else if let Some(table) =
                    pending_tables.next_if(|table| table.position() <= offset)
                {
                    table.write(renderer, item);
                } else {
                    break;
                }
            }
        };
        let expanded = self.expand(item, input, include_pass, &mut edits, &mut visit);
        visit(self, usize::MAX);
        input.tables = tables;
        input.affixes = affixes;
        if let Some(expanded) = expanded {
            for (range, new_len, formats) in edits.into_iter().rev() {
                input.remap_anchors(&range, new_len, true, false);
                if let Some(formatting) = formats {
                    includes::replace_formats(
                        &mut input.formats,
                        range.start..range.start + new_len,
                        formatting.characters,
                    );
                    includes::replace_formats(
                        &mut input.fonts,
                        range.start..range.start + new_len,
                        formatting.fonts,
                    );
                    if let Some(paragraphs) = formatting.paragraphs {
                        paragraphs.insert(&mut input.paragraph_styles, range.start);
                    }
                }
            }
            input.text = Cow::Owned(expanded);
        }
    }

    pub fn running_value(&self, tag: &str) -> Option<String> {
        self.running_placeholder(tag).map(Cow::into_owned)
    }

    fn running_placeholder(&self, tag: &str) -> Option<Cow<'_, str>> {
        match tag {
            "projecttitle" | "projectname" => Some(Cow::Borrowed(self.full_title)),
            "PROJECTTITLE" | "PROJECTNAME" => Some(Cow::Owned(self.full_title.to_uppercase())),
            "abbr_projecttitle" | "abbr_projectname" | "abbr_title" => {
                Some(Cow::Borrowed(self.abbreviated_title))
            }
            "ABBR_PROJECTTITLE" | "ABBR_PROJECTNAME" | "ABBR_TITLE" => {
                Some(Cow::Owned(self.abbreviated_title.to_uppercase()))
            }
            "compilegroup" | "COMPILEGROUP" | "draftname" | "DRAFTNAME" => {
                let draft = self
                    .project
                    .items
                    .iter()
                    .find(|item| item.kind == Kind::Draft)?;
                let group = if matches!(tag, "compilegroup" | "COMPILEGROUP") {
                    self.settings
                        .scope
                        .and_then(|id| item_in_subtree(draft, id))
                        .filter(|item| item.kind == Kind::Folder)
                        .unwrap_or(draft)
                } else {
                    draft
                };
                Some(if matches!(tag, "COMPILEGROUP" | "DRAFTNAME") {
                    Cow::Owned(group.title.to_uppercase())
                } else {
                    Cow::Borrowed(&group.title)
                })
            }
            _ => self
                .author
                .resolve(tag)
                .or_else(|| self.statistics.resolve(tag, self.project.targets.as_ref())),
        }
    }

    fn expand(
        &mut self,
        item: &Item,
        input: &RenderInput<'_>,
        include_pass: &mut includes::ExpansionPass,
        edits: &mut Vec<PlaceholderEdit>,
        mut visit_offset: impl FnMut(&mut Self, usize),
    ) -> Option<String> {
        let mut formats = BTreeMap::new();
        let mut ranges = Vec::new();
        let result = substitute_placeholders_with_ranges(
            &input.text,
            |tag, range, remainder, escaped| {
                visit_offset(self, range.start);
                if let Some(include) = includes::marker(tag) {
                    if escaped {
                        return Some(Cow::Borrowed(""));
                    }
                    let link = includes::complete_link(&input.links, &range);
                    let insertion =
                        self.includes
                            .resolve(self, Some(item), include, link, include_pass)?;
                    if let Some(mut formatting) = insertion.formatting {
                        if let Some(paragraphs) = &mut formatting.paragraphs {
                            paragraphs.set_receiving_context(
                                &input.text,
                                &range,
                                &input.soft_breaks,
                            );
                        }
                        formats.insert(range.start, formatting);
                    }
                    return Some(Cow::Owned(insertion.text));
                }
                if tag == "--ENDNOTES--"
                    && (matches!(
                        self.settings.format,
                        CompileFormat::PlainText | CompileFormat::Rtfd
                    ) || self.settings.gathers_paged_endnotes())
                {
                    if escaped {
                        return Some(Cow::Borrowed(""));
                    }
                    self.found_endnotes_marker = true;
                    return Some(
                        self.endnotes_at_marker
                            .take()
                            .map_or(Cow::Borrowed(""), Cow::Owned),
                    );
                }
                if let Ok(index) = input
                    .links
                    .binary_search_by_key(&range.start, |link| link.range.start)
                    && input.links[index].complete
                    && input.links[index].range == range
                    && let ReferenceTarget::Item(id) = input.links[index].target
                    && let Some(target) = self.project.get(id)
                {
                    if tag == "htmlref"
                        && let Some(destination) = self.ebook_destinations.get(&id)
                    {
                        return Some(Cow::Owned(destination.clone()));
                    }
                    if document_variables::supports_link_target(tag) {
                        return document_variables::resolve(self.project, target, tag);
                    }
                }
                if tag.contains("<$") {
                    if !counters::is_compound_counter(tag) {
                        return None;
                    }
                    let resolved = substitute_placeholders(tag, |variable, _, _| {
                        document_variables::resolve(self.project, item, variable)
                    })?;
                    return self.counters.resolve(&resolved, remainder, escaped);
                }
                // Own project values before trying mutating counters so the callback
                // does not retain a borrow of the renderer between placeholders.
                self.running_value(tag)
                    .map(Cow::Owned)
                    .or_else(|| document_variables::resolve(self.project, item, tag))
                    .or_else(|| self.counters.resolve(tag, remainder, escaped))
            },
            |range, new_len| ranges.push((range, new_len)),
        );
        edits.extend(ranges.into_iter().map(|(range, new_len)| {
            let insertion = formats.remove(&range.start);
            (range, new_len, insertion)
        }));
        result
    }
}

pub(crate) fn allows_file_include_link(label: &str, address: &str) -> bool {
    label.eq_ignore_ascii_case("<$include>") && includes::file_url_path(address).is_some()
}

fn without_image_markers(text: &str) -> Cow<'_, str> {
    if text.contains(IMAGE_MARKER) {
        Cow::Owned(text.replace(IMAGE_MARKER, ""))
    } else {
        Cow::Borrowed(text)
    }
}

pub(crate) fn substitute_placeholders<'value>(
    text: &str,
    mut resolve: impl FnMut(&str, &str, bool) -> Option<Cow<'value, str>>,
) -> Option<String> {
    substitute_placeholders_with_ranges(
        text,
        |tag, _, remainder, escaped| resolve(tag, remainder, escaped),
        |_, _| {},
    )
}

fn substitute_placeholders_with_ranges<'value>(
    text: &str,
    mut resolve: impl FnMut(&str, Range<usize>, &str, bool) -> Option<Cow<'value, str>>,
    mut on_edit: impl FnMut(Range<usize>, usize),
) -> Option<String> {
    let mut result = None;
    let mut copied = 0;
    for (start, tag_end) in placeholder_ranges(text) {
        let tag = &text[start + "<$".len()..tag_end - 1];
        let escaped_prefix = text[copied..start].strip_suffix('\\');
        let Some(value) = resolve(
            tag,
            start..tag_end,
            &text[tag_end..],
            escaped_prefix.is_some(),
        ) else {
            continue;
        };
        let out = result.get_or_insert_with(|| String::with_capacity(text.len()));
        if let Some(prefix) = escaped_prefix {
            out.push_str(prefix);
            out.push_str(&text[start..tag_end]);
            on_edit(start - 1..tag_end, tag_end - start);
        } else {
            out.push_str(&text[copied..start]);
            out.push_str(&value);
            on_edit(start..tag_end, value.len());
        }
        copied = tag_end;
    }
    result.map(|mut out| {
        out.push_str(&text[copied..]);
        out
    })
}

fn placeholder_ranges(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut delimiters = text.match_indices(['<', '>']);
    std::iter::from_fn(move || {
        let mut start = 0;
        let mut depth = 0;
        for (offset, delimiter) in delimiters.by_ref() {
            if delimiter == "<" && text.as_bytes().get(offset + 1) == Some(&b'$') {
                if depth == 0 {
                    start = offset;
                }
                depth += 1;
            } else if delimiter == ">" && depth > 0 {
                depth -= 1;
                if depth == 0 {
                    return Some((start, offset + 1));
                }
            }
        }
        None
    })
}

struct PreparedWordImage {
    offset: usize,
    bytes: Vec<u8>,
    format: image::ImageFormat,
    width: u32,
    height: u32,
}

impl PreparedWordImage {
    fn load(offset: usize, image: &InlineImage) -> io::Result<Self> {
        Self::load_in_project(offset, image, None)
    }

    fn load_in_project(
        offset: usize,
        image: &InlineImage,
        project: Option<&Project>,
    ) -> io::Result<Self> {
        let load = || {
            let bytes = match project {
                Some(project) => project.inline_image_bytes(image)?,
                None => image.read_display_bytes()?,
            };
            let (format, width, height) = crate::rich_text::validate_image_data(&bytes)?;
            let (width, height) = match &image.source {
                crate::rich_text::ImageSource::Binder(source) => {
                    (source.width.max(1), source.height.max(1))
                }
                _ => (width, height),
            };
            Ok::<_, io::Error>(Self {
                offset,
                bytes,
                format,
                width,
                height,
            })
        };
        load().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not include image {}. {error}", image.name),
            )
        })
    }
}

fn apply_layout_sample(input: &mut RenderInput<'_>, sample: &LayoutFormattingSample) {
    let mut fonts = Vec::new();
    let mut previous = 0;
    for preserved in input
        .preserved
        .iter()
        .cloned()
        .chain(std::iter::once(input.text.len()..input.text.len()))
    {
        if let Some(font) = &sample.font
            && previous < preserved.start
        {
            fonts.push(FontSpan {
                range: previous..preserved.start,
                format: font.clone(),
            });
        }
        let first = input
            .fonts
            .partition_point(|span| span.range.end <= preserved.start);
        for span in input.fonts[first..]
            .iter()
            .take_while(|span| span.range.start < preserved.end)
        {
            let start = preserved.start.max(span.range.start);
            let end = preserved.end.min(span.range.end);
            if start < end {
                fonts.push(FontSpan {
                    range: start..end,
                    format: span.format.clone(),
                });
            }
        }
        previous = preserved.end;
    }
    input.fonts = fonts;
    apply_sample_character_format(input, sample.character_format());
    let existing = std::mem::take(&mut input.paragraph_styles);
    input.paragraph_styles = std::iter::once(0)
        .chain(
            crate::rich_text::paragraph_breaks(&input.text)
                .filter(|range| input.soft_breaks.binary_search(&range.start).is_err())
                .map(|range| range.end),
        )
        .filter_map(|start| {
            let preserved = input.preserved.partition_point(|range| range.end <= start);
            if input
                .preserved
                .get(preserved)
                .is_some_and(|range| range.contains(&start))
            {
                let index = existing
                    .binary_search_by_key(&start, |style| style.start)
                    .ok()?;
                Some(existing[index].clone())
            } else {
                Some(ParagraphStyle {
                    start,
                    format: sample.paragraph.clone(),
                })
            }
        })
        .collect();
}

fn apply_sample_character_format(
    input: &mut RenderInput<'_>,
    baseline: crate::rich_text::CharacterFormat,
) {
    if baseline == crate::rich_text::CharacterFormat::default() {
        return;
    }
    let mut boundaries = vec![0, input.text.len()];
    boundaries.extend(
        input
            .formats
            .iter()
            .flat_map(|span| [span.range.start, span.range.end]),
    );
    boundaries.extend(
        input
            .preserved
            .iter()
            .flat_map(|range| [range.start, range.end]),
    );
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut formats = input.formats.iter().peekable();
    let mut preserved = input.preserved.iter().peekable();
    let mut updated = Vec::new();
    for bounds in boundaries.windows(2) {
        let [start, end] = [bounds[0], bounds[1]];
        while formats.peek().is_some_and(|span| span.range.end <= start) {
            formats.next();
        }
        while preserved.peek().is_some_and(|range| range.end <= start) {
            preserved.next();
        }
        let mut format = formats
            .peek()
            .filter(|span| span.range.contains(&start))
            .map_or_else(crate::rich_text::CharacterFormat::default, |span| {
                span.format
            });
        if format.paragraph_style_identity().is_none()
            && !preserved.peek().is_some_and(|range| range.contains(&start))
        {
            format.bold |= baseline.bold;
            // An italic Main Text sample reverses direct italic emphasis.
            format.italic ^= baseline.italic;
            format.foreground = format.foreground.or(baseline.foreground);
        }
        if format != crate::rich_text::CharacterFormat::default() {
            updated.push(FormatSpan {
                range: start..end,
                format,
            });
        }
    }
    input.formats = updated;
}

fn fonts_with_family(
    source: &[FontSpan],
    length: usize,
    family: &str,
    inherited_half_points: u16,
) -> Vec<FontSpan> {
    let span = |range, half_points| FontSpan {
        range,
        format: FontFormat {
            family: family.to_owned(),
            half_points,
        },
    };
    let mut fonts = Vec::with_capacity(source.len() + 1);
    let mut previous = 0;
    for old in source {
        if previous < old.range.start {
            fonts.push(span(previous..old.range.start, inherited_half_points));
        }
        fonts.push(span(old.range.clone(), old.format.half_points));
        previous = old.range.end;
    }
    if previous < length {
        fonts.push(span(previous..length, inherited_half_points));
    }
    fonts
}

struct NotesFormatting {
    character: crate::rich_text::CharacterFormat,
    font: Option<FontFormat>,
    paragraph: Option<ParagraphFormat>,
}

#[derive(Default)]
struct RenderedSection<'a> {
    title: Option<Cow<'a, str>>,
    title_role: word_processing::TitleRole,
    title_small_caps: Vec<Range<usize>>,
    run_in_target: Option<RunInTarget>,
    run_in: Option<RunInHeading>,
    subtitle: Option<Cow<'a, str>>,
    page_break_before: bool,
    column_layout: Option<text_columns::ColumnLayout>,
    text: Option<Cow<'a, str>>,
    synopsis: Option<Cow<'a, str>>,
    notes: Option<Cow<'a, str>>,
    notes_formatting: Option<NotesFormatting>,
    default_body_separator: bool,
    bookmark_span: Option<Range<usize>>,
    annotations: Vec<OutputAnnotation<'a>>,
    links: Vec<BodyLink>,
    images: Vec<(usize, &'a InlineImage)>,
    formats: Vec<FormatSpan>,
    paragraph_styles: Vec<ParagraphStyle>,
    script_paragraphs: Vec<(usize, crate::scriptwriting::Element)>,
    preserved: Vec<Range<usize>>,
    fonts: Vec<FontSpan>,
    soft_breaks: Vec<usize>,
    list_edits: Vec<markdown_lists::Edit>,
    tables: Vec<markdown_lists::Edit>,
    word_tables: Vec<word_processing::PlacedTable<'a>>,
    html_lists: Vec<crate::rich_text::ListPrefix>,
    affixes: Vec<markdown_styles::Affix>,
}

impl RenderedSection<'_> {
    fn shift_title_small_caps(&mut self, prefix: usize) {
        for range in &mut self.title_small_caps {
            range.start += prefix;
            range.end += prefix;
        }
    }

    fn has_word_content(&self) -> bool {
        self.has_content() || !self.images.is_empty() || !self.annotations.is_empty()
    }

    fn has_content(&self) -> bool {
        !self.word_tables.is_empty()
            || [
                &self.title,
                &self.subtitle,
                &self.text,
                &self.synopsis,
                &self.notes,
            ]
            .into_iter()
            .flatten()
            .any(|text| !text.trim().is_empty())
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum RunInTarget {
    Synopsis,
    Notes,
    Text,
}

impl RunInTarget {
    fn ordered<'a>(
        synopsis: Option<&'a str>,
        notes: Option<&'a str>,
        text: Option<&'a str>,
        notes_after_text: bool,
    ) -> [(Self, Option<&'a str>); 3] {
        let mut fields = [
            (Self::Synopsis, synopsis),
            (Self::Notes, notes),
            (Self::Text, text),
        ];
        if notes_after_text {
            fields.swap(1, 2);
        }
        fields
    }

    fn first(
        synopsis: Option<&str>,
        notes: Option<&str>,
        text: Option<&str>,
        notes_after_text: bool,
    ) -> Option<Self> {
        Self::ordered(synopsis, notes, text, notes_after_text)
            .into_iter()
            .find_map(|(target, value)| {
                value.filter(|text| !text.trim().is_empty()).map(|_| target)
            })
    }
}

struct RunInHeading {
    target: RunInTarget,
    line: String,
    line_break: String,
    small_caps: Vec<Range<usize>>,
}

impl RunInHeading {
    fn split(
        target: Option<RunInTarget>,
        title: &mut Option<Cow<'_, str>>,
        small_caps: &mut Vec<Range<usize>>,
    ) -> Option<Self> {
        let target = target?;
        let heading = title.as_deref()?;
        let line_break = crate::rich_text::paragraph_breaks(heading)
            .next_back()
            .unwrap_or(0..0);
        let line = &heading[line_break.end..];
        if line.trim().is_empty() {
            return None;
        }
        let run_in = Self {
            target,
            line: line.to_owned(),
            line_break: heading[line_break.clone()].to_owned(),
            small_caps: small_caps
                .iter()
                .filter(|range| range.end > line_break.end)
                .map(|range| range.start.saturating_sub(line_break.end)..range.end - line_break.end)
                .collect(),
        };
        small_caps.retain_mut(|range| {
            range.end = range.end.min(line_break.start);
            range.start < range.end
        });
        *title =
            (!line_break.is_empty()).then(|| Cow::Owned(heading[..line_break.start].to_owned()));
        Some(run_in)
    }

    fn separator(&self) -> &'static str {
        if self.line.ends_with(char::is_whitespace) {
            ""
        } else {
            " "
        }
    }
}

fn assemble_section<'a>(
    title: Option<Cow<'a, str>>,
    text: Option<Cow<'a, str>>,
    synopsis: Option<Cow<'a, str>>,
    notes: Option<Cow<'a, str>>,
    notes_after_text: bool,
    run_in: Option<&RunInHeading>,
) -> Cow<'a, str> {
    if let Some(run_in) = run_in {
        let mut output = title.map(Cow::into_owned).unwrap_or_default();
        output.push_str(&run_in.line_break);
        for (target, text) in RunInTarget::ordered(
            synopsis.as_deref(),
            notes.as_deref(),
            text.as_deref(),
            notes_after_text,
        ) {
            let Some(text) = text.filter(|text| !text.is_empty()) else {
                continue;
            };
            if target == run_in.target {
                output.push_str(&run_in.line);
                output.push_str(run_in.separator());
            }
            output.push_str(text);
            output.push_str("\n\n");
        }
        output.truncate(output.len().saturating_sub(2));
        return Cow::Owned(output);
    }
    if title.is_none() && synopsis.is_none() && notes.is_none() {
        return text.unwrap_or(Cow::Borrowed(""));
    }
    let [first, second] = if notes_after_text {
        [text.as_deref(), notes.as_deref()]
    } else {
        [notes.as_deref(), text.as_deref()]
    };
    Cow::Owned(
        [title.as_deref(), synopsis.as_deref(), first, second]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n\n"),
    )
}

pub(crate) fn heading_lines<'a>(
    text: &'a str,
    small_caps: &'a [Range<usize>],
    separate: bool,
) -> impl Iterator<Item = (&'a str, Vec<Range<usize>>)> + 'a {
    crate::rich_text::paragraph_breaks(text)
        .filter(move |_| separate)
        .chain(std::iter::once(text.len()..text.len()))
        .scan(0, move |start, line_break| {
            let line = &text[*start..line_break.start];
            let styles = small_caps
                .iter()
                .filter_map(|range| {
                    let from = range.start.max(*start);
                    let to = range.end.min(line_break.start);
                    (from < to).then(|| from - *start..to - *start)
                })
                .collect();
            *start = line_break.end;
            Some((line, styles))
        })
}

/// Splits a heading into unstyled and small-caps runs, preserving every character.
pub(crate) fn heading_runs<'a>(
    text: &'a str,
    small_caps: &'a [Range<usize>],
) -> impl Iterator<Item = (&'a str, bool)> {
    let mut cursor = 0;
    small_caps
        .iter()
        .flat_map(move |range| {
            let normal = &text[cursor..range.start];
            cursor = range.end;
            [(normal, false), (&text[range.clone()], true)]
        })
        .chain(std::iter::once((
            &text[small_caps.last().map_or(0, |range| range.end)..],
            false,
        )))
        .filter(|(text, _)| !text.is_empty())
}

struct EbookChapterBody<'a, 'format> {
    item: &'a Item,
    prefixes: Vec<(usize, &'format str)>,
    script: Vec<(usize, crate::scriptwriting::Element)>,
}

struct PreparedChapter<'a> {
    id: Uuid,
    title: String,
    heading: bool,
    heading_override: Option<Cow<'a, str>>,
    run_in: Option<RunInHeading>,
    heading_small_caps: Vec<Range<usize>>,
    preserve_heading_whitespace: bool,
    has_body: bool,
    text: String,
    synopsis: Option<Cow<'a, str>>,
    notes: Option<Cow<'a, str>>,
    images: Vec<(usize, &'a InlineImage, EbookAsset)>,
    links: Vec<EbookLink>,
    formats: Vec<FormatSpan>,
    script: Vec<(usize, crate::scriptwriting::Element)>,
    footnotes: Vec<OutputAnnotation<'a>>,
}

enum EbookAsset {
    Raster(Vec<u8>),
    MathMl(String),
}

impl Default for EbookAsset {
    fn default() -> Self {
        Self::Raster(Vec::new())
    }
}
impl PreparedChapter<'_> {
    fn visible_title(&self) -> Option<&str> {
        self.heading_override
            .as_deref()
            .or_else(|| self.heading.then_some(self.title.as_str()))
    }

    fn format_opening_words(&mut self, opening: opening_words::OpeningWords) {
        let range = opening_words::range(&self.text, opening.count);
        if range.is_empty() {
            return;
        }
        if opening.small_caps {
            opening_words::small_caps(&mut self.formats, range);
            return;
        }
        for (edit, replacement) in opening_words::uppercase_edits(&self.text, range) {
            self.text.replace_range(edit.clone(), &replacement);
            let new_len = replacement.len();
            let offset = |position: &mut usize| {
                if *position >= edit.end {
                    *position = *position - edit.len() + new_len;
                }
            };
            for (anchor, _, _) in &mut self.images {
                offset(anchor);
            }
            for link in &mut self.links {
                offset(&mut link.range.start);
                offset(&mut link.range.end);
            }
            for (start, _) in &mut self.script {
                offset(start);
            }
            for note in &mut self.footnotes {
                offset(&mut note.end);
            }
            markdown_rich_text::remap_spans(&mut self.formats, &edit, new_len);
        }
    }

    fn include_extra_text(&mut self, notes_after_text: bool) {
        if !self.has_body && self.run_in.is_none() {
            self.text = self.synopsis.as_deref().unwrap_or_default().to_owned();
            return;
        }
        let mut prefix = String::new();
        let mut suffix = String::new();
        let mut heading_span = None;
        for (target, text) in RunInTarget::ordered(
            self.synopsis.as_deref(),
            self.notes.as_deref(),
            Some(&self.text),
            notes_after_text,
        ) {
            let append_notes = target == RunInTarget::Notes && notes_after_text;
            let body_end = prefix.len() + self.text.len();
            let (output, offset) = if append_notes {
                (&mut suffix, body_end)
            } else {
                (&mut prefix, 0)
            };
            if append_notes
                && text.is_some_and(|text| self.run_in.is_none() || !text.is_empty())
                && (self.run_in.is_none() || body_end > 0)
            {
                output.push_str("\n\n");
            }
            if let Some(heading) = self
                .run_in
                .as_ref()
                .filter(|heading| heading.target == target)
            {
                let offset = offset + output.len();
                heading_span = Some(FormatSpan {
                    range: offset..offset + heading.line.len(),
                    format: crate::rich_text::CharacterFormat {
                        bold: true,
                        ..Default::default()
                    },
                });
                output.push_str(&heading.line);
                output.push_str(heading.separator());
            }
            if target != RunInTarget::Text
                && let Some(text) = text.filter(|text| self.run_in.is_none() || !text.is_empty())
            {
                output.push_str(text);
                if target != RunInTarget::Notes || !notes_after_text {
                    output.push_str("\n\n");
                }
            }
        }
        for (anchor, _, _) in &mut self.images {
            *anchor += prefix.len();
        }
        for link in &mut self.links {
            link.range.start += prefix.len();
            link.range.end += prefix.len();
        }
        for note in &mut self.footnotes {
            note.end += prefix.len();
        }
        for span in &mut self.formats {
            span.range.start += prefix.len();
            span.range.end += prefix.len();
        }
        for (start, _) in &mut self.script {
            *start += prefix.len();
        }
        self.text.insert_str(0, &prefix);
        self.text.push_str(&suffix);
        if let Some(span) = heading_span {
            let index = self
                .formats
                .partition_point(|format| format.range.start < span.range.start);
            self.formats.insert(index, span);
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionLayout {
    Text,
    Title,
    TitleAndText,
    TextAndNotes,
    TitleTextAndNotes,
    SynopsisAndText,
    TitleSynopsisAndText,
    SynopsisTextAndNotes,
    TitleSynopsisTextAndNotes,
    Synopsis,
    TitleAndSynopsis,
    EbookSectionText,
    EbookNumberedSection,
    EbookSubHeading,
    EbookScriptText,
    EbookScriptTitlePage,
    EbookNumberedSynopsis,
    EbookNumberedSynopsisRestart,
    NumberedSynopsis,
    RestartNumberedSynopsis,
    TextOnNewPage,
    ScriptTitlePage,
    PartTitleAndText,
    PartTitleSubtitleAndText,
    ChapterTitleAndText,
    ChapterTitleSubtitleAndText,
    DecimalTitle,
    DecimalTitleAndSynopsis,
    Custom(Uuid),
    AsIs,
}

struct LayoutInclusion {
    title: bool,
    metadata: bool,
    synopsis: bool,
    notes: bool,
    text: bool,
}

impl SectionLayout {
    fn has_body(self) -> bool {
        !matches!(
            self,
            Self::Title
                | Self::Synopsis
                | Self::TitleAndSynopsis
                | Self::DecimalTitle
                | Self::DecimalTitleAndSynopsis
                | Self::EbookSubHeading
                | Self::EbookNumberedSynopsis
                | Self::EbookNumberedSynopsisRestart
                | Self::NumberedSynopsis
                | Self::RestartNumberedSynopsis
        )
    }

    pub fn has_title(self) -> bool {
        matches!(
            self,
            Self::Title
                | Self::TitleAndText
                | Self::TitleAndSynopsis
                | Self::DecimalTitle
                | Self::DecimalTitleAndSynopsis
                | Self::EbookSubHeading
                | Self::EbookNumberedSection
                | Self::TitleTextAndNotes
                | Self::TitleSynopsisAndText
                | Self::TitleSynopsisTextAndNotes
                | Self::PartTitleAndText
                | Self::PartTitleSubtitleAndText
                | Self::ChapterTitleAndText
                | Self::ChapterTitleSubtitleAndText
        )
    }

    fn break_before(self) -> bool {
        matches!(self, Self::TextOnNewPage | Self::ScriptTitlePage)
    }

    fn break_after(self) -> bool {
        self == Self::ScriptTitlePage
    }

    fn title_role(self) -> word_processing::TitleRole {
        use word_processing::TitleRole;
        match self {
            Self::PartTitleAndText | Self::PartTitleSubtitleAndText => TitleRole::Part,
            Self::ChapterTitleAndText | Self::ChapterTitleSubtitleAndText => TitleRole::Chapter,
            _ => TitleRole::Standard,
        }
    }

    fn has_subtitle(self) -> bool {
        matches!(
            self,
            Self::PartTitleSubtitleAndText | Self::ChapterTitleSubtitleAndText
        )
    }

    fn has_notes(self) -> bool {
        matches!(
            self,
            Self::TextAndNotes
                | Self::TitleTextAndNotes
                | Self::SynopsisTextAndNotes
                | Self::TitleSynopsisTextAndNotes
        )
    }

    fn has_synopsis(self) -> bool {
        matches!(
            self,
            Self::Synopsis
                | Self::NumberedSynopsis
                | Self::RestartNumberedSynopsis
                | Self::TitleAndSynopsis
                | Self::DecimalTitleAndSynopsis
                | Self::EbookNumberedSynopsis
                | Self::EbookNumberedSynopsisRestart
                | Self::SynopsisAndText
                | Self::TitleSynopsisAndText
                | Self::SynopsisTextAndNotes
                | Self::TitleSynopsisTextAndNotes
        )
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct EbookSeparatorSettings {
    pub default: EbookSeparator,
    pub layouts: BTreeMap<SectionLayout, LayoutSeparators>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct LayoutSeparators {
    pub before: Option<EbookSeparator>,
    pub between: Option<EbookSeparator>,
    pub after: Option<EbookSeparator>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct StatisticsOptions {
    pub main_text: bool,
    pub notes: bool,
    pub synopsis: bool,
    pub footnotes: bool,
    pub comments: bool,
    pub omit_spaces: bool,
    pub include_front_matter: bool,
    pub include_back_matter: bool,
}

impl StatisticsOptions {
    fn counts(self, role: CompileSectionRole) -> bool {
        match role {
            CompileSectionRole::FrontMatter => self.include_front_matter,
            CompileSectionRole::MainText => true,
            CompileSectionRole::BackMatter => self.include_back_matter,
        }
    }
}

impl Default for StatisticsOptions {
    fn default() -> Self {
        Self {
            main_text: true,
            notes: true,
            synopsis: true,
            footnotes: true,
            comments: false,
            omit_spaces: false,
            include_front_matter: false,
            include_back_matter: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Replacement {
    pub enabled: bool,
    pub find: String,
    pub replace: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub regular_expression: bool,
}

impl Default for Replacement {
    fn default() -> Self {
        Self {
            enabled: true,
            find: String::new(),
            replace: String::new(),
            case_sensitive: false,
            whole_word: false,
            regular_expression: false,
        }
    }
}

#[cfg(test)]
mod linked_placeholder_tests {
    use super::*;
    use crate::{
        project::Kind,
        rich_text::{ImageSource, RichText},
    };

    #[test]
    fn compile_comment_templates_use_anchor_global_number_and_effective_author() {
        let mut project = Project::new("Fixture");
        for (text, anchor, comment) in [
            ("First token.", 6..11, "Café <$n>"),
            ("Second term.", 7..11, "Review"),
        ] {
            let mut item = Item::new("Document", Kind::Text);
            item.text = text.into();
            let mut rich = RichText::default();
            rich.add_annotation(text, anchor, AnnotationKind::Comment, comment)
                .unwrap();
            item.rich_text = Some(rich);
            project.items[0].children.push(item);
        }
        let sections: Vec<_> = project.items[0]
            .children
            .iter()
            .rev()
            .take(2)
            .rev()
            .map(|item| CompileSection {
                item,
                role: CompileSectionRole::MainText,
            })
            .collect();
        let fallback = AuthorInfo {
            full_name: "Global Author".into(),
            ..Default::default()
        };
        let export = |settings: &CompileSettings| {
            settings
                .renderer_with_author_defaults(&project, "Fixture", Some(&fallback))
                .render_sections(&sections)
                .join("\n\n")
        };
        let mut settings = CompileSettings {
            format: CompileFormat::PlainText,
            comment_template: Some("<$lnk> (<$n>/<$n>, <$author>: <$cmt>)".into()),
            ..Default::default()
        };
        assert_eq!(
            export(&settings),
            "First token (1/1, Global Author: Café <$n>).\n\nSecond term (2/2, Global Author: Review).",
        );
        settings.book_author = "Project Author".into();
        settings.comment_template = Some("<$lnk> [<$date> <$author>: <$cmt>]".into());
        let expected = format!(
            "First token [{} Project Author: Café <$n>].\n\nSecond term [{} Project Author: Review].",
            super::comment_date::today_short(),
            super::comment_date::today_short(),
        );
        assert_eq!(export(&settings), expected);

        settings.format = CompileFormat::Markdown;
        settings.markdown_project_metadata.0.clear();
        settings.comment_template = Some(settings.default_comment_template().to_owned());
        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            settings.markdown.syntax = syntax;
            assert_eq!(
                export(&settings),
                "First {==token==}{>>Café <$n><<}.\n\nSecond {==term==}{>>Review<<}.",
            );
        }
        settings.save_new_format("Review comments").unwrap();
        settings.comment_template = None;
        assert_eq!(export(&settings), "First token.\n\nSecond term.");
        settings.omit_comments = true;
        assert!(settings.apply_saved_format("Review comments"));
        assert!(settings.comment_template.is_some());
        assert!(settings.omit_comments);
        assert_eq!(export(&settings), "First token.\n\nSecond term.");
    }

    #[test]
    fn markdown_comment_templates_preserve_conflicting_links_and_footnotes() {
        let mut project = Project::new("Fixture");
        let item = &mut project.items[0].children[0];
        item.text = "word and note".into();
        let mut rich = RichText::default();
        assert!(rich.set_link(
            &item.text,
            0..4,
            ReferenceTarget::External("https://example.test".into())
        ));
        for (range, kind, body) in [
            (0..4, AnnotationKind::Comment, "Review"),
            (1..3, AnnotationKind::Footnote, "Footnote"),
            (9..13, AnnotationKind::InlineAnnotation, ""),
        ] {
            rich.add_annotation(&item.text, range, kind, body).unwrap();
        }
        item.rich_text = Some(rich);
        let sections = [CompileSection {
            item: &project.items[0].children[0],
            role: CompileSectionRole::MainText,
        }];
        let mut settings = CompileSettings {
            format: CompileFormat::Markdown,
            include_inline_annotations: true,
            comment_template: Some("[<$n>:<$lnk>:<$cmt>]".into()),
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        settings.markdown.convert_links = true;
        let export = |settings: &CompileSettings| {
            settings
                .renderer(&project, "Fixture")
                .render_sections(&sections)
                .join("\n\n")
        };
        assert_eq!(
            export(&settings),
            "[word](https://example.test)[^cf1][1::Review] and {>>note<<}\n\n[^cf1]: Footnote"
        );
        settings.omit_comments = true;
        assert_eq!(
            export(&settings),
            "[word](https://example.test)[^cf1] and {>>note<<}\n\n[^cf1]: Footnote"
        );
    }

    #[test]
    fn markdown_html_annotations_use_color_and_distinguish_paragraphs_from_inline_text() {
        let mut project = Project::new("Fixture");
        let item = &mut project.items[0].children[0];
        item.text = "Lead <draft> & *note* tail.\r\n\r\nOne paragraph.\r\n\r\nLast.".into();
        let mut rich = RichText::default();
        let inline = "<draft> & *note*";
        let start = item.text.find(inline).unwrap();
        let inline_range = start..start + inline.len();
        rich.add_annotation(
            &item.text,
            inline_range.clone(),
            AnnotationKind::InlineAnnotation,
            "",
        )
        .unwrap();
        assert!(rich.recolor_inline_annotations(
            &item.text,
            inline_range,
            Some(crate::rich_text::TextColor::rgb(0x12, 0x34, 0x56)),
        ));
        let paragraph = "\r\nOne paragraph.\r\n";
        let start = item.text.find(paragraph).unwrap();
        rich.add_annotation(
            &item.text,
            start..start + paragraph.len(),
            AnnotationKind::InlineAnnotation,
            "",
        )
        .unwrap();
        item.rich_text = Some(rich);
        let item = &project.items[0].children[0];
        let sections = [CompileSection {
            item,
            role: CompileSectionRole::MainText,
        }];
        let mut settings = CompileSettings {
            format: CompileFormat::Markdown,
            include_inline_annotations: true,
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        settings.markdown.html_inline_annotations = true;
        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            settings.markdown.syntax = syntax;
            let actual = settings
                .renderer(&project, "Fixture")
                .render_sections(&sections)
                .join("\n\n");
            assert_eq!(
                actual,
                concat!(
                    "Lead <span class=\"annotation\" style=\"color: #123456\">&lt;draft&gt; &amp; *note*</span> tail.\r\n\r\n",
                    "<div class=\"annotation\" style=\"color: #d62a34\">One paragraph.</div>\r\n\r\nLast.",
                )
            );
        }
        settings.include_inline_annotations = false;
        let actual = settings
            .renderer(&project, "Fixture")
            .render_sections(&sections)
            .join("\n\n");
        assert_eq!(actual, "Lead  tail.\r\n\r\nLast.");
    }

    #[test]
    fn inline_annotations_omit_by_default_and_use_format_markers_when_included() {
        let mut project = Project::new("Fixture");
        let item = &mut project.items[0].children[0];
        item.text = "Before draft thought after note.".into();
        let mut rich = RichText::default();
        for (range, kind, body) in [
            (7..20, AnnotationKind::InlineAnnotation, ""),
            (21..26, AnnotationKind::Comment, "linked comment"),
            (26..31, AnnotationKind::InlineFootnote, ""),
        ] {
            rich.add_annotation(&item.text, range, kind, body).unwrap();
        }
        item.rich_text = Some(rich);
        let item = &project.items[0].children[0];
        let sections = [CompileSection {
            item,
            role: CompileSectionRole::MainText,
        }];
        let export = |settings: &CompileSettings| {
            settings
                .renderer(&project, "Fixture")
                .render_sections(&sections)
                .join("\n\n")
        };
        let mut settings = CompileSettings {
            format: CompileFormat::PlainText,
            omit_footnotes: true,
            ..Default::default()
        };
        assert_eq!(export(&settings), "Before  after [linked comment].");
        settings.include_inline_annotations = true;
        settings.omit_comments = true;
        assert_eq!(export(&settings), "Before [draft thought] after.");
        settings.format = CompileFormat::Markdown;
        settings.markdown_project_metadata.0.clear();
        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            settings.markdown.syntax = syntax;
            assert_eq!(export(&settings), "Before {>>draft thought<<} after.");
        }
        settings.inline_annotation_markers = Some(["<".into(), ">".into()]);
        assert_eq!(export(&settings), "Before <draft thought> after.");
        settings.save_new_format("Custom annotations").unwrap();
        settings.inline_annotation_markers = None;
        settings.include_inline_annotations = false;
        assert!(settings.apply_saved_format("Custom annotations"));
        assert_eq!(
            settings.inline_annotation_markers,
            Some(["<".into(), ">".into()])
        );
        assert!(!settings.include_inline_annotations);
        settings.include_inline_annotations = true;
        settings.format = CompileFormat::Ebook;
        settings.inline_annotation_markers = None;
        let chapter = settings
            .renderer(&project, "Fixture")
            .prepare_chapter(item, &NamedFootnotes::default(), true, |_| {
                Ok(EbookAsset::default())
            })
            .unwrap();
        assert_eq!(chapter.text, "Before [draft thought] after.");
        assert!(chapter.footnotes.is_empty());
    }

    #[test]
    fn named_inline_footnotes_use_only_compiled_bodies_and_emit_at_the_marker() {
        let mut project = Project::new("Fixture");
        let mut manuscript = |text: &str, note: &str| {
            let mut item = Item::new("Fixture", Kind::Text);
            item.text = text.into();
            let start = text.find(note).unwrap();
            let mut rich = RichText::default();
            rich.add_annotation(
                text,
                start..start + note.len(),
                AnnotationKind::InlineFootnote,
                "",
            )
            .unwrap();
            item.rich_text = Some(rich);
            project.items[0].children.push(item);
        };
        manuscript(
            "Body [Voyage]  Café at sea.  retained.",
            "[Voyage]  Café at sea. ",
        );
        manuscript("Marker[Voyage] end.", "[Voyage]");
        let items = &project.items[0].children;
        let sections = items[items.len() - 2..]
            .iter()
            .map(|item| CompileSection {
                item,
                role: CompileSectionRole::MainText,
            })
            .collect::<Vec<_>>();

        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            let mut settings = CompileSettings {
                format: CompileFormat::Markdown,
                ..Default::default()
            };
            settings.markdown_project_metadata.0.clear();
            settings.markdown.syntax = syntax;
            let export = |settings: &CompileSettings, sections: &[CompileSection<'_>]| {
                settings
                    .renderer(&project, "Fixture")
                    .render_sections(sections)
                    .join("\n\n")
            };
            assert_eq!(
                export(&settings, &sections),
                "Body  retained.\n\nMarker[^fn1] end.\n\n[^fn1]: Café at sea."
            );
            assert_eq!(
                export(&settings, &sections[1..]),
                "Marker[^fn1] end.\n\n[^fn1]: [Voyage]"
            );
            settings
                .section_layouts
                .insert(sections[0].item.id, SectionLayout::Title);
            assert_eq!(
                export(&settings, &sections),
                "# Fixture\n\nMarker[^fn1] end.\n\n[^fn1]: [Voyage]"
            );
            settings.section_layouts.clear();
            settings.omit_footnotes = true;
            assert_eq!(
                export(&settings, &sections),
                "Body  retained.\n\nMarker end."
            );
        }

        let settings = CompileSettings {
            format: CompileFormat::Ebook,
            ..Default::default()
        };
        let path =
            std::env::temp_dir().join(format!("scribbler-named-notes-{}.epub", Uuid::new_v4()));
        settings
            .export_ebook(
                &project,
                sections.iter().map(|section| CompileSection {
                    item: section.item,
                    role: section.role,
                }),
                "Fixture",
                &path,
            )
            .unwrap();
        let read_entry = |name: &str| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(format!("EPUB/{name}"))
                .output()
                .unwrap();
            assert!(output.status.success(), "{name}");
            String::from_utf8(output.stdout).unwrap()
        };
        let first = read_entry("chapter-1.xhtml");
        let second = read_entry("chapter-2.xhtml");
        let notes = read_entry("notes.xhtml");
        std::fs::remove_file(path).unwrap();
        assert!(first.contains("Body  retained."));
        assert!(!first.contains("noteref"));
        assert!(second.contains("Marker<sup><a epub:type=\"noteref\""));
        assert!(notes.contains("Café at sea."));
        assert!(!notes.contains("[Voyage]"));
    }

    #[test]
    fn inline_footnotes_extract_from_plain_paged_and_epub_body() {
        let mut project = Project::new("Fixture");
        let item = &mut project.items[0].children[0];
        item.text = "First  Café note  later".into();
        let end = item.text.find("later").unwrap();
        let mut rich = RichText::default();
        rich.add_annotation(&item.text, 6..end - 1, AnnotationKind::InlineFootnote, "")
            .unwrap();
        item.rich_text = Some(rich);
        let item = &project.items[0].children[0];
        let sections = [CompileSection {
            item,
            role: CompileSectionRole::MainText,
        }];
        let mut settings = CompileSettings {
            section_layouts: BTreeMap::from([(item.id, SectionLayout::Text)]),
            format: CompileFormat::PlainText,
            ..Default::default()
        };
        let mut renderer = settings.renderer(&project, "Fixture");
        let plain = renderer.render_sections(&sections).join("\n\n");
        assert!(plain.starts_with("First [1] later"));
        assert!(plain.ends_with("Café note"));
        settings.format = CompileFormat::Pdf;
        let mut renderer = settings.renderer(&project, "Fixture");
        assert_eq!(renderer.render_sections(&sections), ["First 1 later"]);
        let note = &renderer.page_footnotes()[0];
        assert_eq!(note.body, "Café note");
        assert_eq!(note.offset, "First ".len());

        settings.format = CompileFormat::Ebook;
        let chapter = settings
            .renderer(&project, "Fixture")
            .prepare_chapter(item, &NamedFootnotes::default(), true, |_| {
                Ok(EbookAsset::default())
            })
            .unwrap();
        assert_eq!(chapter.text, "First  later");
        assert_eq!(chapter.footnotes[0].end, "First ".len());
        assert_eq!(chapter.footnotes[0].body, "Café note");
        settings.omit_footnotes = true;
        let chapter = settings
            .renderer(&project, "Fixture")
            .prepare_chapter(item, &NamedFootnotes::default(), true, |_| {
                Ok(EbookAsset::default())
            })
            .unwrap();
        assert_eq!(chapter.text, "First  later");
        assert!(chapter.footnotes.is_empty());
    }

    #[test]
    fn synopsis_only_layouts_omit_body_and_keep_epub_navigation() {
        let mut project = Project::new("Fixture");
        let item = &mut project.items[0].children[0];
        item.title = "Chapter One".into();
        item.text = "Omitted manuscript text".into();
        item.notes = Some("Omitted notes".into());
        item.synopsis = Some("Visible synopsis <$wc>".into());
        let item = &project.items[0].children[0];
        let sections = [CompileSection {
            item,
            role: CompileSectionRole::MainText,
        }];
        let path =
            std::env::temp_dir().join(format!("scribbler-synopsis-only-{}.epub", Uuid::new_v4()));
        for (layout, heading, words) in [
            (SectionLayout::Synopsis, false, 2),
            (SectionLayout::TitleAndSynopsis, true, 4),
        ] {
            let mut settings = CompileSettings {
                section_layouts: BTreeMap::from([(item.id, layout)]),
                suppress_section_subtitles: true,
                format: CompileFormat::PlainText,
                ..Default::default()
            };
            let output = settings
                .renderer(&project, "Fixture")
                .render_sections(&sections);
            let synopsis = format!("Visible synopsis {words}");
            let expected = if heading {
                format!("Chapter One\n\n{synopsis}")
            } else {
                synopsis.clone()
            };
            assert_eq!(output, [expected]);

            settings.format = CompileFormat::Ebook;
            settings
                .export_ebook(
                    &project,
                    sections.iter().map(|section| CompileSection {
                        item: section.item,
                        role: section.role,
                    }),
                    "Fixture",
                    &path,
                )
                .unwrap();
            let entry = |file| {
                let output = std::process::Command::new("/usr/bin/unzip")
                    .arg("-p")
                    .arg(&path)
                    .arg(file)
                    .output()
                    .unwrap();
                assert!(output.status.success());
                String::from_utf8(output.stdout).unwrap()
            };
            let body = entry("EPUB/chapter-1.xhtml");
            assert_eq!(body.contains("<h1>Chapter One</h1>"), heading);
            assert!(body.contains(&format!("<p>{synopsis}</p>")));
            assert!(!body.contains("Omitted"));
            let nav = entry("EPUB/contents.xhtml");
            assert!(nav.contains(r#"<a href="chapter-1.xhtml">Chapter One</a>"#));
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn epub_publication_metadata_uses_custom_identifier_and_included_description() {
        let mut project = Project::new("Fixture");
        let mut blurb = Item::new("Blurb", Kind::Text);
        blurb.text = "A <quiet> shore & sky".into();
        project.items.push(blurb);
        let item = &project.items[0].children[0];
        let settings = CompileSettings {
            format: CompileFormat::Ebook,
            book_author: "Anne; Ben".into(),
            ebook_metadata: ebook::EbookMetadata {
                contributors: "Celia; D & E".into(),
                subjects: "Sea, Sky".into(),
                description: "<$include:Blurb>".into(),
                date: "2026-12".into(),
                identifier: "urn:fiction:sea&sky".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let path = std::env::temp_dir().join(format!("scribbler-metadata-{}.epub", Uuid::new_v4()));
        settings
            .export_ebook(
                &project,
                [CompileSection {
                    item,
                    role: CompileSectionRole::MainText,
                }]
                .into_iter(),
                "Book",
                &path,
            )
            .unwrap();
        let entry = |name: &str| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(format!("EPUB/{name}"))
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap()
        };
        let package = entry("package.opf");
        let ncx = entry("navigation.ncx");
        std::fs::remove_file(path).unwrap();
        let document = roxmltree::Document::parse(&package).unwrap();
        let values = |tag| {
            document
                .descendants()
                .filter(move |node| node.has_tag_name(tag))
                .filter_map(|node| node.text())
                .collect::<Vec<_>>()
        };
        assert_eq!(values("identifier"), ["urn:fiction:sea&sky"]);
        assert_eq!(values("creator"), ["Anne", "Ben"]);
        assert_eq!(values("contributor"), ["Celia", "D & E"]);
        assert_eq!(values("subject"), ["Sea", "Sky"]);
        assert_eq!(values("date"), ["2026-12"]);
        assert_eq!(values("description"), ["A <quiet> shore & sky"]);
        let document = roxmltree::Document::parse(&ncx).unwrap();
        let uid = document
            .descendants()
            .find(|node| node.attribute("name") == Some("dtb:uid"))
            .unwrap();
        assert_eq!(uid.attribute("content"), Some("urn:fiction:sea&sky"));
    }

    #[test]
    fn epub_authored_contents_preserves_indented_links_and_reader_navigation() {
        let mut project = Project::new("Fixture");
        let opening = &mut project.items[0].children[0];
        opening.title = "Opening".into();
        let opening_id = opening.id;
        let mut contents = Item::new("Reading Guide", Kind::Text);
        contents.text = "Start & read\n\tLater > now".into();
        let contents_id = contents.id;
        let closing = Item::new("Closing", Kind::Text);
        let closing_id = closing.id;
        let mut links = RichText::default();
        assert!(links.set_link(&contents.text, 0..12, ReferenceTarget::Item(opening_id)));
        assert!(links.set_link(&contents.text, 14..25, ReferenceTarget::Item(closing_id)));
        contents.rich_text = Some(links);
        project.items[0].children.extend([contents, closing]);

        let mut settings = CompileSettings {
            format: CompileFormat::Ebook,
            remove_hyperlinks: true,
            ..Default::default()
        };
        settings.ebook_contents.title = "Reading Guide".into();
        let path =
            std::env::temp_dir().join(format!("scribbler-authored-toc-{}.epub", Uuid::new_v4()));
        let export = |ids: &[Uuid]| {
            settings.export_ebook(
                &project,
                ids.iter().map(|id| CompileSection {
                    item: project.get(*id).unwrap(),
                    role: CompileSectionRole::MainText,
                }),
                "Book",
                &path,
            )
        };
        export(&[opening_id, contents_id, closing_id]).unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(export(&[opening_id, contents_id]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let entry = |name: &str| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(format!("EPUB/{name}"))
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap()
        };
        let package = entry("package.opf");
        let package = roxmltree::Document::parse(&package).unwrap();
        assert_eq!(
            package
                .descendants()
                .filter_map(|node| node.attribute("idref"))
                .collect::<Vec<_>>(),
            ["chapter-1", "contents", "chapter-2"]
        );
        let xhtml = entry("contents.xhtml");
        let xhtml = roxmltree::Document::parse(&xhtml).unwrap();
        let authored = xhtml
            .descendants()
            .find(|node| node.attribute("id") == Some("toc"))
            .unwrap();
        assert_eq!(
            authored.first_element_child().unwrap().text(),
            Some("Reading Guide")
        );
        let authored_links = authored
            .descendants()
            .filter(|node| node.has_tag_name("a"))
            .map(|node| (node.text().unwrap(), node.attribute("href").unwrap()))
            .collect::<Vec<_>>();
        for (index, (label, target)) in authored_links.iter().enumerate() {
            let (file, id) = target.split_once('#').unwrap();
            assert_eq!(*label, ["Start & read", "Later > now"][index]);
            let member = entry(file);
            assert!(member.contains(&format!("id=\"{id}\"")));
        }
        assert_eq!(authored_links.len(), 2);
        assert_eq!(
            authored
                .descendants()
                .filter(|node| node.has_tag_name("ol"))
                .count(),
            2
        );
        let reader = xhtml
            .descendants()
            .find(|node| node.attribute("id") == Some("reader-toc"))
            .unwrap();
        assert_eq!(
            reader
                .descendants()
                .filter_map(|node| node.attribute("href"))
                .collect::<Vec<_>>(),
            ["chapter-1.xhtml", "chapter-2.xhtml"]
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn epub_a12_marker_relocates_generated_contents_between_chapters() {
        let mut project = Project::new("Fixture");
        let opening = &mut project.items[0].children[0];
        opening.title = "Opening".into();
        opening.text = "Before the contents.".into();
        let opening_id = opening.id;
        let mut marker = Item::new("Reading Guide", Kind::Text);
        marker.text = " \n<$toc>\n".into();
        let marker_id = marker.id;
        let mut closing = Item::new("Closing", Kind::Text);
        closing.text = "After the contents.".into();
        let closing_id = closing.id;
        project.items[0].children.extend([marker, closing]);

        let mut settings = CompileSettings {
            format: CompileFormat::Ebook,
            ..Default::default()
        };
        settings.ebook_contents.title = "Reading Guide".into();
        settings
            .section_layouts
            .insert(marker_id, SectionLayout::Text);
        let path = std::env::temp_dir().join(format!("scribbler-toc-{}.epub", Uuid::new_v4()));
        settings
            .export_ebook(
                &project,
                [opening_id, marker_id, closing_id]
                    .into_iter()
                    .map(|id| CompileSection {
                        item: project.get(id).unwrap(),
                        role: CompileSectionRole::MainText,
                    }),
                "Book",
                &path,
            )
            .unwrap();
        let entry = |name: &str| {
            let result = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(format!("EPUB/{name}"))
                .output()
                .unwrap();
            assert!(result.status.success());
            String::from_utf8(result.stdout).unwrap()
        };
        let package = entry("package.opf");
        let opf = roxmltree::Document::parse(&package).unwrap();
        assert_eq!(
            opf.descendants()
                .filter_map(|node| node.attribute("idref"))
                .collect::<Vec<_>>(),
            ["chapter-1", "contents", "chapter-2"]
        );
        let contents = entry("contents.xhtml");
        let html = roxmltree::Document::parse(&contents).unwrap();
        let toc = html
            .descendants()
            .find(|node| node.attribute("id") == Some("toc"))
            .unwrap();
        assert_eq!(
            toc.descendants()
                .filter_map(|node| node.attribute("href"))
                .collect::<Vec<_>>(),
            ["chapter-1.xhtml", "chapter-2.xhtml"]
        );
        assert!(contents.contains("Reading Guide"));
        assert!(entry("chapter-1.xhtml").contains("Before the contents."));
        assert!(entry("chapter-2.xhtml").contains("After the contents."));
        assert!(!package.contains("chapter-3.xhtml"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn epub_endnotes_link_both_ways_and_count_without_changing_the_output() {
        let mut project = Project::new("Fixture");
        let front = Item::new("Front", Kind::Text);
        project.items.push(front);
        let front = project.items.last_mut().unwrap();
        front.text = "Total <$wc>".into();
        let front_id = front.id;
        let draft = &mut project.items[0];
        let mut second = Item::new("Child", Kind::Text);
        second.text = "Second line".into();
        let mut rich = RichText::default();
        rich.add_annotation(
            &second.text,
            0..6,
            AnnotationKind::Footnote,
            "Three more words",
        )
        .unwrap();
        second.rich_text = Some(rich);
        let second_id = second.id;
        draft.children.push(second);
        let first = &mut draft.children[0];
        let first_id = first.id;
        first.title = "Parent".into();
        first.text = "Old first text".into();
        let mut rich = RichText::default();
        rich.add_annotation(&first.text, 4..9, AnnotationKind::Footnote, "Two & three")
            .unwrap();
        assert!(rich.set_link(
            &first.text,
            4..14,
            ReferenceTarget::External("https://example.test".into())
        ));
        first.rich_text = Some(rich);

        let mut settings = CompileSettings {
            format: CompileFormat::Ebook,
            replacements: vec![Replacement {
                find: "Old".into(),
                replace: "Élan".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        settings
            .section_layouts
            .insert(first_id, SectionLayout::TitleAndText);
        settings
            .section_layouts
            .insert(second_id, SectionLayout::Text);
        settings
            .ebook_separators
            .layouts
            .entry(SectionLayout::Text)
            .or_default()
            .before = Some(EbookSeparator::SingleReturn);
        let path = std::env::temp_dir().join(format!("scribbler-notes-{}.epub", Uuid::new_v4()));
        let entry = |name: &str| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(format!("EPUB/{name}"))
                .output()
                .unwrap();
            output
                .status
                .success()
                .then(|| String::from_utf8(output.stdout).unwrap())
        };
        for (strip_links, count_notes, omit_notes, total) in [
            (false, true, false, 11),
            (true, false, false, 6),
            (true, true, true, 6),
        ] {
            settings.remove_hyperlinks = strip_links;
            settings.omit_footnotes = omit_notes;
            settings.statistics_options.footnotes = count_notes;
            settings
                .export_ebook(
                    &project,
                    [front_id, first_id, second_id]
                        .into_iter()
                        .map(|id| CompileSection {
                            item: project.get(id).unwrap(),
                            role: if id == front_id {
                                CompileSectionRole::FrontMatter
                            } else {
                                CompileSectionRole::MainText
                            },
                        }),
                    "Book",
                    &path,
                )
                .unwrap();
            assert!(
                entry("chapter-1.xhtml")
                    .unwrap()
                    .contains(&format!("Total {total}"))
            );
            let source = entry("chapter-2.xhtml").unwrap();
            assert!(source.contains("Élan"));
            assert_eq!(source.contains("https://example.test"), !strip_links);
            assert_eq!(source.contains("notes.xhtml#note-1"), !omit_notes);
            let package = entry("package.opf").unwrap();
            assert_eq!(package.contains("notes.xhtml"), !omit_notes);
            assert_eq!(
                entry("contents.xhtml").unwrap().contains("notes.xhtml"),
                !omit_notes
            );
            assert_eq!(
                entry("navigation.ncx").unwrap().contains("notes.xhtml"),
                !omit_notes
            );
            assert_eq!(entry("notes.xhtml").is_some(), !omit_notes);
            if !omit_notes {
                let notes = entry("notes.xhtml").unwrap();
                let book = roxmltree::Document::parse(&source).unwrap();
                let endnotes = roxmltree::Document::parse(&notes).unwrap();
                for number in [1, 2] {
                    let reference = format!("note-ref-{number}");
                    let note_id = format!("note-{number}");
                    let anchor = book
                        .descendants()
                        .find(|node| node.attribute("id") == Some(&reference))
                        .unwrap();
                    assert_eq!(
                        anchor.attribute("href"),
                        Some(format!("notes.xhtml#{note_id}").as_str())
                    );
                    assert!(
                        !anchor
                            .ancestors()
                            .skip(1)
                            .any(|node| node.has_tag_name("a"))
                    );
                    let note = endnotes
                        .descendants()
                        .find(|node| node.attribute("id") == Some(&note_id))
                        .unwrap();
                    assert!(note.descendants().any(|node| node.attribute("href")
                        == Some(format!("chapter-2.xhtml#{reference}").as_str())));
                }
                assert!(source.contains("Second"));
                assert!(notes.contains("Two &amp; three"));
                assert!(notes.contains("Three more words"));
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn epub_nested_and_flat_navigation_preserve_reading_order() {
        let mut project = Project::new("Fixture");
        let parent = &mut project.items[0].children[0];
        parent.title = "Parent".into();
        let parent_id = parent.id;
        let mut skipped = Item::new("Excluded", Kind::Text);
        let child = Item::new("Child", Kind::Text);
        let child_id = child.id;
        skipped.children.push(child);
        parent.children.push(skipped);
        let peer = Item::new("Peer", Kind::Text);
        let peer_id = peer.id;
        project.items[0].children.push(peer);
        let mut settings = CompileSettings {
            format: CompileFormat::Ebook,
            ..Default::default()
        };
        settings.ebook_contents.bold_entries = true;
        let path = std::env::temp_dir().join(format!("scribbler-nested-{}.epub", Uuid::new_v4()));
        let entry = |name: &str| {
            let result = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(format!("EPUB/{name}"))
                .output()
                .unwrap();
            assert!(result.status.success());
            String::from_utf8(result.stdout).unwrap()
        };
        let mut original_package = None;
        for flat in [false, true] {
            settings.ebook_contents.flat = flat;
            settings
                .export_ebook(
                    &project,
                    [parent_id, child_id, peer_id]
                        .into_iter()
                        .map(|id| CompileSection {
                            item: project.get(id).unwrap(),
                            role: CompileSectionRole::MainText,
                        }),
                    "Book",
                    &path,
                )
                .unwrap();
            let html = entry("contents.xhtml");
            let document = roxmltree::Document::parse(&html).unwrap();
            let link = document
                .descendants()
                .find(|node| node.attribute("href") == Some("chapter-2.xhtml"))
                .unwrap();
            assert_eq!(link.text(), Some("Child"));
            assert_eq!(
                link.ancestors()
                    .filter(|node| node.has_tag_name("li"))
                    .count(),
                if flat { 1 } else { 2 }
            );
            assert_eq!(link.attribute("class"), None);
            let ncx = entry("navigation.ncx");
            let document = roxmltree::Document::parse(&ncx).unwrap();
            let point = document
                .descendants()
                .find(|node| node.attribute("id") == Some("chapter-2"))
                .unwrap();
            assert_eq!(
                point.parent_element().unwrap().attribute("id"),
                if flat { None } else { Some("chapter-1") }
            );
            let package = entry("package.opf");
            let document = roxmltree::Document::parse(&package).unwrap();
            let reading_order = document
                .descendants()
                .filter_map(|node| node.attribute("idref"))
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>();
            assert_eq!(
                reading_order,
                ["contents", "chapter-1", "chapter-2", "chapter-3"]
            );
            if let Some(previous) = &original_package {
                assert_eq!(&reading_order, previous);
            }
            original_package = Some(reading_order);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn epub_a08_grouped_sections_keep_item_anchors_and_formal_navigation() {
        let mut project = Project::new("Fixture");
        let mut target = Item::new("Interior item", Kind::Text);
        target.text = "Second body".into();
        let mut final_item = Item::new("Next chapter", Kind::Text);
        final_item.text = "Back to second | <$htmlref>".into();
        let first = &mut project.items[0].children[0];
        first.title = "Opening chapter".into();
        first.text = "Forward to second".into();
        first.rich_text = Some(linked_text(first, &["Forward to second"], target.id));
        final_item.rich_text = Some(linked_text(
            &final_item,
            &["Back to second", "<$htmlref>"],
            target.id,
        ));
        let target_id = target.id;
        let final_id = final_item.id;
        project.items[0].children.extend([target, final_item]);

        let mut settings = CompileSettings {
            format: CompileFormat::Ebook,
            convert_ebook_links: true,
            section_layouts: BTreeMap::from([(final_id, SectionLayout::Text)]),
            ebook_separators: EbookSeparatorSettings {
                default: EbookSeparator::EmptyLine,
                layouts: BTreeMap::from([
                    (
                        SectionLayout::TitleAndText,
                        LayoutSeparators {
                            before: Some(EbookSeparator::Custom("Never leading".into())),
                            between: Some(EbookSeparator::Custom("Scene & break".into())),
                            after: None,
                        },
                    ),
                    (
                        SectionLayout::Text,
                        LayoutSeparators {
                            before: Some(EbookSeparator::SectionBreak),
                            ..Default::default()
                        },
                    ),
                ]),
            },
            ..Default::default()
        };
        settings.save_new_format("Grouped EPUB").unwrap();
        settings.ebook_separators = Default::default();
        assert!(settings.apply_saved_format("Grouped EPUB"));

        let path =
            std::env::temp_dir().join(format!("scribbler-epub-groups-{}.epub", Uuid::new_v4()));
        let read = |entry| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(entry)
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap()
        };
        let export = |settings: &CompileSettings| {
            settings
                .export_ebook(
                    &project,
                    project.items[0].children.iter().map(|item| CompileSection {
                        item,
                        role: CompileSectionRole::MainText,
                    }),
                    "Fixture",
                    &path,
                )
                .unwrap();
        };
        export(&settings);
        let reference = ebook::item_reference(0, target_id);
        let first = read("EPUB/chapter-1.xhtml");
        let second = read("EPUB/chapter-2.xhtml");
        assert!(!first.contains("Never leading"));
        assert!(first.contains(&format!(r#"<a href="{reference}">Forward to second</a>"#)));
        assert!(first.contains("<p>Scene &amp; break</p>"));
        assert!(first.contains(&format!(r#"id="item-{target_id}""#)));
        assert!(first.contains("Second body"));
        assert!(second.contains(&format!(r#"<a href="{reference}">Back to second</a>"#)));
        assert!(second.contains(&format!(" | {reference}")));
        let contents = read("EPUB/contents.xhtml");
        let ncx = read("EPUB/navigation.ncx");
        for navigation in [&contents, &ncx] {
            assert!(navigation.contains("Opening chapter"));
            assert!(navigation.contains("Next chapter"));
            assert!(!navigation.contains("Interior item"));
            assert!(!navigation.contains("chapter-3.xhtml"));
        }

        settings.convert_ebook_links = false;
        export(&settings);
        assert_eq!(read("EPUB/contents.xhtml"), contents);
        let first = read("EPUB/chapter-1.xhtml");
        assert!(!first.contains("<a href="));
        assert!(first.contains("Forward to second"));

        settings
            .ebook_separators
            .layouts
            .get_mut(&SectionLayout::TitleAndText)
            .unwrap()
            .after = Some(EbookSeparator::SingleReturn);
        export(&settings);
        let first = read("EPUB/chapter-1.xhtml");
        assert!(first.contains("Next chapter") || first.contains("Back to second"));
        assert!(!first.contains("Scene &amp; break"));
        assert!(!read("EPUB/contents.xhtml").contains("chapter-2.xhtml"));
        std::fs::remove_file(path).unwrap();
    }

    fn linked_text(item: &Item, labels: &[&str], target: Uuid) -> RichText {
        let mut rich = RichText::default();
        for label in labels {
            let start = item.text.find(label).unwrap();
            assert!(rich.set_link(
                &item.text,
                start..start + label.len(),
                ReferenceTarget::Item(target),
            ));
        }
        rich
    }

    #[test]
    fn epub_equations_switch_between_mathml_and_raster_in_reading_order() {
        use crate::rich_text::{Equation, ImageSource};

        let mut project = Project::new("Equations");
        let item = &mut project.items[0].children[0];
        item.text = "α suffix\n\nLast\nFallback end".into();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let raster = ImageSource::Embedded(STANDARD.encode(png.get_ref()).into());
        let rich = item.rich_text.get_or_insert_with(Default::default);
        for (anchor, source, markup, display) in [
            (
                " suffix",
                "x",
                "<m:math xmlns:m=\"http://www.w3.org/1998/Math/MathML\"><m:mi>x</m:mi></m:math>",
                false,
            ),
            ("\nLast", "y", "<math><mi>y</mi></math>", true),
            (" end", "z", "<math><mi>invalid</math>", false),
        ] {
            let anchor = item.text.find(anchor).unwrap();
            assert!(
                rich.insert_equation(
                    &mut item.text,
                    anchor,
                    raster.clone(),
                    Equation {
                        source: source.into(),
                        mathml: Some(markup.into()),
                        display,
                    }
                )
                .is_some()
            );
        }
        let item = &project.items[0].children[0];
        let original = item.rich_text.clone();
        let path = std::env::temp_dir().join(format!("scribbler-equations-{}.epub", Uuid::new_v4()));
        let read = |member| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .args(["-p"])
                .arg(&path)
                .arg(member)
                .output()
                .unwrap();
            assert!(output.status.success());
            output.stdout
        };
        let mut settings = CompileSettings {
            format: CompileFormat::Ebook,
            ebook_mathml: true,
            ..Default::default()
        };
        settings.save_new_format("MathML").unwrap();
        settings.ebook_mathml = false;
        assert!(settings.apply_saved_format("MathML"));
        assert!(settings.ebook_mathml);
        let export = |settings: &CompileSettings| {
            settings
                .export_ebook(
                    &project,
                    [CompileSection {
                        item,
                        role: CompileSectionRole::MainText,
                    }]
                    .into_iter(),
                    "Equations",
                    &path,
                )
                .unwrap();
            String::from_utf8(read("EPUB/chapter-1.xhtml")).unwrap()
        };
        let book = export(&settings);
        assert!(book.contains(r#"α<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline"><mi>x</mi></math> suffix"#));
        assert!(book.contains(r#"<p><math xmlns="http://www.w3.org/1998/Math/MathML" display="block"><mi>y</mi></math></p>"#));
        assert!(book.contains(r#"Fallback<img src="image-1-3.png" alt="Equation"/> end"#));
        assert!(
            String::from_utf8(read("EPUB/package.opf"))
                .unwrap()
                .contains(r#"properties="mathml""#)
        );
        assert_eq!(read("EPUB/image-1-3.png"), *png.get_ref());
        settings.ebook_mathml = false;
        let book = export(&settings);
        assert!(book.contains(r#"α<img src="image-1-1.png" alt="Equation"/> suffix"#));
        assert!(book.contains(r#"<p><img src="image-1-2.png" alt="Equation"/></p>"#));
        assert!(!book.contains("<math"));
        assert!(
            !String::from_utf8(read("EPUB/package.opf"))
                .unwrap()
                .contains(r#"properties="mathml""#)
        );
        assert_eq!(item.rich_text, original);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn epub_cover_and_contents_settings_preserve_reader_navigation() {
        let mut project = Project::new("Fixture");
        let manuscript = project.items[0].children[0].id;
        let mut front = Item::new("Cover assets", Kind::Folder);
        let mut image = Item::new("Cover artwork", Kind::Text);
        let mut png = io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        image.attachments.push(Attachment {
            name: "Cover.PNG".into(),
            data_base64: STANDARD.encode(png.get_ref()),
        });
        let image_id = image.id;
        front.children.push(image);
        let front_id = front.id;
        project.items.push(front);
        let item = project.get(manuscript).unwrap();
        let mut settings = CompileSettings {
            format: CompileFormat::Ebook,
            front: Some(front_id),
            ebook_cover: EbookCoverSource::Item(image_id),
            ebook_cover_page: true,
            ebook_cover_title: "Art & Title".into(),
            ..Default::default()
        };
        settings.ebook_contents.title = "Reading & notes".into();
        settings.ebook_contents.visible = false;
        let path = std::env::temp_dir().join(format!("scribbler-cover-{}.epub", Uuid::new_v4()));
        let export = |settings: &CompileSettings| {
            settings.export_ebook(
                &project,
                [CompileSection {
                    item,
                    role: CompileSectionRole::MainText,
                }]
                .into_iter(),
                "Book",
                &path,
            )
        };
        let archive_entry = |name: &str| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(format!("EPUB/{name}"))
                .output()
                .unwrap();
            output.status.success().then_some(output.stdout)
        };
        let entry = |name: &str| String::from_utf8(archive_entry(name).unwrap()).unwrap();
        export(&settings).unwrap();
        let package = entry("package.opf");
        assert!(package.contains(r#"properties="cover-image""#));
        assert!(package.contains(r#"<meta name="cover" content="cover-image"/>"#));
        assert!(package.contains(
            r#"<spine toc="ncx">
    <itemref idref="cover"/>"#
        ));
        assert!(!package.contains(r#"itemref idref="contents""#));
        assert_eq!(archive_entry("cover.png").unwrap(), *png.get_ref());
        assert!(entry("cover.xhtml").contains("Art &amp; Title"));
        let nav = entry("contents.xhtml");
        assert!(nav.contains("Reading &amp; notes") && nav.contains("chapter-1.xhtml"));
        assert!(nav.contains(r#"epub:type="cover""#));
        let ncx = entry("navigation.ncx");
        assert!(ncx.contains("Art &amp; Title"));
        assert!(!ncx.contains("contents.xhtml#toc"));

        settings.ebook_cover = EbookCoverSource::FrontMatter;
        settings.ebook_cover_page = false;
        settings.ebook_contents.visible = true;
        settings.ebook_contents.centered = true;
        settings.ebook_contents.bold_entries = true;
        settings.ebook_contents.omit_landmarks = true;
        export(&settings).unwrap();
        let package = entry("package.opf");
        assert!(package.contains(r#"properties="cover-image""#));
        assert!(package.contains(r#"itemref idref="contents""#));
        assert!(archive_entry("cover.xhtml").is_none());
        let nav = entry("contents.xhtml");
        assert!(nav.contains("text-align: center") && nav.contains("font-weight: bold"));
        assert!(!nav.contains(r#"epub:type="landmarks""#));
        assert!(entry("navigation.ncx").contains("Reading &amp; notes"));

        settings.ebook_cover = EbookCoverSource::Item(Uuid::new_v4());
        assert!(export(&settings).is_err());
        assert!(archive_entry("cover.png").is_some());
        settings.ebook_cover = EbookCoverSource::None;
        export(&settings).unwrap();
        assert!(!entry("package.opf").contains("cover-image"));
        assert!(archive_entry("cover.png").is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn epub_document_references_and_hyperlink_removal_preserve_navigation() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};

        let mut project = Project::new("Fixture");
        let mut target = Item::new("Target", Kind::Text);
        target.text = "Included & body".into();
        let target_id = target.id;
        project.items[0].children.push(target);
        let mut omitted = Item::new("Omitted", Kind::Text);
        omitted.included = false;
        let omitted_id = omitted.id;
        project.items[0].children.push(omitted);
        let source = &mut project.items[0].children[0];
        source.text =
            "α <$projecttitle> Linked & 😀\r\nsecond | Web | <$htmlref> | <$include> | Omitted"
                .into();
        source.notes = Some("Opening notes".into());

        let mut png = io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut rich = RichText::default();
        let image_offset = source.text.find("😀").unwrap();
        rich.insert_image(
            &mut source.text,
            image_offset,
            "Figure".into(),
            ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
        )
        .unwrap();
        let url = "https://example.test/?a=1&b=2";
        let start = source.text.find("Linked").unwrap();
        let end = source.text.find("second").unwrap() + "second".len();
        assert!(rich.set_link(&source.text, start..end, ReferenceTarget::Item(target_id)));
        for (label, destination) in [
            ("Web", ReferenceTarget::External(url.into())),
            ("<$htmlref>", ReferenceTarget::Item(target_id)),
            ("<$include>", ReferenceTarget::Item(target_id)),
            ("Omitted", ReferenceTarget::Item(omitted_id)),
        ] {
            let start = source.text.find(label).unwrap();
            assert!(rich.set_link(&source.text, start..start + label.len(), destination));
        }
        source.rich_text = Some(rich);
        let source = &project.items[0].children[0];
        let target = &project.items[0].children[1];
        let reference = ebook::item_reference(1, target_id);
        let path =
            std::env::temp_dir().join(format!("scribbler-epub-links-{}.epub", Uuid::new_v4()));
        let chapter_xhtml = |file| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .args(["-p"])
                .arg(&path)
                .arg(file)
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap()
        };

        let mut settings = CompileSettings {
            format: CompileFormat::Ebook,
            replacements: vec![Replacement {
                find: "α".into(),
                replace: "Expanded 😀".into(),
                ..Replacement::default()
            }],
            convert_ebook_links: true,
            section_layouts: BTreeMap::from([(source.id, SectionLayout::TextAndNotes)]),
            ..CompileSettings::default()
        };
        settings.save_new_format("Linked EPUB").unwrap();
        settings.convert_ebook_links = false;
        assert!(settings.apply_saved_format("Linked EPUB"));
        for (convert, remove) in [(true, false), (false, false), (true, true)] {
            settings.convert_ebook_links = convert;
            settings.remove_hyperlinks = remove;
            settings
                .export_ebook(
                    &project,
                    [source, target].into_iter().map(|item| CompileSection {
                        item,
                        role: CompileSectionRole::MainText,
                    }),
                    "Fixture",
                    &path,
                )
                .unwrap();

            let content = chapter_xhtml("EPUB/contents.xhtml");
            assert!(content.contains(r#"href="chapter-1.xhtml""#));
            assert!(content.contains(r#"href="chapter-2.xhtml""#));
            let source_xml = chapter_xhtml("EPUB/chapter-1.xhtml");
            let target_xml = chapter_xhtml("EPUB/chapter-2.xhtml");
            assert!(target_xml.contains(&format!(r#"id="item-{target_id}""#)));
            assert!(source_xml.contains("Opening notes"));
            assert!(source_xml.contains(r#"alt="Figure""#));
            assert!(source_xml.contains("Expanded 😀 Fixture"));
            assert!(
                source_xml.contains(&format!(" | {reference} | Included &amp; body | Omitted"))
            );
            assert!(!source_xml.contains("chapter-3.xhtml"));
            for label in ["Linked &amp; ", "😀", "second"] {
                assert_eq!(
                    source_xml.contains(&format!(r#"<a href="{reference}">{label}</a>"#)),
                    convert && !remove,
                );
            }
            assert_eq!(
                source_xml.contains(r#"<a href="https://example.test/?a=1&amp;b=2">Web</a>"#),
                !remove,
            );
            if remove {
                assert!(!source_xml.contains("<a "));
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn linked_compile_placeholders_use_omitted_target_after_image_and_unicode_replacement() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};

        let mut png = io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut project = Project::new("Fixture");
        let mut target = Item::new("Target & Title", Kind::Text);
        target.text = "Outside & body".into();
        target.included = false;
        let target_id = target.id;
        project.items[1].children.push(target);
        let source = &mut project.items[0].children[0];
        source.title = "Source Title".into();
        source.text = r"<$title> | α <$include> | <$title> | <$title> | \<$title>".into();
        let mut rich = RichText::default();
        rich.insert_image(
            &mut source.text,
            "<$title> | ".len(),
            "Figure".into(),
            ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
        )
        .unwrap();
        let titles: Vec<_> = source.text.match_indices("<$title>").collect();
        let include = source.text.find("<$include>").unwrap();
        for range in [
            0.."<$title>".len(),
            include..include + "<$include>".len(),
            titles[2].0 + 1..titles[2].0 + titles[2].1.len(),
            titles[3].0..titles[3].0 + titles[3].1.len(),
        ] {
            assert!(rich.set_link(&source.text, range, ReferenceTarget::Item(target_id)));
        }
        source.rich_text = Some(rich);

        let source = &project.items[0].children[0];
        let original = source.text.clone();
        let settings = CompileSettings {
            replacements: vec![Replacement {
                find: "α".into(),
                replace: "Longer 😀".into(),
                ..Replacement::default()
            }],
            ..CompileSettings::default()
        };
        let mut renderer = settings.renderer(&project, "Fixture");
        assert_eq!(
            renderer.render_sections(&[CompileSection {
                item: source,
                role: CompileSectionRole::MainText
            }]),
            [
                "Target & Title | \n\nLonger 😀 Outside & body | Source Title | Source Title | <$title>"
            ]
        );
        let epub = CompileSettings {
            format: CompileFormat::Ebook,
            ..settings
        };
        let path = std::env::temp_dir().join(format!("scribbler-linked-{}.epub", Uuid::new_v4()));
        epub.export_ebook(
            &project,
            std::iter::once(CompileSection {
                item: source,
                role: CompileSectionRole::MainText,
            }),
            "Fixture",
            &path,
        )
        .unwrap();
        let chapter = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&path)
            .arg("EPUB/chapter-1.xhtml")
            .output()
            .unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(chapter.status.success());
        let chapter = String::from_utf8(chapter.stdout).unwrap();
        let linked_title = chapter.find("Target &amp; Title").unwrap();
        let picture = chapter.find(r#"alt="Figure""#).unwrap();
        let rest = chapter
            .find("Longer 😀 Outside &amp; body | Source Title | Source Title | &lt;$title&gt;")
            .unwrap();
        assert!(linked_title < picture && picture < rest);
        assert_eq!(source.text, original);
    }
}
