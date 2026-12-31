use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io,
    io::Read,
    path::Path,
};

use roxmltree::{Document, Node};

use super::{child, invalid, member_exists, text};
use crate::{
    rich_text::{
        FontFormat, ParagraphAlignment, ParagraphFormat, ParagraphTabStop, TextColor,
        WritingDirection,
    },
    scriptwriting::{
        CompletionAction, CustomElement, CustomElementDetails, Element, ElementFormat,
        EmptyTabAction, PhraseCompletions, ScriptFormat, comparable_custom_paragraph,
    },
};

mod legacy;

const MAX_FORMAT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_GENERATED_TAB_STOPS: usize = 65_536;

pub(super) fn read(root: &Path, warnings: &mut Vec<String>) -> Option<ScriptFormat> {
    let path = root.join("Settings/scriptformat.xml");
    match read_companion(root, &path) {
        Ok(None) => None,
        Ok(Some(data)) => match parse(&data, warnings) {
            Ok(format) => Some(format),
            Err(error) => {
                warnings.push(format!(
                    "Could not import the project's script format. Using Screenplay. {error}"
                ));
                None
            }
        },
        Err(error) => {
            warnings.push(format!(
                "Could not read the project's script format. Using Screenplay. {error}"
            ));
            None
        }
    }
}

fn read_companion(root: &Path, path: &Path) -> io::Result<Option<Vec<u8>>> {
    if !member_exists(root, path)? {
        return Ok(None);
    }
    read_format_file(path).map(Some)
}

fn read_format_file(path: &Path) -> io::Result<Vec<u8>> {
    if !path.is_file() {
        return Err(invalid(
            "The script format companion is not a regular file.",
        ));
    }
    let mut data = Vec::new();
    File::open(path)?
        .take(MAX_FORMAT_BYTES + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_FORMAT_BYTES {
        return Err(invalid(
            "The script format companion exceeds the supported size.",
        ));
    }
    Ok(data)
}

pub fn import_script_format_template(path: &Path) -> io::Result<ScriptFormat> {
    let data = read_format_file(path)?;
    parse(&data, &mut Vec::new()).map_err(invalid)
}

fn parse(data: &[u8], warnings: &mut Vec<String>) -> Result<ScriptFormat, String> {
    let mut current_warnings = Vec::new();
    match parse_current(data, &mut current_warnings) {
        Ok(format) => {
            warnings.extend(current_warnings);
            Ok(format)
        }
        Err(current_error) => legacy::parse(data, warnings)
            .map_err(|legacy_error| format!("{current_error} {legacy_error}")),
    }
}

fn parse_current(data: &[u8], warnings: &mut Vec<String>) -> Result<ScriptFormat, String> {
    let xml = std::str::from_utf8(data).map_err(|error| error.to_string())?;
    let document = Document::parse(xml).map_err(|error| error.to_string())?;
    let root = document.root_element();
    if !root.has_tag_name("ScrivenerScriptFormat")
        || root
            .attribute("Version")
            .is_some_and(|version| version != "1.0")
    {
        return Err("Unsupported script format data.".into());
    }

    let name = text(root, "Name").unwrap_or("Screenplay");
    let points_per_unit = match text(root, "Units") {
        None | Some("Inches") => 72.0,
        Some("CM") => 72.0 / 2.54,
        _ => 1.0,
    };
    let rows: Vec<_> = child(root, "ScriptElements")
        .into_iter()
        .flat_map(|group| group.children())
        .filter(|row| row.has_tag_name("Element"))
        .filter_map(|row| {
            let label = text(row, "Title").filter(|title| !title.trim().is_empty());
            if label.is_none() {
                warnings.push(format!(
                    "Skipped an untitled element in script format ‘{name}’."
                ));
            }
            label.map(|label| (row, label))
        })
        .collect();
    let mut destinations = HashMap::new();
    for (index, &(_, label)) in rows.iter().enumerate() {
        destinations.entry(label).or_insert(index as u32);
    }
    let mut tab_stops_remaining = MAX_GENERATED_TAB_STOPS;
    let fonts = ScriptFonts::platform();
    let mut earlier_geometry = HashSet::new();
    let elements = rows
        .iter()
        .enumerate()
        .map(|(index, &(row, label))| {
            let mut fields = ElementFields {
                format: name,
                label,
                warnings,
                fonts: &fonts,
                tab_stops_remaining: &mut tab_stops_remaining,
                earlier_geometry: &mut earlier_geometry,
            };
            fields.read(row, index as u32, &destinations, points_per_unit)
        })
        .collect();
    ScriptFormat::custom(name.to_owned(), elements)
        .ok_or_else(|| "The script format has no usable ordered elements.".into())
}

struct ScriptFonts {
    script: FontFormat,
    user: Option<FontFormat>,
}

impl ScriptFonts {
    fn platform() -> Self {
        let user = platform_default_font(true);
        let script = script_font_candidates(platform_korean_spelling())
            .find_map(|name| platform_named_font(name, 24))
            .or_else(|| user.clone())
            .or_else(|| platform_default_font(false))
            .unwrap_or_else(|| FontFormat {
                family: "Courier".into(),
                half_points: 24,
            });
        Self { script, user }
    }
}

fn script_font_candidates(korean: bool) -> impl Iterator<Item = &'static str> {
    korean.then_some("Apple SD Gothic Neo").into_iter().chain([
        "Courier Prime",
        "Courier",
        "Courier New",
    ])
}

