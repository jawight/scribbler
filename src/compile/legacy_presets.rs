mod attributes;

use super::{
    ColumnStart, CompilePreset, CompileSettings, CustomFormat, CustomSectionLayout, HeadingCase,
    SectionSeparator, SectionSeparatorSet, SectionSeparators, TextColumns,
};
use crate::interchange::{bounded_plist::read_dictionary, open_regular};
use base64::{Engine, engine::general_purpose::STANDARD};
use plist::{Dictionary, Value, stream::Reader};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Cursor, Read},
    path::Path,
};

const LAYOUT_FAMILIES: [(&str, &str); 3] = [
    ("SCRCompileFolderFormattingLevelsKey", "Folders"),
    ("SCRCompileTextContainerFormattingLevelsKey", "Text Groups"),
    ("SCRCompileTextFormattingLevelsKey", "Text"),
];

const MAX_PRESET_BYTES: u64 = 4 * 1024 * 1024;
const COLUMN_ENABLED: &str = "SCRCompileRTFUseColumnsKey";
const COLUMN_START: &str = "SCRCompileRTFColumnsStartLocationKey";
const COLUMN_COUNT: &str = "SCRCompileRTFNumberOfColumnsKey";
const COLUMN_GAP: &str = "SCRCompileRTFSpaceBetweenColumnsInTwipsKey";
const COLUMN_KEYS: [&str; 4] = [COLUMN_ENABLED, COLUMN_START, COLUMN_COUNT, COLUMN_GAP];

const FORMATTING_OVERRIDE: &str = "SCRCompileOverrideTextAndNotesFormatKey";
const FONT_ONLY: &str = "SCRCompileOverrideAffectsFontOnlyKey";
const NOTES_FIRST: &str = "SCRCompileNotesBeforeTextKey";
const INCLUDE_SUBTITLES: &str = "SCRCompileIncludesSubtitlesKey";
const TITLE: &str = "SCRTemplateCompileSettingsTitle";
const DEFAULT_NAME: &str = "Imported Scrivener 2 Settings";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyCompileArchive {
    Retained(String),
    Unavailable(String),
}

impl LegacyCompileArchive {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        read_bytes(path).map(|bytes| Self::Retained(STANDARD.encode(bytes)))
    }

    pub fn draft(&self) -> io::Result<CustomFormat> {
        let encoded = match self {
            Self::Retained(encoded) => encoded,
            Self::Unavailable(reason) => return Err(io::Error::other(reason.clone())),
        };
        if encoded.len() as u64 > MAX_PRESET_BYTES.div_ceil(3) * 4 {
            return Err(invalid("The Scrivener 2 preset exceeds the size limit."));
        }
        let bytes = STANDARD.decode(encoded).map_err(io::Error::other)?;
        draft(&bytes, "compile")
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct LegacyCompileOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_after_text: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppress_section_subtitles: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsupported: Vec<String>,
}

impl CustomFormat {
    pub fn read_legacy_preset(path: &Path) -> io::Result<Self> {
        if !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("plist"))
        {
            return Err(invalid(
                "Choose a Scrivener 2 preset with the .plist extension.",
            ));
        }
        let name = path
            .file_stem()
            .expect("path has a plist extension")
            .to_string_lossy();
        draft(&read_bytes(path)?, &name)
    }
}

fn read_bytes(path: &Path) -> io::Result<Vec<u8>> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(invalid("The Scrivener 2 preset must be a regular file."));
    }
    let mut bytes = Vec::new();
    open_regular(path)?
        .take(MAX_PRESET_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PRESET_BYTES {
        return Err(invalid("The Scrivener 2 preset exceeds the size limit."));
    }
    Ok(bytes)
}

