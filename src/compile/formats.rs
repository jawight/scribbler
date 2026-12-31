use super::{
    CompileFormat, CompilePreset, CompileSettings, EbookSeparatorSettings, LatexSettings,
    MarkdownSettings, PandocDocBookSettings, PandocEpubDesign, PlainTextNotes, Replacement,
    RtfdEndnotes, SectionLayout, SectionSeparators, StatisticsOptions, TableOptions, TextColumns,
};
use crate::print::PageLayout;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct SavedFormat {
    format: CompileFormat,
    preset: CompilePreset,
    #[serde(default, skip_serializing_if = "TableOptions::is_default")]
    table_options: TableOptions,
    #[serde(default, skip_serializing_if = "TextColumns::is_default")]
    text_columns: TextColumns,
    #[serde(default)]
    page_layout: PageLayout,
    #[serde(default)]
    use_project_page_setup: bool,
    #[serde(default, skip_serializing_if = "super::use_format_paper_size")]
    use_default_paper_size: bool,
    #[serde(default)]
    statistics_options: StatisticsOptions,
    #[serde(default)]
    pub(super) notes_after_text: bool,
    #[serde(default)]
    pub(super) suppress_section_subtitles: bool,
    #[serde(default)]
    convert_ebook_links: bool,
    #[serde(default)]
    ebook_mathml: bool,
    #[serde(default)]
    remove_hyperlinks: bool,
    #[serde(
        default,
        alias = "rtf_bookmark_exclusions",
        skip_serializing_if = "BTreeSet::is_empty"
    )]
    word_bookmark_exclusions: BTreeSet<SectionLayout>,
    #[serde(default)]
    ebook_separators: EbookSeparatorSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    section_separators: Option<SectionSeparators>,
    #[serde(default)]
    plain_text_notes: PlainTextNotes,
    #[serde(default, skip_serializing_if = "RtfdEndnotes::is_default")]
    rtfd_endnotes: RtfdEndnotes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inline_annotation_markers: Option<[String; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    comment_template: Option<String>,
    #[serde(default)]
    markdown: MarkdownSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pandoc_word_toc_depth: Option<u8>,
    #[serde(default, skip_serializing_if = "PandocDocBookSettings::is_default")]
    pandoc_docbook: PandocDocBookSettings,
    #[serde(default, skip_serializing_if = "PandocEpubDesign::is_default")]
    pandoc_epub_design: PandocEpubDesign,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    multimarkdown_compatibility: bool,
    #[serde(default, skip_serializing_if = "LatexSettings::is_default")]
    latex: LatexSettings,
    section_layouts: BTreeMap<Uuid, SectionLayout>,
    replacements: Vec<Replacement>,
}

impl CompileSettings {
    pub fn epub2_eligible(&self) -> bool {
        self.project_formats
            .iter()
            .chain(&self.shared_formats)
            .any(|format| format.supports_output(CompileFormat::Epub2))
    }

    pub fn normalize_epub2_destination(&mut self) {
        if self.format == CompileFormat::Epub2 && !self.epub2_eligible() {
            self.switch_output(CompileFormat::Ebook);
        }
    }

    pub fn legacy_mobi_eligible(&self) -> bool {
        use super::PandocEpubVersion;
        self.saved_formats.values().any(|format| {
            format.format == CompileFormat::LegacyMobi
                || (format.format == CompileFormat::PandocEpub
                    && format.pandoc_epub_design.version == PandocEpubVersion::Epub2)
        }) || self
            .project_formats
            .iter()
            .chain(&self.shared_formats)
            .any(|format| {
                format.outputs.contains(&CompileFormat::LegacyMobi)
                    || (format.outputs.contains(&CompileFormat::PandocEpub)
                        && format.design.pandoc_epub_design.version == PandocEpubVersion::Epub2)
            })
    }

    pub fn normalize_kindle_destination(&mut self) {
        if self.format == CompileFormat::LegacyMobi && !self.legacy_mobi_eligible() {
            let preset = self.preset();
            self.switch_output(CompileFormat::Kindle);
            if !self.presets.contains_key(&CompileFormat::Kindle) && self.custom_format().is_none()
            {
                self.set_preset(preset);
            }
        }
    }

    pub fn saved_format_names(&self) -> impl Iterator<Item = &str> {
        self.saved_formats.keys().map(String::as_str)
    }

