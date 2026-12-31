//! Shared story records and their planning-only metadata.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    metadata::{Choice, FieldDefinition, FieldKind, FieldValue},
    rich_text::InlineImage,
};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoryBible {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub records: Vec<BibleRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<Choice>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<BibleField>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    #[default]
    Character,
    Place,
    Note,
    Tag,
}

impl RecordKind {
    pub const ALL: [Self; 4] = [Self::Character, Self::Place, Self::Note, Self::Tag];

    pub fn singular(self) -> &'static str {
        match self {
            Self::Character => "Character",
            Self::Place => "Place",
            Self::Note => "Note",
            Self::Tag => "Tag",
        }
    }

    pub fn plural(self) -> &'static str {
        match self {
            Self::Character => "Characters",
            Self::Place => "Places",
            Self::Note => "Notes",
            Self::Tag => "Tags",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BibleRecord {
    pub id: Uuid,
    pub kind: RecordKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub books: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<Uuid, FieldValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<InlineImage>,
}

impl BibleRecord {
    pub fn new(kind: RecordKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind,
            name: String::new(),
            description: String::new(),
            category: None,
            tags: Vec::new(),
            books: Vec::new(),
            values: BTreeMap::new(),
            image: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BibleField {
    pub record_kind: RecordKind,
    pub definition: FieldDefinition,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paragraph: bool,
}

impl StoryBible {
    pub fn is_empty(&self) -> bool {
        self.records.is_empty() && self.categories.is_empty() && self.fields.is_empty()
    }

    pub fn record(&self, id: Uuid) -> Option<&BibleRecord> {
        self.records.iter().find(|record| record.id == id)
    }

    pub fn fields_for(&self, kind: RecordKind) -> impl Iterator<Item = &BibleField> {
        self.fields
            .iter()
            .filter(move |field| field.record_kind == kind)
    }

    pub fn upsert_record(&mut self, record: BibleRecord) {
        if let Some(existing) = self.records.iter_mut().find(|item| item.id == record.id) {
            *existing = record;
        } else {
            self.records.push(record);
        }
    }

    /// The project removes scene links as part of the same edit.
    pub fn remove_record(&mut self, id: Uuid) {
        self.records.retain(|record| record.id != id);
        for record in &mut self.records {
            record.tags.retain(|tag| *tag != id);
        }
    }

    pub fn remove_category(&mut self, id: Uuid) {
        self.categories.retain(|category| category.id != id);
        for record in &mut self.records {
            if record.category == Some(id) {
                record.category = None;
            }
        }
    }

    pub fn remove_field(&mut self, id: Uuid) {
        self.fields.retain(|field| field.definition.id != id);
        for record in &mut self.records {
            record.values.remove(&id);
        }
    }

    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        let mut records = HashSet::new();
        let mut categories = HashSet::new();
        let mut category_names = HashSet::new();
        let mut fields = HashSet::new();
        if self.categories.iter().any(|category| {
            category.name.trim().is_empty()
                || !categories.insert(category.id)
                || !category_names.insert(category.name.trim().to_lowercase())
        }) || self.fields.iter().any(|field| {
            let definition = &field.definition;
            let mut choices = HashSet::new();
            let mut choice_names = HashSet::new();
            definition.name.trim().is_empty()
                || !fields.insert(definition.id)
                || (field.paragraph && definition.kind != FieldKind::Text)
                || self.fields_for(field.record_kind).any(|other| {
                    definition.id != other.definition.id
                        && definition
                            .name
                            .trim()
                            .eq_ignore_ascii_case(other.definition.name.trim())
                })
                || definition.options.iter().any(|choice| {
                    choice.name.trim().is_empty()
                        || !choices.insert(choice.id)
                        || !choice_names.insert(choice.name.trim().to_lowercase())
                })
        }) || self.records.iter().any(|record| {
            let mut tags = HashSet::new();
            record.name.trim().is_empty()
                || !records.insert(record.id)
                || record
                    .category
                    .is_some_and(|category| !categories.contains(&category))
                || record.tags.iter().any(|id| {
                    record.kind == RecordKind::Tag
                        || !tags.insert(*id)
                        || self
                            .record(*id)
                            .is_none_or(|tag| tag.kind != RecordKind::Tag)
                })
                || record.values.iter().any(|(id, value)| {
                    self.fields_for(record.kind)
                        .find(|field| field.definition.id == *id)
                        .is_none_or(|field| !field.definition.accepts(value))
                })
                || record
                    .image
                    .as_ref()
                    .is_some_and(|image| !super::valid_planning_image(image))
        }) {
            return Err("invalid story bible identifiers, fields or references");
        }
        Ok(())
    }

    pub(crate) fn validate_links(&self, timeline: &super::Timeline) -> Result<(), &'static str> {
        if timeline.scenes.iter().any(|scene| {
            let mut unique = HashSet::new();
            scene
                .bible_links
                .iter()
                .any(|id| !unique.insert(*id) || self.record(*id).is_none())
        }) {
            return Err("invalid scene story bible references");
        }
        Ok(())
    }
}