fn draft(bytes: &[u8], stem: &str) -> io::Result<CustomFormat> {
    if bytes.len() as u64 > MAX_PRESET_BYTES {
        return Err(invalid("The Scrivener 2 preset exceeds the size limit."));
    }
    // Reader detects XML and binary plists. Check the header first so unrelated data
    // is not passed to its fallback ASCII parser.
    let xml = bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(bytes)
        .trim_ascii_start()
        .starts_with(b"<");
    let settings = (xml || bytes.starts_with(b"bplist00"))
        .then(|| read_dictionary(Reader::new(Cursor::new(bytes)), MAX_PRESET_BYTES))
        .flatten()
        .ok_or_else(|| invalid("Expected a valid XML or binary Scrivener 2 preset dictionary."))?;
    if !settings.is_empty()
        && !settings
            .keys()
            .any(|key| key.starts_with("SCRCompile") || key == TITLE)
    {
        return Err(invalid(
            "The property list does not contain Scrivener 2 Compile settings.",
        ));
    }

    let title = settings
        .get(TITLE)
        .and_then(Value::as_string)
        .map(str::trim)
        .filter(|title| !title.is_empty());
    let name = if stem.eq_ignore_ascii_case("compile") || stem.trim().is_empty() {
        DEFAULT_NAME
    } else if stem.eq_ignore_ascii_case("template_compile") {
        title.unwrap_or(stem)
    } else {
        stem
    };
    let mut format = CustomFormat::new(
        name.to_owned(),
        CompilePreset::Default,
        &CompileSettings::default(),
    );
    let mut supported = vec![
        NOTES_FIRST.to_owned(),
        INCLUDE_SUBTITLES.to_owned(),
        TITLE.to_owned(),
        FORMATTING_OVERRIDE.to_owned(),
        FONT_ONLY.to_owned(),
    ];
    let mut separator =
        |transition, default| legacy_separator(&settings, &mut supported, transition, default);
    use SectionSeparator::{Double, PageBreak};
    let text_to_folder = separator("TextAndFolder", PageBreak);
    let folder_to_text = separator("FolderAndText", Double);
    format.design.section_separators = Some(SectionSeparators {
        folder: SectionSeparatorSet {
            before: text_to_folder.clone(),
            between: separator("Folder", PageBreak),
            after: folder_to_text.clone(),
            after_enabled: false,
        },
        text: SectionSeparatorSet {
            before: folder_to_text,
            between: separator("Text", Double),
            after: text_to_folder,
            after_enabled: false,
        },
        ..SectionSeparators::default()
    });
    supported.extend(LAYOUT_FAMILIES.map(|(key, _)| key.to_owned()));
    supported.extend(COLUMN_KEYS.map(str::to_owned));
    let mut unsupported: Vec<_> = settings
        .keys()
        .filter(|key| !supported.contains(key))
        .cloned()
        .collect();
    format.design.text_columns = legacy_columns(&settings, &mut unsupported);
    format.section_layouts = convert_layouts(&settings, &mut unsupported)?;
    if !format.section_layouts.is_empty() {
        let override_formatting = full_override(&settings, &mut unsupported);
        for layout in &mut format.section_layouts {
            layout.override_text_and_notes = override_formatting;
        }
    }
    unsupported.sort_unstable();
    format.legacy_options = Some(LegacyCompileOptions {
        notes_after_text: inverted_flag(&settings, NOTES_FIRST)?,
        suppress_section_subtitles: inverted_flag(&settings, INCLUDE_SUBTITLES)?,
        unsupported,
    });
    Ok(format)
}

fn legacy_columns(settings: &Dictionary, unsupported: &mut Vec<String>) -> TextColumns {
    let mut columns = TextColumns::default();
    let mut report = |key: &str| unsupported.push(key.to_owned());
    if let Some(value) = settings.get(COLUMN_ENABLED) {
        if let Some(enabled) = value.as_boolean() {
            columns.enabled = enabled;
        } else {
            report(COLUMN_ENABLED);
        }
    }
    columns.start = match settings
        .get(COLUMN_START)
        .and_then(Value::as_signed_integer)
    {
        Some(1) => ColumnStart::AfterFirstDocument,
        Some(2) => ColumnStart::AfterFrontMatter,
        _ => ColumnStart::FirstPage,
    };
    if let Some(value) = settings.get(COLUMN_COUNT) {
        if let Some(count @ 2..=4) = value.as_signed_integer() {
            columns.count = count as u8;
        } else {
            report(COLUMN_COUNT);
        }
    }
    if let Some(value) = settings.get(COLUMN_GAP) {
        // Imported formats start with the default Letter text area (6.5 inches).
        let default_text_width_twips = 9_360;
        if let Some(gap) = value
            .as_unsigned_integer()
            .and_then(|gap| u16::try_from(gap).ok())
            && u32::from(gap) * u32::from(columns.count - 1) < default_text_width_twips
        {
            columns.gap_twips = gap;
        } else {
            report(COLUMN_GAP);
        }
    }
    columns
}

