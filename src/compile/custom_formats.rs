use super::{
    CompileFormat, CompilePreset, CompileSettings, LegacyCompileOptions, SectionSeparatorSet,
};
use crate::rich_text::{CharacterFormat, FontFormat, ParagraphFormat, TextColor};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io, path::Path};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomFormatScope {
    Project,
    Shared,
}

impl CustomFormatScope {
    pub fn name(self) -> &'static str {
        match self {
            Self::Project => "Project Formats",
            Self::Shared => "My Formats",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomFormatKey {
    pub scope: CustomFormatScope,
    pub id: Uuid,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadingCase {
    Uppercase,
    Lowercase,
    SmallCaps,
    #[default]
    #[serde(other)]
    Normal,
}

impl HeadingCase {
    pub const ALL: [Self; 4] = [
        Self::Normal,
        Self::Uppercase,
        Self::Lowercase,
        Self::SmallCaps,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Uppercase => "Uppercase",
            Self::Lowercase => "Lowercase",
            Self::SmallCaps => "Small Caps",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct LayoutFormattingSample {
    pub font: Option<FontFormat>,
    pub bold: bool,
    pub italic: bool,
    pub foreground: Option<TextColor>,
    pub paragraph: ParagraphFormat,
}

impl LayoutFormattingSample {
    pub(super) fn character_format(&self) -> CharacterFormat {
        CharacterFormat {
            bold: self.bold,
            italic: self.italic,
            foreground: self.foreground,
            ..CharacterFormat::default()
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomSectionLayout {
    pub id: Uuid,
    pub name: String,
    pub include_title: bool,
    #[serde(default)]
    pub run_in_heading: bool,
    #[serde(default)]
    pub opening_word_count: u8,
    #[serde(default)]
    pub opening_words_small_caps: bool,
    #[serde(default)]
    pub opening_words_without_break: bool,
    pub include_metadata: bool,
    pub include_synopsis: bool,
    pub include_notes: bool,
    pub include_text: bool,
    pub title_prefix: String,
    pub title_suffix: String,
    #[serde(default)]
    pub title_case: HeadingCase,
    #[serde(default)]
    pub title_prefix_case: HeadingCase,
    #[serde(default)]
    pub title_suffix_case: HeadingCase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separators: Option<SectionSeparatorSet>,
    #[serde(default)]
    pub override_text_and_notes: bool,
    #[serde(default, skip_serializing_if = "LayoutFormattingSample::is_default")]
    pub main_text_sample: LayoutFormattingSample,
    #[serde(default, skip_serializing_if = "LayoutFormattingSample::is_default")]
    pub notes_sample: LayoutFormattingSample,
}

impl CustomSectionLayout {
    pub const MAX_OPENING_WORD_COUNT: u8 = 10;

    pub fn parse_opening_word_count(value: &str) -> Option<u8> {
        value
            .trim()
            .parse()
            .ok()
            .filter(|count| *count <= Self::MAX_OPENING_WORD_COUNT)
    }

    pub(super) fn has_visible_title_affixes(&self) -> bool {
        !self.title_prefix.trim().is_empty() || !self.title_suffix.trim().is_empty()
    }

    pub(super) fn has_heading_case_override(&self, title: &str) -> bool {
        [
            (self.include_title && !title.is_empty(), self.title_case),
            (!self.title_prefix.is_empty(), self.title_prefix_case),
            (!self.title_suffix.is_empty(), self.title_suffix_case),
        ]
        .into_iter()
        .any(|(included, choice)| included && choice != HeadingCase::Normal)
    }

    pub fn new(name: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            include_title: false,
            run_in_heading: false,
            opening_word_count: 0,
            opening_words_small_caps: false,
            opening_words_without_break: false,
            include_metadata: false,
            include_synopsis: false,
            include_notes: false,
            include_text: true,
            title_prefix: String::new(),
            title_suffix: String::new(),
            title_case: HeadingCase::Normal,
            title_prefix_case: HeadingCase::Normal,
            title_suffix_case: HeadingCase::Normal,
            separators: None,
            override_text_and_notes: false,
            main_text_sample: LayoutFormattingSample::default(),
            notes_sample: LayoutFormattingSample::default(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomFormat {
    pub id: Uuid,
    pub name: String,
    pub outputs: BTreeSet<CompileFormat>,
    pub design: CompileSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_options: Option<LegacyCompileOptions>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub section_layouts: Vec<CustomSectionLayout>,
    source: CompilePreset,
}

impl CustomFormat {
    pub fn new(name: String, source: CompilePreset, settings: &CompileSettings) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            outputs: CompileFormat::ALL
                .into_iter()
                .filter(|output| {
                    !matches!(output, CompileFormat::Epub2 | CompileFormat::LegacyMobi)
                        || *output == settings.format
                })
                .collect(),
            source,
            legacy_options: None,
            section_layouts: Vec::new(),
            design: settings.design_settings(),
        }
    }

    pub fn from_preset(name: String, source: CompilePreset, settings: &CompileSettings) -> Self {
        let mut format = Self::new(name, source, settings);
        format
            .outputs
            .retain(|output| output.accepts_preset(source));
        format.design.page_layout = settings.effective_page_layout();
        format
    }

    pub fn supports_output(&self, output: CompileFormat) -> bool {
        self.outputs.contains(&output)
            || (output == CompileFormat::Epub2 && self.outputs.contains(&CompileFormat::LegacyMobi))
    }

    pub fn duplicate(&self, retain_identity: bool) -> Self {
        let mut copy = self.clone();
        if !retain_identity {
            copy.id = Uuid::new_v4();
        }
        copy.name.push_str(" Copy");
        copy
    }

    pub fn set_output_supported(&mut self, output: CompileFormat, support: bool) -> bool {
        if support {
            return self.outputs.insert(output);
        }
        self.outputs.len() > 1 && self.outputs.remove(&output)
    }

    fn validate(&self) -> io::Result<()> {
        if self.name.trim().is_empty() || self.outputs.is_empty() || self.id.is_nil() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "A format needs a name, identity, and at least one supported output.",
            ));
        }
        Ok(())
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let format: Self = serde_json::from_slice(&fs::read(path)?).map_err(io::Error::other)?;
        format.validate()?;
        Ok(format)
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        self.validate()?;
        write_json(self, path)
    }

    pub(super) fn preset(&self, output: CompileFormat) -> CompilePreset {
        if output.accepts_preset(self.source) {
            self.source
        } else {
            CompilePreset::Default
        }
    }
}

fn write_json(value: &impl Serialize, path: &Path) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    crate::writing::write_output(&bytes, path)
}

impl CompileSettings {
    fn design_settings(&self) -> Self {
        let mut design = Self::default();
        if self.format.is_ebook() {
            design.section_type_layouts = self.active_layouts().cloned().unwrap_or_default();
        }
        design.apply_design(self.format_snapshot());
        design
    }

    fn formats(&self, scope: CustomFormatScope) -> &[CustomFormat] {
        match scope {
            CustomFormatScope::Project => &self.project_formats,
            CustomFormatScope::Shared => &self.shared_formats,
        }
    }

    fn formats_mut(&mut self, scope: CustomFormatScope) -> &mut Vec<CustomFormat> {
        match scope {
            CustomFormatScope::Project => &mut self.project_formats,
            CustomFormatScope::Shared => &mut self.shared_formats,
        }
    }

    pub fn custom_formats(&self, scope: CustomFormatScope) -> impl Iterator<Item = &CustomFormat> {
        self.formats(scope).iter()
    }

    pub(super) fn selected_custom_design(&self) -> Option<&CustomFormat> {
        let key = self.custom_selections.get(&self.format)?;
        self.formats(key.scope)
            .iter()
            .find(|format| format.id == key.id && format.supports_output(self.format))
    }

    pub fn custom_section_layouts(&self) -> &[CustomSectionLayout] {
        self.selected_custom_design()
            .map_or(&[], |format| &format.section_layouts)
    }

    pub fn custom_section_layout(&self, id: Uuid) -> Option<&CustomSectionLayout> {
        self.custom_section_layouts()
            .iter()
            .find(|layout| layout.id == id)
    }

    pub fn custom_format(&self) -> Option<CustomFormatKey> {
        self.selected_custom_design()?;
        self.custom_selections.get(&self.format).copied()
    }

    pub fn active_custom_name(&self) -> Option<&str> {
        self.selected_custom_design()
            .map(|format| format.name.as_str())
    }

    pub fn select_custom_format(&mut self, key: CustomFormatKey) -> bool {
        let Some(format) = self
            .formats(key.scope)
            .iter()
            .find(|format| format.id == key.id && format.supports_output(self.format))
        else {
            return false;
        };
        let design = format.design.format_snapshot();
        let legacy = format
            .legacy_options
            .as_ref()
            .map(|options| (options.notes_after_text, options.suppress_section_subtitles));
        if self.base_design.is_none() {
            self.base_design = Some(Box::new(self.format_snapshot()));
        }
        self.custom_selections.insert(self.format, key);
        self.apply_design(design);
        if let (Some((notes, subtitles)), Some(base)) = (legacy, &self.base_design) {
            self.notes_after_text = notes.unwrap_or(base.notes_after_text);
            self.suppress_section_subtitles = subtitles.unwrap_or(base.suppress_section_subtitles);
        }
        true
    }

    pub(super) fn leave_custom_design(&mut self) {
        if let Some(base) = self.base_design.take() {
            self.apply_design(*base);
        }
    }

    pub fn normalize_custom_selection(&mut self) {
        self.leave_custom_design();
        if let Some(key) = self.custom_selections.get(&self.format).copied()
            && !self.select_custom_format(key)
        {
            self.custom_selections.remove(&self.format);
            self.presets.remove(&self.format);
        }
    }

    pub fn switch_output(&mut self, output: CompileFormat) {
        if output != self.format {
            self.format = output;
            self.normalize_custom_selection();
        }
    }

    pub fn store_custom_format(
        &mut self,
        previous: Option<CustomFormatKey>,
        scope: CustomFormatScope,
        mut format: CustomFormat,
    ) -> io::Result<CustomFormatKey> {
        format.name = format.name.trim().to_owned();
        format.validate()?;
        let key = CustomFormatKey {
            scope,
            id: format.id,
        };
        if previous != Some(key) && self.formats(scope).iter().any(|entry| entry.id == key.id) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "A format with this identity already exists in this scope.",
            ));
        }
        if let Some(previous) = previous {
            self.formats_mut(previous.scope)
                .retain(|entry| entry.id != previous.id);
            if previous != key {
                self.change_custom_key(previous, Some(key));
            }
        }
        self.formats_mut(scope).push(format);
        Ok(key)
    }

    pub fn delete_custom_format(&mut self, key: CustomFormatKey) {
        self.formats_mut(key.scope)
            .retain(|entry| entry.id != key.id);
        self.change_custom_key(key, None);
        self.normalize_custom_selection();
    }

    pub fn repair_custom_identity(&mut self, key: CustomFormatKey) -> Option<CustomFormatKey> {
        let format = self
            .formats_mut(key.scope)
            .iter_mut()
            .find(|format| format.id == key.id)?;
        format.id = Uuid::new_v4();
        let replacement = CustomFormatKey {
            id: format.id,
            ..key
        };
        self.change_custom_key(key, Some(replacement));
        Some(replacement)
    }

    fn change_custom_key(
        &mut self,
        original: CustomFormatKey,
        replacement: Option<CustomFormatKey>,
    ) {
        self.custom_key_changes.push((original, replacement));
        self.apply_custom_key_change(original, replacement);
    }

    fn apply_custom_key_change(
        &mut self,
        original: CustomFormatKey,
        replacement: Option<CustomFormatKey>,
    ) {
        self.custom_selections.retain(|output, selection| {
            if *selection != original {
                return true;
            }
            if let Some(key) = replacement {
                *selection = key;
                true
            } else {
                self.presets.remove(output);
                false
            }
        });
    }

    pub fn has_identity_conflict(&self, key: CustomFormatKey) -> bool {
        self.project_formats
            .iter()
            .any(|format| format.id == key.id)
            && self.shared_formats.iter().any(|format| format.id == key.id)
    }

    pub fn read_shared_formats(&mut self, path: &Path) -> io::Result<()> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let formats: Vec<CustomFormat> =
            serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        for format in &formats {
            format.validate()?;
        }
        self.shared_formats = formats;
        Ok(())
    }

    pub fn write_shared_formats(&self, path: &Path) -> io::Result<()> {
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        write_json(&self.shared_formats, path)
    }

    pub fn commit_format_catalog(&mut self, from: &mut Self) {
        self.project_formats.clone_from(&from.project_formats);
        self.shared_formats.clone_from(&from.shared_formats);
        for (original, replacement) in from.custom_key_changes.drain(..) {
            self.apply_custom_key_change(original, replacement);
        }
        self.normalize_custom_selection();
        self.shared_formats.clear();
    }

    pub fn settings_for_project(&self) -> Self {
        let mut project = self.clone();
        project.shared_formats.clear();
        project.custom_key_changes.clear();
        project
    }
}
