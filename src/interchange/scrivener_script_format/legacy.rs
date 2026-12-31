use std::{collections::HashSet, io::Cursor};

use plist::{
    Dictionary, Value,
    stream::{AsciiReader, Reader},
};

use super::*;
use crate::interchange::bounded_plist::read_dictionary;

const TITLE: &str = "SCRScriptSettingsFormatTitleKey";
const ROLES: &str = "SCRScriptSettingsElementsKey";
const UNITS: &str = "SCRScriptSettingsParagraphStyleUnitsKey";

pub(super) fn parse(data: &[u8], warnings: &mut Vec<String>) -> Result<ScriptFormat, String> {
    let settings = dictionary(data).ok_or("Unsupported script format data.")?;
    // Empty dictionaries use all defaults. A populated dictionary that identifies no
    // script settings may be an unrelated companion or a different kind of template.
    if !settings.is_empty()
        && ![TITLE, ROLES, UNITS]
            .iter()
            .any(|key| settings.contains_key(key))
    {
        return Err("The property list does not contain script settings.".into());
    }
    let name = match settings.get(TITLE) {
        Some(Value::String(title)) => title.as_str(),
        Some(_) => {
            warnings.push("Could not read the legacy script format title.".into());
            "Screenplay"
        }
        None => "Screenplay",
    };
    let points_per_unit = match settings.get(UNITS).and_then(integer) {
        Some(1) => 72.0 / 2.54,
        Some(0) => 72.0,
        Some(_) => 1.0,
        None => {
            if settings.contains_key(UNITS) {
                warnings.push("Could not read the legacy script format units.".into());
            }
            72.0
        }
    };
    let Some(roles) = settings.get(ROLES) else {
        return Ok(ScriptFormat::legacy(name.to_owned(), None));
    };
    let roles = roles
        .as_array()
        .ok_or("Expected an ordered list of script elements.")?;
    let rows: Vec<_> = roles
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let fields = Role(row.as_dictionary()?);
            (!fields.string("Title").trim().is_empty()).then_some((index, fields))
        })
        .collect();
    if !roles.is_empty() && rows.is_empty() {
        return Err("The script format has no usable ordered elements.".into());
    }
    if rows.len() != roles.len() {
        warnings.push(format!(
            "Skipped malformed elements in script format ‘{name}’."
        ));
    }
    let ids: HashSet<_> = rows.iter().map(|(id, _)| *id as u32).collect();
    let fonts = ScriptFonts::platform();
    let mut remaining_tabs = MAX_GENERATED_TAB_STOPS;
    let mut earlier_geometry = HashSet::new();
    let elements = rows
        .into_iter()
        .map(|(index, row)| {
            row.element(
                index as u32,
                &ids,
                points_per_unit,
                &fonts.script,
                &mut remaining_tabs,
                &mut earlier_geometry,
            )
        })
        .collect();
    Ok(ScriptFormat::legacy(name.to_owned(), Some(elements)))
}

fn dictionary(bytes: &[u8]) -> Option<Dictionary> {
    if bytes.len() as u64 > MAX_FORMAT_BYTES {
        return None;
    }
    let cursor = Cursor::new(bytes);
    #[cfg(target_os = "macos")]
    if bytes
        .iter()
        .copied()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| matches!(byte, b'{' | b'/'))
    {
        return openstep_dictionary(bytes);
    }
    if bytes.len() < 8 {
        return read_dictionary(AsciiReader::new(cursor), MAX_FORMAT_BYTES);
    }
    read_dictionary(Reader::new(cursor), MAX_FORMAT_BYTES)
}