    pub fn save_new_format(&mut self, name: &str) -> Result<(), &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a format name.");
        }
        let key = name.to_lowercase();
        if self
            .saved_format_names()
            .any(|saved| saved.to_lowercase() == key)
        {
            return Err("A format with this name already exists.");
        }
        self.saved_formats
            .insert(name.to_owned(), self.format_snapshot());
        Ok(())
    }

    pub fn update_saved_format(&mut self, name: &str) -> bool {
        let snapshot = self.format_snapshot();
        let Some(saved) = self.saved_formats.get_mut(name) else {
            return false;
        };
        if *saved == snapshot {
            return false;
        }
        *saved = snapshot;
        true
    }

    pub fn apply_saved_format(&mut self, name: &str) -> bool {
        let Some(saved) = self.saved_formats.get(name).cloned() else {
            return false;
        };
        self.format = saved.format;
        self.set_preset(saved.preset);
        if self.format == CompileFormat::Odt {
            self.odt_type_layouts
                .insert(saved.preset, saved.section_layouts.clone());
        } else {
            self.section_type_layouts = saved.section_layouts.clone();
            self.preset_layouts.remove(&saved.preset);
        }
        self.apply_design(saved);
        true
    }

    pub(super) fn apply_design(&mut self, saved: SavedFormat) {
        self.table_options = saved.table_options;
        self.text_columns = saved.text_columns;
        self.page_layout = saved.page_layout;
        self.use_project_page_setup = saved.use_project_page_setup;
        self.use_default_paper_size = saved.use_default_paper_size;
        self.statistics_options = saved.statistics_options;
        self.notes_after_text = saved.notes_after_text;
        self.suppress_section_subtitles = saved.suppress_section_subtitles;
        self.replacements = saved.replacements;
        self.convert_ebook_links = saved.convert_ebook_links;
        self.ebook_mathml = saved.ebook_mathml;
        self.remove_hyperlinks = saved.remove_hyperlinks;
        self.word_bookmark_exclusions = saved.word_bookmark_exclusions;
        self.ebook_separators = saved.ebook_separators;
        self.section_separators = saved.section_separators;
        self.plain_text_notes = saved.plain_text_notes;
        self.rtfd_endnotes = saved.rtfd_endnotes;
        self.inline_annotation_markers = saved.inline_annotation_markers;
        self.comment_template = saved.comment_template;
        self.markdown = saved.markdown;
        self.latex = saved.latex;
        self.pandoc_word_toc_depth = saved.pandoc_word_toc_depth;
        self.pandoc_docbook = saved.pandoc_docbook;
        self.pandoc_epub_design = saved.pandoc_epub_design;
        self.multimarkdown_compatibility = saved.multimarkdown_compatibility;
    }

    pub(super) fn format_snapshot(&self) -> SavedFormat {
        SavedFormat {
            format: self.format,
            preset: self.preset(),
            table_options: self.table_options,
            text_columns: self.text_columns,
            page_layout: self.page_layout.clone(),
            use_project_page_setup: self.use_project_page_setup,
            use_default_paper_size: self.use_default_paper_size,
            statistics_options: self.statistics_options,
            notes_after_text: self.notes_after_text,
            suppress_section_subtitles: self.suppress_section_subtitles,
            section_layouts: self.active_layouts().cloned().unwrap_or_default(),
            convert_ebook_links: self.convert_ebook_links,
            ebook_mathml: self.ebook_mathml,
            remove_hyperlinks: self.remove_hyperlinks,
            word_bookmark_exclusions: self.word_bookmark_exclusions.clone(),
            replacements: self.replacements.clone(),
            ebook_separators: self.ebook_separators.clone(),
            section_separators: self.section_separators.clone(),
            plain_text_notes: self.plain_text_notes.clone(),
            rtfd_endnotes: self.rtfd_endnotes,
            inline_annotation_markers: self.inline_annotation_markers.clone(),
            comment_template: self.comment_template.clone(),
            markdown: self.markdown.clone(),
            latex: self.latex.clone(),
            pandoc_word_toc_depth: self.pandoc_word_toc_depth,
            pandoc_docbook: self.pandoc_docbook,
            pandoc_epub_design: self.pandoc_epub_design.clone(),
            multimarkdown_compatibility: self.multimarkdown_compatibility,
        }
    }
}
