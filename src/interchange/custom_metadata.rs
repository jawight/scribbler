use std::collections::{HashMap, HashSet};

use roxmltree::Node;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::metadata::{
    Choice, CustomDatePreset, CustomDateSettings, CustomTextAlignment, CustomTextDisplay,
    FieldDefinition, FieldKind, FieldValue, ItemMetadata,
};

use super::{child, text};

#[derive(Default)]
pub(super) struct Definitions {
    fields: Vec<FieldDefinition>,
    by_id: HashMap<String, usize>,
}

impl Definitions {
    pub(super) fn into_definitions(self) -> Vec<FieldDefinition> {
        self.fields
    }

    pub(super) fn read_values(&self, item: Node<'_, '_>, metadata: &mut ItemMetadata) {
        let values = child(item, "MetaData").and_then(|node| child(node, "CustomMetaData"));
        for entry in values.into_iter().flat_map(|node| node.children()) {
            let Some(id) = text(entry, "FieldID") else {
                continue;
            };
            let Some(&index) = self.by_id.get(id) else {
                continue;
            };
            let field = &self.fields[index];
            let Some(raw) = child(entry, "Value").map(element_value) else {
                continue;
            };
            let value = match field.kind {
                FieldKind::Text => Some(FieldValue::Text(raw)),
                FieldKind::Checkbox => Some(FieldValue::Checkbox(checked(&raw))),
                FieldKind::List => numeric_identity(&raw)
                    .filter(|id| field.options.iter().any(|option| option.id == *id))
                    .map(FieldValue::List),
                FieldKind::Date if FieldDefinition::valid_date_input(&raw) => {
                    Some(FieldValue::Date(raw))
                }
                FieldKind::Date => None,
            };
            metadata.set(field, value);
        }
    }
}

pub(super) fn read_definitions(project: Node<'_, '_>) -> Definitions {
    let mut definitions = Definitions::default();
    let legacy = super::legacy_open::is_manifest(project);
    let current = child(project, "CustomMetaDataSettings");
    let preserved = legacy
        .then(|| child(project, "UserProjectData"))
        .flatten()
        .and_then(|node| child(node, "Scrivener3"))
        .and_then(|node| child(node, "CustomMetaDataSettings"));
    let entries =
        [(current, false), (preserved, true)]
            .into_iter()
            .flat_map(|(settings, preserved)| {
                settings
                    .into_iter()
                    .flat_map(move |node| node.children().map(move |entry| (preserved, entry)))
            });
    let mut untyped = HashSet::new();
    for (preserved, entry) in entries {
        if !entry.has_tag_name("MetaDataField") {
            continue;
        }
        let Some(id) = entry.attribute("ID") else {
            continue;
        };
        let name = child(entry, "Title")
            .map(element_value)
            .or_else(|| direct_text(entry))
            .unwrap_or_default();
        let kind = match entry.attribute("Type") {
            Some(kind) if kind.eq_ignore_ascii_case("Checkbox") => FieldKind::Checkbox,
            Some(kind) if kind.eq_ignore_ascii_case("List") => FieldKind::List,
            Some(kind) if kind.eq_ignore_ascii_case("Date") => FieldKind::Date,
            _ => FieldKind::Text,
        };
        let mut field = FieldDefinition::new(name, kind);
        field.scrivener_id = Some(id.to_owned());
        match kind {
            FieldKind::Checkbox => {
                field.tick_by_default = setting(entry, "Default").is_some_and(yes);
            }
            FieldKind::List => {
                field.options = child(entry, "ListOptions")
                    .into_iter()
                    .flat_map(|node| node.children())
                    .filter(|option| option.has_tag_name("Option"))
                    .filter_map(|option| {
                        Some(Choice {
                            id: numeric_identity(option.attribute("ID")?)?,
                            name: element_value(option),
                            color: None,
                        })
                    })
                    .collect();
                field.none_caption = child(entry, "ListOptions")
                    .and_then(|options| options.attribute("None"))
                    .map(str::to_owned);
            }
            FieldKind::Date => {
                field.date_settings = Some(CustomDateSettings {
                    preset: match setting(entry, "DateType") {
                        Some("Medium") => CustomDatePreset::Medium,
                        Some("Long") => CustomDatePreset::Long,
                        Some("Full") => CustomDatePreset::Full,
                        Some("Short+Time") => CustomDatePreset::ShortWithTime,
                        Some("Medium+Time") => CustomDatePreset::MediumWithTime,
                        Some("Long+Time") => CustomDatePreset::LongWithTime,
                        Some("Full+Time") => CustomDatePreset::FullWithTime,
                        Some("TimeOnly") => CustomDatePreset::TimeOnly,
                        Some("Custom") => CustomDatePreset::Custom,
                        _ => CustomDatePreset::Short,
                    },
                    floating: setting(entry, "Absolute").is_some_and(yes),
                    format: text(entry, "DateFormat").unwrap_or_default().to_owned(),
                });
            }
            FieldKind::Text => {
                field.text_display = CustomTextDisplay {
                    wraps: setting(entry, "Wraps").is_some_and(yes),
                    alignment: match setting(entry, "Align") {
                        Some(value) if value.eq_ignore_ascii_case("Center") => {
                            CustomTextAlignment::Center
                        }
                        Some(value) if value.eq_ignore_ascii_case("Right") => {
                            CustomTextAlignment::Right
                        }
                        _ => CustomTextAlignment::Left,
                    },
                    color: setting(entry, "Color").and_then(rgb),
                };
            }
        }
        if let Some(&index) = definitions.by_id.get(id) {
            if preserved && untyped.contains(id) && kind == FieldKind::Checkbox {
                definitions.fields[index] = field;
                untyped.remove(id);
            }
        } else {
            if !preserved && entry.attribute("Type").is_none() {
                untyped.insert(id);
            }
            definitions
                .by_id
                .insert(id.to_owned(), definitions.fields.len());
            definitions.fields.push(field);
        }
    }
    assign_native_ids(&mut definitions.fields);
    definitions
}