#[cfg(target_os = "macos")]
fn openstep_dictionary(bytes: &[u8]) -> Option<Dictionary> {
    use std::ffi::c_void;

    use objc2::{
        class, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::AnyObject,
    };

    // Foundation handles OpenStep's hexadecimal data literals. The property-list
    // reader accepts only plist values and never interprets an embedded archive.
    autoreleasepool(|_| unsafe {
        let source: Retained<AnyObject> = msg_send![class!(NSData),
            dataWithBytes: bytes.as_ptr().cast::<c_void>(), length: bytes.len()];
        let error = std::ptr::null_mut::<*mut AnyObject>();
        let plist: Option<Retained<AnyObject>> = msg_send![class!(NSPropertyListSerialization),
            propertyListWithData: &*source, options: 0_usize,
            format: std::ptr::null_mut::<usize>(), error: error];
        let binary: Option<Retained<AnyObject>> = msg_send![class!(NSPropertyListSerialization),
            dataWithPropertyList: &*plist?, format: 200_usize, options: 0_usize, error: error];
        let binary = binary?;
        let len: usize = msg_send![&*binary, length];
        if len == 0 || len as u64 > MAX_FORMAT_BYTES {
            return None;
        }
        let data: *const c_void = msg_send![&*binary, bytes];
        let bytes = std::slice::from_raw_parts(data.cast::<u8>(), len);
        read_dictionary(Reader::new(Cursor::new(bytes)), MAX_FORMAT_BYTES)
    })
}

fn numeric(value: &Value) -> Option<f64> {
    value
        .as_real()
        .or_else(|| value.as_signed_integer().map(|value| value as f64))
        .or_else(|| value.as_unsigned_integer().map(|value| value as f64))
        .or_else(|| value.as_string()?.trim().parse().ok())
        .filter(|value| value.is_finite())
}

fn integer(value: &Value) -> Option<i64> {
    value.as_signed_integer().or_else(|| {
        let value = numeric(value)?;
        (value.fract() == 0.0 && value >= i64::MIN as f64 && value < -(i64::MIN as f64))
            .then_some(value as i64)
    })
}

fn enabled(value: &Value) -> Option<bool> {
    match value
        .as_string()
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("yes" | "true") => Some(true),
        Some("no" | "false") => Some(false),
        _ => value
            .as_boolean()
            .or_else(|| numeric(value).map(|value| value != 0.0)),
    }
}

struct Role<'a>(&'a Dictionary);