fn convert_layouts(
    settings: &Dictionary,
    unsupported: &mut Vec<String>,
) -> io::Result<Vec<CustomSectionLayout>> {
    let mut layouts = Vec::new();
    for (key, family) in LAYOUT_FAMILIES {
        let Some(levels) = settings.get(key) else {
            continue;
        };
        let levels = levels.as_array().ok_or_else(|| {
            invalid(format!(
                "Expected an array of formatting levels for {family} ({key})."
            ))
        })?;
        for (index, row) in levels.iter().enumerate() {
            let level = index + 1;
            let row = row.as_dictionary().ok_or_else(|| {
                invalid(format!(
                    "Expected a formatting dictionary for {family}, level {level} ({key})."
                ))
            })?;
            let suffix = if level == levels.len() { "+" } else { "" };
            let mut layout = CustomSectionLayout {
                include_text: false,
                ..CustomSectionLayout::new(format!("{family} (Level {level}{suffix})"))
            };
            for (key, value) in row {
                let applied = match key.as_str() {
                    "SCRIncludeTitlesKey" => assign(&mut layout.include_title, value.as_boolean()),
                    "SCRPlaceTitleAsRunInHeadKey" => {
                        assign(&mut layout.run_in_heading, value.as_boolean())
                    }
                    "SCRMainTextWordsToUppercaseInNewSectionsKey" => assign(
                        &mut layout.opening_word_count,
                        value.as_unsigned_integer().and_then(|count| {
                            u8::try_from(count).ok().filter(|count| {
                                *count <= CustomSectionLayout::MAX_OPENING_WORD_COUNT
                            })
                        }),
                    ),
                    "SCRMainTextUppercaseFirstWordsUseSmallCapsKey" => {
                        assign(&mut layout.opening_words_small_caps, value.as_boolean())
                    }
                    "SCRIncludeMetaDataKey" => {
                        assign(&mut layout.include_metadata, value.as_boolean())
                    }
                    "SCRIncludeSynopsesKey" => {
                        assign(&mut layout.include_synopsis, value.as_boolean())
                    }
                    "SCRIncludeNotesKey" => assign(&mut layout.include_notes, value.as_boolean()),
                    "SCRIncludeTextKey" => assign(&mut layout.include_text, value.as_boolean()),
                    "SCRTextAttributesKey" => import_sample(&mut layout.main_text_sample, value),
                    "SCRNotesAttributesKey" => import_sample(&mut layout.notes_sample, value),
                    "SCRTitlePrefixKey" => assign(
                        &mut layout.title_prefix,
                        value.as_string().map(str::to_owned),
                    ),
                    "SCRTitleSuffixKey" => assign(
                        &mut layout.title_suffix,
                        value.as_string().map(str::to_owned),
                    ),
                    "SCRTitleCaseKey" => assign(&mut layout.title_case, legacy_heading_case(value)),
                    "SCRTitlePrefixCaseKey" => {
                        assign(&mut layout.title_prefix_case, legacy_heading_case(value))
                    }
                    "SCRTitleSuffixCaseKey" => {
                        assign(&mut layout.title_suffix_case, legacy_heading_case(value))
                    }
                    _ => false,
                };
                if !applied {
                    unsupported.push(format!("{}: {key}", layout.name));
                }
            }
            layouts.push(layout);
        }
    }
    Ok(layouts)
}

fn full_override(settings: &Dictionary, unsupported: &mut Vec<String>) -> bool {
    let mut choice = |key: &str| match settings.get(key).map(Value::as_boolean) {
        None => Some(false),
        Some(Some(value)) => Some(value),
        Some(None) => {
            unsupported.push(key.to_owned());
            None
        }
    };
    choice(FORMATTING_OVERRIDE) == Some(true) && choice(FONT_ONLY) == Some(false)
}

fn import_sample(field: &mut super::LayoutFormattingSample, value: &Value) -> bool {
    let Some(bytes) = value.as_data() else {
        return value.as_dictionary().is_some_and(Dictionary::is_empty)
            || value.as_string().is_some_and(str::is_empty);
    };
    bytes.is_empty() || assign(field, attributes::decode(bytes))
}

fn legacy_heading_case(value: &Value) -> Option<HeadingCase> {
    match value.as_unsigned_integer()? {
        0 => Some(HeadingCase::Normal),
        1 => Some(HeadingCase::Uppercase),
        2 => Some(HeadingCase::SmallCaps),
        3 => Some(HeadingCase::Lowercase),
        _ => None,
    }
}

fn assign<T>(field: &mut T, value: Option<T>) -> bool {
    if let Some(value) = value {
        *field = value;
        true
    } else {
        false
    }
}

fn legacy_separator(
    settings: &Dictionary,
    supported: &mut Vec<String>,
    transition: &str,
    default: SectionSeparator,
) -> SectionSeparator {
    let choice_key = format!("SCRCompile{transition}SectionSeparatorKey");
    let custom_key = format!("SCRCompile{transition}CustomSeparatorStringKey");
    let choice = match settings
        .get(&choice_key)
        .and_then(Value::as_unsigned_integer)
    {
        Some(0) => SectionSeparator::Custom(
            settings
                .get(&custom_key)
                .and_then(Value::as_string)
                .unwrap_or_default()
                .to_owned(),
        ),
        Some(1) => SectionSeparator::Single,
        Some(2) => SectionSeparator::Double,
        Some(3) => SectionSeparator::PageBreak,
        _ => default,
    };
    if settings.get(&choice_key).is_none_or(|value| {
        value
            .as_unsigned_integer()
            .is_some_and(|number| number <= 3)
    }) {
        supported.push(choice_key);
    }
    if settings
        .get(&custom_key)
        .is_none_or(|value| value.as_string().is_some())
    {
        supported.push(custom_key);
    }
    choice
}

fn inverted_flag(settings: &Dictionary, key: &str) -> io::Result<Option<bool>> {
    settings
        .get(key)
        .map(|value| {
            value
                .as_boolean()
                .map(|value| !value)
                .ok_or_else(|| invalid(format!("Expected a Boolean for {key}.")))
        })
        .transpose()
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests;