fn setting<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute(name).or_else(|| text(node, name))
}

fn yes(value: &str) -> bool {
    value.eq_ignore_ascii_case("Yes")
}

fn rgb(raw: &str) -> Option<[u8; 3]> {
    let mut components = raw.split(' ');
    let mut rgb = [0; 3];
    for channel in &mut rgb {
        let value = components.next()?.parse::<f32>().ok()?;
        if !(0.0..=1.0).contains(&value) {
            return None;
        }
        *channel = (value * 255.0).round() as u8;
    }
    components.next().is_none().then_some(rgb)
}

fn checked(value: &str) -> bool {
    ["Yes", "True", "On", "1"]
        .iter()
        .any(|alias| value.eq_ignore_ascii_case(alias))
}

fn assign_native_ids(fields: &mut [FieldDefinition]) {
    // Allocate valid UUIDs first so an opaque or numeric ID cannot take their place.
    let mut used = HashSet::new();
    let ids = fields
        .iter()
        .map(|field| {
            field
                .scrivener_id
                .as_deref()
                .and_then(|id| Uuid::parse_str(id).ok())
                .filter(|id| used.insert(*id))
        })
        .collect::<Vec<_>>();
    for (field, uuid) in fields.iter_mut().zip(ids) {
        field.id = uuid.unwrap_or_else(|| {
            let source = field.scrivener_id.as_deref().expect("imported field ID");
            if let Some(id) = numeric_identity(source).filter(|id| used.insert(*id)) {
                return id;
            }
            for counter in 0u64.. {
                let mut hash = Sha256::new();
                hash.update(b"Scribbler Scrivener custom field");
                hash.update(counter.to_be_bytes());
                hash.update(source.as_bytes());
                let digest = hash.finalize();
                let mut bytes = [0; 16];
                bytes.copy_from_slice(&digest[..16]);
                let id = uuid::Builder::from_custom_bytes(bytes).into_uuid();
                if used.insert(id) {
                    return id;
                }
            }
            unreachable!("metadata identity allocation exhausted")
        });
    }
}

fn numeric_identity(raw: &str) -> Option<Uuid> {
    let number = raw.parse::<u64>().ok()?;
    // Native metadata identities are UUIDs. Keep numeric source IDs stable across imports.
    Some(Uuid::from_u128(
        0x73637269766d6574_0000000000000000 | u128::from(number),
    ))
}

fn direct_text(node: Node<'_, '_>) -> Option<String> {
    let mut parts = node
        .children()
        .filter(|part| part.is_text())
        .filter_map(|part| part.text());
    let mut value = parts.next()?.to_owned();
    value.extend(parts);
    Some(value)
}

fn element_value(node: Node<'_, '_>) -> String {
    direct_text(node).unwrap_or_default()
}

#[cfg(test)]
mod tests;