impl<'a> Role<'a> {
    fn get(&self, key: &str) -> Option<&'a Value> {
        self.0.get(&format!("KBScriptElement{key}Key"))
    }

    fn string(&self, key: &str) -> &'a str {
        self.get(key).and_then(Value::as_string).unwrap_or_default()
    }

    fn integer(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(integer)
    }

    fn enabled(&self, key: &str) -> bool {
        self.get(key).and_then(enabled).unwrap_or(false)
    }

    fn distance(&self, key: &str, scale: f64) -> Option<i32> {
        twips(numeric(self.get(key)?)? * scale)
    }

    fn destination(&self, key: &str, ids: &HashSet<u32>) -> Element {
        self.integer(key)
            .and_then(|value| u32::try_from(value).ok())
            .filter(|id| ids.contains(id))
            .map_or(Element::GeneralText, Element::Custom)
    }

    fn attribute<T>(
        &self,
        key: &str,
        decode: impl FnOnce(&Dictionary, &Value) -> Option<T>,
    ) -> Option<T> {
        let data = self.get(key)?.as_data()?;
        let archive = dictionary(data)?;
        if archive.get("$archiver")?.as_string()? != "NSKeyedArchiver" {
            return None;
        }
        let root = archive.get("$top")?.as_dictionary()?.get("root")?;
        decode(&archive, resolve(&archive, root)?)
    }

    fn element(
        &self,
        id: u32,
        ids: &HashSet<u32>,
        units: f64,
        default_font: &FontFormat,
        remaining_tabs: &mut usize,
        earlier_geometry: &mut HashSet<ParagraphFormat>,
    ) -> CustomElement {
        let (font, bold, italic) = self
            .attribute("Font", archived_font)
            .unwrap_or_else(|| (default_font.clone(), false, false));
        let details = CustomElementDetails {
            font_family: Some(font.family),
            font_size_half_points: Some(font.half_points),
            bold_font: self
                .attribute("BoldFont", archived_font)
                .map(|entry| entry.0),
            italic_font: self
                .attribute("ItalicFont", archived_font)
                .map(|entry| entry.0),
            foreground: self.attribute("TextColor", archived_color),
            bold,
            numbering: self.0.get("KBScriptElementCompileNumberingType")
                .and_then(integer)
                .map_or_else(String::new, |value| {
                    crate::scriptwriting::MarginNumbering::from_legacy(value).saved()
                }),
            underline: match self
                .string("UnderlineStyle")
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "single" | "double" | "thick" => true,
                "none" => false,
                _ => self.enabled("UnderlineStyle"),
            },
            parentheses: self.enabled("Parenthesis"),
            keep_with_next: self.enabled("KeepWithNext"),
            style_delimiter: self.string("StyleDelimiter").to_owned(),
            italics_after_delimiter: self.enabled("ItalicsAfterDelimiter"),
            ..Default::default()
        };
        let mut rules = ElementFormat::new(
            0,
            italic,
            self.destination("NextElementOnReturn", ids),
            self.destination("NextElementOnEmptyLineTab", ids),
        );
        rules.tab_after_text = Some(self.destination("NextElementOnTabAfterTyping", ids));
        rules.all_caps = Some(self.enabled("AllCaps"));
        rules.allow_tabs = self.enabled("AllowTabs");
        rules.empty_tab_action = Some(if self.enabled("EmptyLineTabShouldInsertString") {
            EmptyTabAction::Insert
        } else {
            EmptyTabAction::GoTo
        });
        rules.empty_tab_insert = self.string("StringToInsertOnEmptyLineTab").to_owned();
        rules.populated_tab_insert = self.string("StringToInsertOnTabAfterTyping").to_owned();
        if let Some(terms) = self.get("AutoCompleteList").and_then(Value::as_array) {
            rules.completions.terms = terms
                .iter()
                .filter_map(Value::as_string)
                .map(str::to_owned)
                .collect();
        }
        let paragraph = self.paragraph(
            units,
            f64::from(font.half_points) / 2.0,
            remaining_tabs,
            earlier_geometry,
        );
        let mut shortcut = self.string("KeyEquivalent").chars();
        CustomElement {
            id,
            label: self.string("Title").to_owned(),
            shortcut: shortcut.next().filter(|key| {
                !key.is_control() && !key.is_whitespace() && shortcut.next().is_none()
            }),
            rules,
            paragraph,
            details,
        }
    }

    fn paragraph(
        &self,
        units: f64,
        font_points: f64,
        remaining_tabs: &mut usize,
        earlier_geometry: &mut HashSet<ParagraphFormat>,
    ) -> ParagraphFormat {
        let alignment = match self.integer("Alignment") {
            Some(1) => ParagraphAlignment::Center,
            Some(2) => ParagraphAlignment::Right,
            Some(3) => ParagraphAlignment::Justified,
            _ => ParagraphAlignment::Left,
        };
        let writing_direction = match self.integer("WritingDirection") {
            Some(0) => WritingDirection::LeftToRight,
            Some(1) => WritingDirection::RightToLeft,
            _ => WritingDirection::Natural,
        };
        let left_inset_twips = self
            .distance("HeadIndentInInches", units)
            .unwrap_or_default();
        let first_line_offset_twips = self
            .distance("FirstLineHeadIndentInInches", units)
            .map_or(0, |absolute| absolute.saturating_sub(left_inset_twips));
        let first_tab = self
            .distance("FirstTabInInches", units)
            .filter(|value| *value > 0);
        let interval = self
            .distance("DefaultTabIntervalInInches", units)
            .filter(|value| *value > 0);
        let count = self
            .integer("MinimumTabNumber")
            .and_then(|value| u16::try_from(value).ok());
        let minimum = self
            .distance("MinimumLineHeight", 1.0)
            .filter(|value| *value > 0);
        let maximum = self
            .distance("MaximumLineHeight", 1.0)
            .filter(|value| *value > 0);
        let fixed = minimum.filter(|_| minimum == maximum);
        let mut paragraph = ParagraphFormat {
            alignment,
            writing_direction,
            left_inset_twips,
            first_line_offset_twips,
            tail_indent_twips: self
                .distance("TailIndentInInches", units)
                .unwrap_or_default(),
            line_spacing_twips: self
                .get("Spacing")
                .and_then(numeric)
                .and_then(|multiplier| twips((multiplier - 1.0) * font_points))
                .unwrap_or_default(),
            space_before_twips: self
                .distance("SpacingBefore", font_points)
                .unwrap_or_default(),
            repeated_tab_stop_twips: interval,
            fixed_line_height_twips: fixed,
            minimum_line_height_twips: minimum.filter(|_| fixed.is_none()),
            maximum_line_height_twips: maximum.filter(|_| fixed.is_none()),
            ..Default::default()
        };
        add_tab_stops(
            &mut paragraph,
            first_tab,
            count,
            remaining_tabs,
            earlier_geometry,
        );
        paragraph
    }
}

