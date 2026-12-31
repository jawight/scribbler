use super::Preferences;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    fs::File,
    io::{self, BufReader},
    path::Path,
};

const MAX_SETTINGS_BYTES: u64 = 4 * 1024 * 1024;
const NULL_VALUE: &[u8] = b"Scribbler Settings Null";

/// Workspace state and user-created data do not travel with application settings.
const PROFILE_STATE: &[&str] = &[
    "settings_presets",
    "appearance_themes",
    "session",
    "sessions",
    "recent_projects",
    "tutorial_copy",
    "layouts",
    "scratch",
    "reference_panels",
    "copyholders",
    "inspector_bookmark_selections",
    "last_reference_panel_size",
    "last_reference_bookmark_panel_size",
    "formatting_find_position",
    "restore_override",
    "suppress_collection_storage_notice",
    "suppress_draft_media_warning",
    "suppress_document_merge_warning",
];

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SettingsSnapshot(Map<String, Value>);

impl SettingsSnapshot {
    pub fn current(preferences: &Preferences) -> io::Result<Self> {
        // Exclude saved presets and themes so snapshots never contain user libraries.
        let profile = Preferences {
            settings_presets: Default::default(),
            appearance_themes: Default::default(),
            ..preferences.clone()
        };
        let mut settings = profile_values(&profile)?;
        for key in PROFILE_STATE {
            settings.remove(*key);
        }

        // The profile omits these defaults for backward compatibility. A full
        // snapshot must still be able to restore them.
        for key in [
            "project_search_fields",
            "project_search_options",
            "correct_spelling_as_you_type",
            "kindle_converter",
        ] {
            settings.entry(key).or_insert(Value::Null);
        }
        for key in ["project_search_find_duplicates", "compile_open_rtfd"] {
            settings.entry(key).or_insert(Value::Bool(false));
        }
        settings
            .entry("compile_viewers")
            .or_insert_with(|| Value::Object(Map::new()));

        if let Some(Value::Object(page)) = settings.get_mut("page_view") {
            for key in [
                "background",
                "paper_color",
                "reference_background",
                "reference_paper_color",
                "fixed_width_background",
            ] {
                page.entry(key).or_insert(Value::Null);
            }
        }
        if let Some(Value::Object(replace)) = settings.get_mut("project_replace") {
            replace.remove("skip_warning");
        }
        Ok(Self(settings))
    }

    pub fn applied_to(&self, preferences: &Preferences) -> io::Result<Preferences> {
        let profile = Preferences {
            settings_presets: Default::default(),
            appearance_themes: Default::default(),
            ..preferences.clone()
        };
        let mut values = profile_values(&profile)?;
        overlay(&mut values, &self.0);
        let mut updated: Preferences =
            serde_json::from_value(Value::Object(values)).map_err(io::Error::other)?;
        updated.project_replace.skip_warning = preferences.project_replace.skip_warning;
        updated
            .settings_presets
            .clone_from(&preferences.settings_presets);
        updated
            .appearance_themes
            .clone_from(&preferences.appearance_themes);
        Ok(updated)
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let dictionary = to_plist(&Value::Object(self.0.clone()));
        let mut bytes = Vec::new();
        dictionary
            .to_writer_xml(&mut bytes)
            .map_err(io::Error::other)?;
        crate::writing::write_output(&bytes, path)
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let metadata = path.metadata()?;
        if !metadata.is_file() || metadata.len() > MAX_SETTINGS_BYTES {
            return Err(invalid("Choose a settings file no larger than 4 MiB."));
        }
        let reader = plist::stream::Reader::new(BufReader::new(File::open(path)?));
        let dictionary =
            crate::interchange::bounded_plist::read_dictionary(reader, MAX_SETTINGS_BYTES)
                .ok_or_else(|| {
                    invalid("The settings file is not a readable property-list dictionary.")
                })?;
        let supported = Self::current(&Preferences::default())?;
        let mut settings = Map::new();
        for (key, value) in dictionary {
            if supported.0.contains_key(&key) {
                settings.insert(key, from_plist(value)?);
            }
        }
        Ok(Self(settings))
    }
}

fn overlay(current: &mut Map<String, Value>, updates: &Map<String, Value>) {
    for (key, incoming) in updates {
        if PROFILE_STATE.contains(&key.as_str()) {
            continue;
        }
        match (key.as_str(), incoming, current.get_mut(key)) {
            // Viewer mappings are a single collection, and template choices are
            // complete enum values. An empty map or a new variant replaces them.
            (key, Value::Object(incoming), Some(Value::Object(previous)))
                if !matches!(key, "compile_viewers" | "choice") =>
            {
                overlay(previous, incoming)
            }
            _ => {
                current.insert(key.clone(), incoming.clone());
            }
        }
    }
}

fn profile_values(preferences: &Preferences) -> io::Result<Map<String, Value>> {
    match serde_json::to_value(preferences).map_err(io::Error::other)? {
        Value::Object(values) => Ok(values),
        _ => Err(invalid(
            "Application settings must be represented by a dictionary.",
        )),
    }
}

fn to_plist(value: &Value) -> plist::Value {
    match value {
        Value::Null => plist::Value::Data(NULL_VALUE.to_vec()),
        Value::Bool(value) => plist::Value::Boolean(*value),
        Value::Number(value) => {
            if let Some(value) = value.as_i64() {
                plist::Value::Integer(value.into())
            } else if let Some(value) = value.as_u64() {
                plist::Value::Integer(value.into())
            } else {
                plist::Value::Real(value.as_f64().expect("JSON numbers are finite"))
            }
        }
        Value::String(value) => plist::Value::String(value.clone()),
        Value::Array(values) => plist::Value::Array(values.iter().map(to_plist).collect()),
        Value::Object(values) => plist::Value::Dictionary(
            values
                .iter()
                .map(|(key, value)| (key.clone(), to_plist(value)))
                .collect(),
        ),
    }
}

fn from_plist(value: plist::Value) -> io::Result<Value> {
    Ok(match value {
        plist::Value::Data(value) if value == NULL_VALUE => Value::Null,
        plist::Value::Boolean(value) => Value::Bool(value),
        plist::Value::Integer(value) => {
            if let Some(value) = value.as_signed() {
                value.into()
            } else {
                value
                    .as_unsigned()
                    .expect("property-list integers are signed or unsigned")
                    .into()
            }
        }
        plist::Value::Real(value) => serde_json::Number::from_f64(value)
            .ok_or_else(|| invalid("A setting contains a non-finite number."))?
            .into(),
        plist::Value::String(value) => Value::String(value),
        plist::Value::Array(values) => Value::Array(
            values
                .into_iter()
                .map(from_plist)
                .collect::<io::Result<_>>()?,
        ),
        plist::Value::Dictionary(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| Ok((key, from_plist(value)?)))
                .collect::<io::Result<_>>()?,
        ),
        _ => return Err(invalid("A setting has an unsupported property-list type.")),
    })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
