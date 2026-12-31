pub(crate) mod custom_date;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::project::{Item, Kind, Project, parent_of};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StoryType {
    Note,
    #[serde(alias = "character")]
    Person,
    Place,
    Thing,
}

impl StoryType {
    pub const ALL: [Self; 4] = [Self::Note, Self::Person, Self::Place, Self::Thing];

    pub fn name(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Person => "Person",
            Self::Place => "Place",
            Self::Thing => "Thing",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Choice {
    pub id: Uuid,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
}

impl Choice {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            color: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    #[default]
    Text,
    Checkbox,
    Date,
    List,
}

impl FieldKind {
    pub const ALL: [Self; 4] = [Self::Text, Self::Checkbox, Self::Date, Self::List];

    pub fn title(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Checkbox => "Checkbox",
            Self::Date => "Date",
            Self::List => "List",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomDateTimezone {
    #[default]
    Local,
    Utc,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomDateDisplay {
    #[default]
    Numeric,
    NamedMonth,
}

impl CustomDateDisplay {
    pub fn display(self, stored: &str) -> Option<String> {
        use time::{Date, macros::format_description};

        let date = Date::parse(
            stored.get(..10)?,
            format_description!("[year]-[month]-[day]"),
        )
        .ok()?;
        match self {
            Self::Numeric => Some(date.to_string()),
            Self::NamedMonth => Some(format!("{} {}, {}", date.month(), date.day(), date.year())),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomTextAlignment {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct CustomTextDisplay {
    pub wraps: bool,
    pub alignment: CustomTextAlignment,
    pub color: Option<[u8; 3]>,
}

impl CustomTextDisplay {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomDatePreset {
    #[default]
    Short,
    Medium,
    Long,
    Full,
    ShortWithTime,
    MediumWithTime,
    LongWithTime,
    FullWithTime,
    TimeOnly,
    Custom,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct CustomDateSettings {
    pub preset: CustomDatePreset,
    pub floating: bool,
    pub format: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FieldDefinition {
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrivener_id: Option<String>,
    pub name: String,
    pub kind: FieldKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_type: Option<StoryType>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Choice>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tick_by_default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub none_caption: Option<String>,
    #[serde(default)]
    pub date_timezone: CustomDateTimezone,
    #[serde(default)]
    pub date_display: CustomDateDisplay,
    #[serde(default, skip_serializing_if = "CustomTextDisplay::is_default")]
    pub text_display: CustomTextDisplay,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_settings: Option<CustomDateSettings>,
}

impl FieldDefinition {
    pub fn new(name: impl Into<String>, kind: FieldKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            scrivener_id: None,
            name: name.into(),
            kind,
            story_type: None,
            options: Vec::new(),
            tick_by_default: false,
            none_caption: None,
            date_timezone: CustomDateTimezone::default(),
            date_display: CustomDateDisplay::default(),
            text_display: CustomTextDisplay::default(),
            date_settings: None,
        }
    }

    pub fn formatted_date(&self, stored: &str) -> Option<String> {
        match &self.date_settings {
            Some(settings) => custom_date::display(stored, self.date_timezone, settings),
            None if self.date_display == CustomDateDisplay::NamedMonth => {
                self.date_display.display(stored)
            }
            None => None,
        }
    }

    pub fn valid_date_input(date: &str) -> bool {
        custom_date::parse(date).is_some()
    }

    pub fn checked(&self, value: Option<&FieldValue>) -> bool {
        match value {
            Some(FieldValue::Checkbox(checked)) => *checked,
            _ => self.tick_by_default,
        }
    }

    pub fn assigned_caption(&self, value: Option<&FieldValue>) -> Option<&str> {
        match value {
            Some(FieldValue::List(id)) => choice_name(&self.options, Some(*id)),
            _ => None,
        }
    }

    pub(crate) fn accepts(&self, value: &FieldValue) -> bool {
        match (self.kind, value) {
            (FieldKind::Text, FieldValue::Text(_))
            | (FieldKind::Checkbox, FieldValue::Checkbox(_)) => true,
            (FieldKind::Date, FieldValue::Date(date)) => Self::valid_date_input(date),
            (FieldKind::List, FieldValue::List(id)) => {
                self.options.iter().any(|option| option.id == *id)
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum FieldValue {
    Text(String),
    Checkbox(bool),
    Date(String),
    List(Uuid),
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ItemMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story_type: Option<StoryType>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub story_category: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub story_books: Vec<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_section: Option<Uuid>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<Uuid, FieldValue>,
}

impl ItemMetadata {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn set(&mut self, field: &FieldDefinition, value: Option<FieldValue>) -> bool {
        match value {
            Some(value) if field.accepts(&value) => {
                if self.custom.get(&field.id) == Some(&value) {
                    false
                } else {
                    self.custom.insert(field.id, value);
                    true
                }
            }
            Some(_) => false,
            None => self.custom.remove(&field.id).is_some(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SectionDefaults {
    pub group: Option<Uuid>,
    pub top_level_text: Option<Uuid>,
    pub nested_text: Option<Uuid>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ProjectMetadata {
    #[serde(skip_serializing_if = "default_status_field")]
    pub status_field_name: String,
    pub labels: Vec<Choice>,
    pub statuses: Vec<Choice>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub story_categories: Vec<Choice>,
    pub sections: Vec<Choice>,
    pub fields: Vec<FieldDefinition>,
    pub section_defaults: SectionDefaults,
}

fn default_status_field(name: &str) -> bool {
    name == "Status"
}

impl Default for ProjectMetadata {
    fn default() -> Self {
        Self {
            status_field_name: "Status".into(),
            labels: Vec::new(),
            statuses: Vec::new(),
            story_categories: Vec::new(),
            sections: Vec::new(),
            fields: Vec::new(),
            section_defaults: Default::default(),
        }
    }
}

impl ProjectMetadata {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn remap_copied_item(
        &mut self,
        source: &Self,
        item: &mut Item,
        import_definitions: bool,
    ) {
        item.metadata.label = import_choice(
            &mut self.labels,
            &source.labels,
            item.metadata.label,
            item.label.as_deref(),
        );
        item.metadata.status = import_choice(
            &mut self.statuses,
            &source.statuses,
            item.metadata.status,
            item.status.as_deref(),
        );
        let mut remap_section = |section| {
            if import_definitions {
                import_choice(&mut self.sections, &source.sections, section, None)
            } else {
                choice_name(&source.sections, section)
                    .and_then(|name| self.sections.iter().find(|choice| choice.name == name))
                    .map(|choice| choice.id)
            }
        };
        item.metadata.section = remap_section(item.metadata.section);
        item.metadata.child_section = remap_section(item.metadata.child_section);

        for (id, value) in std::mem::take(&mut item.metadata.custom) {
            let Some(original) = source.fields.iter().find(|field| field.id == id) else {
                continue;
            };
            let index = match self
                .fields
                .iter()
                .position(|field| field.name == original.name && field.kind == original.kind)
            {
                Some(index) => index,
                None if import_definitions => {
                    let mut field = FieldDefinition::new(&original.name, original.kind);
                    field.story_type = original.story_type;
                    field.tick_by_default = original.tick_by_default;
                    field.none_caption.clone_from(&original.none_caption);
                    field.date_timezone = original.date_timezone;
                    field.date_display = original.date_display;
                    field.text_display.clone_from(&original.text_display);
                    field.date_settings.clone_from(&original.date_settings);
                    self.fields.push(field);
                    self.fields.len() - 1
                }
                None => continue,
            };
            let destination = &mut self.fields[index];
            let value = match value {
                FieldValue::List(option) => {
                    let Some(option) = import_choice(
                        &mut destination.options,
                        &original.options,
                        Some(option),
                        None,
                    ) else {
                        continue;
                    };
                    FieldValue::List(option)
                }
                value => value,
            };
            item.metadata.set(destination, Some(value));
        }
        for child in &mut item.children {
            self.remap_copied_item(source, child, import_definitions);
        }
    }

    pub fn label_name<'a>(&'a self, item: &'a Item) -> Option<&'a str> {
        choice_name(&self.labels, item.metadata.label).or(item.label.as_deref())
    }

    pub fn status_name<'a>(&'a self, item: &'a Item) -> Option<&'a str> {
        choice_name(&self.statuses, item.metadata.status).or(item.status.as_deref())
    }
}

fn import_choice(
    destination: &mut Vec<Choice>,
    source: &[Choice],
    id: Option<Uuid>,
    legacy_name: Option<&str>,
) -> Option<Uuid> {
    let original = source.iter().find(|choice| Some(choice.id) == id);
    let name = original
        .map(|choice| choice.name.as_str())
        .or(legacy_name)?;
    if let Some(existing) = destination.iter().find(|choice| choice.name == name) {
        return Some(existing.id);
    }
    let mut choice = Choice::new(name);
    choice.color = original.and_then(|choice| choice.color);
    let id = choice.id;
    destination.push(choice);
    Some(id)
}

impl Project {
    /// Resolve inherited section defaults, preferring the nearest ancestor.
    pub fn inherited_section(&self, id: Uuid) -> Option<Uuid> {
        let item = self.get(id)?;
        let parent = parent_of(&self.items, id);
        let ancestors = std::iter::successors(parent, |parent| parent_of(&self.items, parent.id));
        for ancestor in ancestors {
            if let Some(section) = ancestor.metadata.child_section
                && choice_name(&self.metadata.sections, Some(section)).is_some()
            {
                return Some(section);
            }
        }

        let defaults = &self.metadata.section_defaults;
        match item.kind {
            Kind::Text => {
                if parent.is_some_and(|parent| matches!(parent.kind, Kind::Folder | Kind::Text)) {
                    defaults
                        .nested_text
                        .filter(|section| {
                            choice_name(&self.metadata.sections, Some(*section)).is_some()
                        })
                        .or(defaults.top_level_text)
                } else {
                    defaults.top_level_text
                }
            }
            _ => defaults.group,
        }
    }

    pub fn effective_section(&self, id: Uuid) -> Option<Uuid> {
        let item = self.get(id)?;
        item.metadata
            .section
            .filter(|section| choice_name(&self.metadata.sections, Some(*section)).is_some())
            .or_else(|| self.inherited_section(id))
    }

    pub fn section_name(&self, id: Uuid) -> Option<&str> {
        choice_name(&self.metadata.sections, self.effective_section(id))
    }
}

pub fn choice_name(choices: &[Choice], id: Option<Uuid>) -> Option<&str> {
    let id = id?;
    choices
        .iter()
        .find(|choice| choice.id == id)
        .map(|choice| choice.name.as_str())
}

pub fn valid_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let digit = |index: usize| bytes[index].is_ascii_digit();
    if ![0, 1, 2, 3, 5, 6, 8, 9].into_iter().all(digit) {
        return false;
    }
    let year = date[..4].parse::<u16>().unwrap_or_default();
    let month = date[5..7].parse::<u8>().unwrap_or_default();
    let day = date[8..10].parse::<u8>().unwrap_or_default();
    let days = match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    year > 0 && (1..=days).contains(&day)
}

pub fn item_label_color(labels: &[Choice], item: &Item) -> Option<[u8; 3]> {
    labels
        .iter()
        .find(|label| Some(label.id) == item.metadata.label)
        .or_else(|| {
            let name = item.label.as_deref()?;
            labels.iter().find(|label| label.name == name)
        })
        .and_then(|label| label.color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_choice_survives_rename_and_project_reopen() {
        let mut project = Project::new("Example");
        let mut field = FieldDefinition::new("Perspective", FieldKind::List);
        field.options = vec![Choice::new("First person"), Choice::new("Third person")];
        let option = field.options[1].id;
        let item = &mut project.items[0].children[0];
        assert!(
            !item
                .metadata
                .set(&field, Some(FieldValue::List(Uuid::new_v4())))
        );
        assert!(item.metadata.set(&field, Some(FieldValue::List(option))));
        field.options[1].name = "Third-person limited".into();
        let field_id = field.id;
        project.metadata.fields.push(field);

        let reopened: Project =
            serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
        assert_eq!(
            reopened.items[0].children[0].metadata.custom.get(&field_id),
            Some(&FieldValue::List(option))
        );
        assert_eq!(
            choice_name(&reopened.metadata.fields[0].options, Some(option)),
            Some("Third-person limited")
        );
    }

    #[test]
    fn explicit_section_takes_precedence_over_structure() {
        let mut project = Project::new("Example");
        let first = project.items[0].children[0].id;
        let chapter = Choice::new("Chapter");
        let interlude = Choice::new("Interlude");
        project.metadata.section_defaults.top_level_text = Some(chapter.id);
        let explicit = interlude.id;
        project.metadata.sections = vec![chapter, interlude];
        assert_eq!(project.section_name(first), Some("Chapter"));
        project.get_mut(first).unwrap().metadata.section = Some(explicit);
        assert_eq!(project.section_name(first), Some("Interlude"));
        project.get_mut(first).unwrap().metadata.section = None;
        assert_eq!(project.section_name(first), Some("Chapter"));
    }

    #[test]
    fn date_values_reject_invalid_calendar_dates() {
        let mut item = ItemMetadata::default();
        let field = FieldDefinition::new("Deadline", FieldKind::Date);
        for invalid in [
            "2025-02-29",
            "2100-02-29",
            "2024-00-10",
            "2024-01-00",
            "2024-1-01",
            "0000-01-01",
        ] {
            assert!(!item.set(&field, Some(FieldValue::Date(invalid.into()))));
        }
        assert!(item.set(&field, Some(FieldValue::Date("2024-02-29".into()))));
    }
}

#[cfg(test)]
mod copy_tests {
    use super::*;

    #[test]
    fn copy_matches_destination_definitions_and_imports_missing_choices() {
        let mut original = ProjectMetadata::default();
        let mut destination = ProjectMetadata::default();
        let mut item = Item::new("Scene", Kind::Text);

        let mut label = Choice::new("Scene");
        label.color = Some([1, 2, 3]);
        item.metadata.label = Some(label.id);
        original.labels.push(label);
        original.sections.push(Choice::new("Chapter"));
        item.metadata.section = Some(original.sections[0].id);
        destination.sections.push(Choice::new("Chapter"));

        let mut plot = FieldDefinition::new("Plot", FieldKind::List);
        plot.options.push(Choice::new("Main"));
        item.metadata
            .set(&plot, Some(FieldValue::List(plot.options[0].id)));
        original.fields.push(plot);
        let obsolete = FieldDefinition::new("Obsolete", FieldKind::Checkbox);
        item.metadata
            .set(&obsolete, Some(FieldValue::Checkbox(true)));
        original.fields.push(obsolete);
        destination
            .fields
            .push(FieldDefinition::new("Plot", FieldKind::List));
        destination
            .fields
            .push(FieldDefinition::new("Obsolete", FieldKind::Text));

        destination.remap_copied_item(&original, &mut item, false);

        assert_eq!(item.metadata.label, Some(destination.labels[0].id));
        assert_ne!(destination.labels[0].id, original.labels[0].id);
        assert_eq!(destination.labels[0].color, Some([1, 2, 3]));
        assert_eq!(item.metadata.section, Some(destination.sections[0].id));
        let plot = &destination.fields[0];
        assert_eq!(plot.options[0].name, "Main");
        assert_ne!(plot.options[0].id, original.fields[0].options[0].id);
        assert_eq!(
            item.metadata.custom,
            BTreeMap::from([(plot.id, FieldValue::List(plot.options[0].id))])
        );
    }
}