// Read only the known fields of a keyed archive. Never instantiate archived objects.
fn resolve<'a>(archive: &'a Dictionary, reference: &'a Value) -> Option<&'a Value> {
    let uid = reference.as_uid().map(|uid| uid.get()).or_else(|| {
        reference
            .as_dictionary()?
            .get("CF$UID")?
            .as_unsigned_integer()
    })?;
    archive
        .get("$objects")?
        .as_array()?
        .get(usize::try_from(uid).ok()?)
}

fn archive_class<'a>(archive: &'a Dictionary, object: &'a Dictionary) -> Option<&'a str> {
    resolve(archive, object.get("$class")?)?
        .as_dictionary()?
        .get("$classname")?
        .as_string()
}

fn archived_font(archive: &Dictionary, object: &Value) -> Option<(FontFormat, bool, bool)> {
    let object = object.as_dictionary()?;
    if archive_class(archive, object)? != "NSFont" {
        return None;
    }
    let name = resolve(archive, object.get("NSName")?)?.as_string()?;
    let half_points = parse_font_size(&numeric(object.get("NSSize")?)?.to_string())?;
    let font = platform_named_font(name, half_points)?;
    let name = name.to_ascii_lowercase();
    Some((
        font,
        name.contains("bold"),
        name.contains("italic") || name.contains("oblique"),
    ))
}

fn archived_color(archive: &Dictionary, object: &Value) -> Option<TextColor> {
    let object = object.as_dictionary()?;
    if archive_class(archive, object)? != "NSColor" {
        return None;
    }
    let channels = |key, count| {
        let bytes = object.get(key)?.as_data()?;
        let text = std::str::from_utf8(bytes).ok()?.trim_end_matches('\0');
        let values: Vec<_> = text
            .split_whitespace()
            .map(|value| {
                let value = value.parse::<f64>().ok()?;
                (0.0..=1.0)
                    .contains(&value)
                    .then_some((value * 255.0).round() as u8)
            })
            .collect::<Option<_>>()?;
        (values.len() == count || values.len() == count + 1).then_some(values)
    };
    if let Some(values) = channels("NSRGB", 3) {
        let [red, green, blue] = [values[0], values[1], values[2]];
        return Some(TextColor {
            red,
            green,
            blue,
            alpha: values.get(3).copied().unwrap_or(255),
        });
    }
    let values = channels("NSWhite", 1)?;
    let white = values[0];
    Some(TextColor {
        red: white,
        green: white,
        blue: white,
        alpha: values.get(1).copied().unwrap_or(255),
    })
}