fn parse_foreground(value: &str) -> Option<Option<TextColor>> {
    let mut components = value.split(' ').filter(|component| !component.is_empty());
    let mut rgb = [0.0_f64; 3];
    for channel in &mut rgb {
        *channel = components.next()?.parse().ok()?;
        if !(0.0..=1.0).contains(channel) {
            return None;
        }
    }
    if components.next().is_some() {
        return None;
    }
    Some((rgb != [0.0; 3]).then(|| {
        let [red, green, blue] = rgb.map(|channel| (channel * 255.0).round() as u8);
        TextColor::rgb(red, green, blue)
    }))
}

fn parse_font_size(value: &str) -> Option<u16> {
    let points = value.trim().parse::<f64>().ok()?;
    if points == 0.0 {
        return Some(24);
    }
    let half_points = (points * 2.0).round();
    (half_points >= 1.0 && half_points <= f64::from(u16::MAX)).then_some(half_points as u16)
}

pub(crate) fn platform_named_font(name: &str, half_points: u16) -> Option<FontFormat> {
    platform_named_face(name, half_points).map(|(font, _, _)| font)
}

#[cfg(target_os = "macos")]
pub(crate) fn platform_named_face(
    name: &str,
    half_points: u16,
) -> Option<(FontFormat, bool, bool)> {
    use objc2::{
        class, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::AnyObject,
    };
    use objc2_foundation::NSString;

    autoreleasepool(|_| unsafe {
        let name = NSString::from_str(name);
        let size = f64::from(half_points) / 2.0;
        let font: Option<Retained<AnyObject>> =
            msg_send![class!(NSFont), fontWithName: &*name, size: size];
        let font = font.as_deref()?;
        let format = super::macos_rtf::font_format(font)?;
        let (bold, italic) = super::macos_rtf::font_traits(font);
        Some((format, bold, italic))
    })
}

#[cfg(target_os = "macos")]
fn platform_default_font(user: bool) -> Option<FontFormat> {
    use objc2::{
        class, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::AnyObject,
    };

    autoreleasepool(|_| unsafe {
        let font: Option<Retained<AnyObject>> = if user {
            msg_send![class!(NSFont), userFontOfSize: 0.0_f64]
        } else {
            msg_send![class!(NSFont), systemFontOfSize: 0.0_f64]
        };
        font.as_deref().and_then(super::macos_rtf::font_format)
    })
}

#[cfg(target_os = "macos")]
fn platform_korean_spelling() -> bool {
    use objc2::{MainThreadMarker, rc::autoreleasepool};
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::NSLocale;

    let locale = autoreleasepool(|_| {
        if MainThreadMarker::new().is_some() {
            NSSpellChecker::sharedSpellChecker().language().to_string()
        } else {
            // Background import does not enter the shared AppKit spelling panel.
            NSLocale::preferredLanguages()
                .firstObject()
                .map_or_else(String::new, |language| language.to_string())
        }
    });
    locale
        .split(['-', '_'])
        .next()
        .is_some_and(|language| language.eq_ignore_ascii_case("ko"))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn platform_named_face(
    name: &str,
    half_points: u16,
) -> Option<(FontFormat, bool, bool)> {
    let face_name = name.to_ascii_lowercase();
    Some((
        FontFormat {
            family: name.into(),
            half_points,
        },
        face_name.contains("bold"),
        face_name.contains("italic") || face_name.contains("oblique"),
    ))
}

#[cfg(not(target_os = "macos"))]
fn platform_default_font(_: bool) -> Option<FontFormat> {
    None
}

#[cfg(not(target_os = "macos"))]
fn platform_korean_spelling() -> bool {
    false
}

struct ElementFields<'warnings, 'input> {
    format: &'input str,
    label: &'input str,
    warnings: &'warnings mut Vec<String>,
    fonts: &'warnings ScriptFonts,
    tab_stops_remaining: &'warnings mut usize,
    earlier_geometry: &'warnings mut HashSet<ParagraphFormat>,
}

impl ElementFields<'_, '_> {
    fn skipped(&mut self, field: &str) {
        self.warnings.push(format!(
            "Could not import {field} for script element ‘{}’ in ‘{}’.",
            self.label, self.format
        ));
    }

    fn valid<T>(
        &mut self,
        node: Node<'_, '_>,
        field: &str,
        decode: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        let entry = child(node, field)?;
        let value = entry.text().and_then(decode);
        if value.is_none() {
            self.skipped(field);
        }
        value
    }

    fn enabled(&mut self, node: Node<'_, '_>, field: &str) -> bool {
        self.valid(node, field, |value| match value {
            "Yes" => Some(true),
            "No" => Some(false),
            _ => None,
        })
        .unwrap_or(false)
    }

    fn distance(&mut self, node: Node<'_, '_>, field: &str, points_per_unit: f64) -> Option<i32> {
        self.valid(node, field, |value| {
            twips(value.trim().parse::<f64>().ok()? * points_per_unit)
        })
    }

    fn marker(&mut self, node: Node<'_, '_>, field: &str) -> String {
        let Some(value) = text(node, field) else {
            return String::new();
        };
        let encoded = value.encode_utf16().collect::<Vec<_>>();
        if encoded.len() < 2 {
            return value.to_owned();
        }
        let stripped = &encoded[1..encoded.len() - 1];
        match String::from_utf16(stripped) {
            Ok(value) => value,
            Err(_) => {
                self.skipped(field);
                String::from_utf16_lossy(stripped)
            }
        }
    }

    fn destination(
        &mut self,
        row: Node<'_, '_>,
        field: &str,
        destinations: &HashMap<&str, u32>,
    ) -> Element {
        Element::Custom(
            self.valid(row, field, |title| destinations.get(title).copied())
                .unwrap_or(0),
        )
    }

    fn read(
        &mut self,
        row: Node<'_, '_>,
        id: u32,
        destinations: &HashMap<&str, u32>,
        points_per_unit: f64,
    ) -> CustomElement {
        let mut details = CustomElementDetails::default();
        let mut italic = false;
        let mut all_caps = false;
        let character = child(row, "CharacterFormat");
        let font = self.font(character.and_then(|node| child(node, "Font")));
        details.font_family = Some(font.family);
        details.font_size_half_points = Some(font.half_points);
        if let Some(character) = character {
            self.character(character, &mut details);
            italic = self.enabled(character, "Italic");
            all_caps = self.enabled(character, "AllCaps");
        }

        let paragraph = child(row, "ParagraphFormat")
            .map_or_else(ParagraphFormat::default, |node| {
                self.paragraph(node, points_per_unit, &mut details)
            });
        let mut rules = ElementFormat::new(
            0,
            italic,
            self.destination(row, "NextElement", destinations),
            self.destination(row, "NextElementOnEmptyLineTab", destinations),
        );
        rules.all_caps = Some(all_caps);
        rules.tab_after_text =
            Some(self.destination(row, "NextElementOnTabAfterTyping", destinations));
        rules.append_colon = self.enabled(row, "InsertColonBeforeReturn");
        rules.allow_tabs = self.enabled(row, "AllowTabs");
        rules.empty_tab_action = Some(if self.enabled(row, "EmptyLineTabInsertsText") {
            EmptyTabAction::Insert
        } else {
            EmptyTabAction::GoTo
        });
        rules.empty_tab_insert = self.marker(row, "TextToInsertOnEmptyLineTab");
        rules.populated_tab_insert = self.marker(row, "TextToInsertOnTab");
        self.completions(row, &mut rules);
        if child(row, "TabbingAfterTypingBehavior").is_some() {
            self.skipped("the legacy TabbingAfterTypingBehavior flag");
        }
        CustomElement {
            id,
            label: self.label.to_owned(),
            shortcut: self.valid(row, "KeyEquivalent", |value| {
                let mut chars = value.chars();
                let first = chars.next()?;
                (!first.is_control() && !first.is_whitespace() && chars.next().is_none())
                    .then_some(first)
            }),
            rules,
            paragraph,
            details,
        }
    }

    fn font(&mut self, entry: Option<Node<'_, '_>>) -> FontFormat {
        let Some(entry) = entry else {
            return self.fonts.script.clone();
        };
        let name = entry
            .text()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .or_else(|| {
                entry
                    .attribute("Name")
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
            });
        let size = entry.attribute("Size").and_then(|value| {
            let size = parse_font_size(value);
            if size.is_none() {
                self.skipped("Font Size");
            }
            size
        });
        if let (Some(name), Some(size)) = (name, size) {
            if let Some(font) = platform_named_font(name, size) {
                return font;
            }
            self.skipped(&format!("Font ‘{name}’"));
            return self.fonts.script.clone();
        }
        self.fonts
            .user
            .as_ref()
            .unwrap_or(&self.fonts.script)
            .clone()
    }

    fn character(&mut self, character: Node<'_, '_>, details: &mut CustomElementDetails) {
        details.bold = self.enabled(character, "Bold");
        details.underline = self
            .valid(character, "UnderlineStyle", |value| match value {
                "None" | "No" | "0" => Some(false),
                "Single" | "Yes" | "1" => Some(true),
                _ => None,
            })
            .unwrap_or(false);
        details.style_delimiter = self.marker(character, "StyleDelimiter");
        details.italics_after_delimiter = self.enabled(character, "ItalicsAfter");
        details.foreground = self
            .valid(character, "TextColor", parse_foreground)
            .flatten();
    }

    fn paragraph(
        &mut self,
        paragraph: Node<'_, '_>,
        points_per_unit: f64,
        details: &mut CustomElementDetails,
    ) -> ParagraphFormat {
        let font_points = f64::from(details.font_size_half_points.unwrap_or(24)) / 2.0;
        let writing_direction = match text(paragraph, "WritingDirection") {
            Some(value) if value.eq_ignore_ascii_case("LeftToRight") => {
                WritingDirection::LeftToRight
            }
            Some(value) if value.eq_ignore_ascii_case("RightToLeft") => {
                WritingDirection::RightToLeft
            }
            _ => WritingDirection::Natural,
        };
        let alignment = self
            .valid(paragraph, "Alignment", |value| match value {
                "Left" => Some(ParagraphAlignment::Left),
                "Right" => Some(ParagraphAlignment::Right),
                "Center" | "Centered" => Some(ParagraphAlignment::Center),
                "Justified" => Some(ParagraphAlignment::Justified),
                "Natural" => Some(ParagraphAlignment::Left),
                _ => None,
            })
            .unwrap_or(ParagraphAlignment::Left);
        let left_tab_stop_twips = self
            .distance(paragraph, "FirstTab", points_per_unit)
            .filter(|position| {
                if *position < 0 {
                    self.skipped("FirstTab");
                }
                *position > 0
            });
        let repeated_tab_stop_twips = self
            .distance(paragraph, "DefaultTabInterval", points_per_unit)
            .filter(|step| {
                if *step < 0 {
                    self.skipped("DefaultTabInterval");
                }
                *step > 0
            });
        let count = self.valid(paragraph, "MinTabs", |value| {
            value.trim().parse::<u16>().ok()
        });
        details.parentheses = self.enabled(paragraph, "Parenthetical");
        details.keep_with_next = self.enabled(paragraph, "KeepWithNext");
        details.numbering = crate::scriptwriting::MarginNumbering::from_name(
            text(paragraph, "Numbering").unwrap_or_default(),
        ).saved();
        if let Some(prefix) = child(paragraph, "CompilePrefix") {
            details.compile_prefix = prefix.text().unwrap_or_default().to_owned();
            details.compile_prefix_print_only = prefix.attribute("PrintOnly") == Some("Yes");
        }
        let left_inset_twips = self
            .distance(paragraph, "Indent", points_per_unit)
            .unwrap_or(0);
        let first_line_offset_twips = self
            .distance(paragraph, "FirstLineIndent", points_per_unit)
            .map_or(0, |absolute| absolute.saturating_sub(left_inset_twips));
        let mut format = ParagraphFormat {
            alignment,
            writing_direction,
            left_inset_twips,
            first_line_offset_twips,
            tail_indent_twips: self
                .distance(paragraph, "TailIndent", points_per_unit)
                .unwrap_or(0),
            space_before_twips: self
                .distance(paragraph, "SpaceBefore", font_points)
                .unwrap_or(0),
            line_spacing_twips: self
                .valid(paragraph, "Spacing", |value| {
                    let multiplier = value.trim().parse::<f64>().ok()?;
                    twips((multiplier - 1.0) * font_points)
                })
                .unwrap_or(0),
            fixed_line_height_twips: self.distance(paragraph, "FixedLineHeight", 1.0),
            repeated_tab_stop_twips,
            ..ParagraphFormat::default()
        };
        for field in add_tab_stops(
            &mut format,
            left_tab_stop_twips,
            count,
            self.tab_stops_remaining,
            self.earlier_geometry,
        ) {
            self.skipped(field);
        }
        format
    }

    fn completions(&mut self, row: Node<'_, '_>, rules: &mut ElementFormat) {
        let Some(list) = child(row, "AutoCompleteList") else {
            return;
        };
        let mut phrase = PhraseCompletions {
            learn: self.enabled(list, "AutomaticallyAddPhrasesToProjectList"),
            start: self.marker(list, "PhraseStartDelimiter"),
            end: self.marker(list, "PhraseEndDelimiter"),
            ..Default::default()
        };
        if let Some(completions) = child(list, "Completions") {
            let mut seen = HashSet::new();
            for entry in completions
                .children()
                .filter(|entry| entry.has_tag_name("Completion"))
            {
                if let Some(term) = entry.text() {
                    let first = seen.insert(term.to_lowercase());
                    rules.completions.terms.push(term.to_owned());
                    match entry.attribute("NewLineAfter") {
                        Some("Yes") if first => phrase.newline_terms.push(term.to_owned()),
                        None | Some("No" | "Yes") => {}
                        _ => self.skipped("NewLineAfter for an individual completion"),
                    }
                }
            }
        }
        rules.completions.include_project = self.enabled(list, "AppendProjectAutoCompleteList");
        rules.completions.phrase = Some(phrase);
        rules.completions.action = self
            .valid(
                list,
                "ProjectListAutoCompleteBehavior",
                |value| match value {
                    "GoToNextLine" => Some(CompletionAction::Return),
                    "InsertTab" => Some(CompletionAction::Tab),
                    "None" => Some(CompletionAction::None),
                    _ => None,
                },
            )
            .unwrap_or_default();
    }
}

fn add_tab_stops(
    format: &mut ParagraphFormat,
    first_tab: Option<i32>,
    count: Option<u16>,
    remaining: &mut usize,
    earlier_geometry: &mut HashSet<ParagraphFormat>,
) -> Vec<&'static str> {
    let mut skipped = Vec::new();
    let step = format.repeated_tab_stop_twips.unwrap_or(720);
    let first = first_tab.unwrap_or(step);
    let requested = usize::from(count.unwrap_or_default()).max(usize::from(first_tab.is_some()));
    let count = requested.min(*remaining);
    if count < requested {
        skipped.push("the full list of MinTabs stops");
    }
    for index in 0..count {
        let position = i64::from(first) + i64::from(step) * index as i64;
        let Ok(position_twips) = i32::try_from(position) else {
            skipped.push("a MinTabs stop position");
            break;
        };
        format.tab_stops.push(ParagraphTabStop::left(position_twips));
        *remaining -= 1;
    }
    format.left_tab_stop_twips = format.tab_stops.first().map(|stop| stop.position_twips);
    while !earlier_geometry.insert(comparable_custom_paragraph(format.clone())) {
        let next = format.tab_stops.last().map_or(Some(first), |last| {
            last.position_twips.checked_add(step)
        });
        let Some(position) = next.filter(|_| *remaining > 0) else {
            skipped.push("a distinguishing tab stop");
            break;
        };
        format.left_tab_stop_twips.get_or_insert(position);
        format.tab_stops.push(ParagraphTabStop::left(position));
        *remaining -= 1;
    }
    skipped
}

fn twips(points: f64) -> Option<i32> {
    let count = (points * 20.0).round();
    (count >= f64::from(i32::MIN) && count <= f64::from(i32::MAX)).then_some(count as i32)
}

#[cfg(all(test, target_os = "macos"))]
mod tests;
