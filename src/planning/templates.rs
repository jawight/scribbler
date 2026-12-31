//! Portable snapshots of planning structures and field definitions.

use std::{collections::HashMap, fs::File, io::Read, path::Path};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    metadata::{FieldDefinition, FieldKind},
    writing,
};

use super::{
    BibleField, PlanColor, Plotline, RecordKind, Scene, SceneField, StoryBible, Timeline, Unit,
};

pub const EXTENSION: &str = "scribbler-template";

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    version: u32,
    pub name: String,
    pub content: Content,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Content {
    Plot(Timeline),
    SceneFields(Vec<SceneField>),
    CharacterFields(Vec<BibleField>),
}

impl Template {
    fn new(name: String, content: Content) -> Self {
        Self {
            version: VERSION,
            name,
            content,
        }
    }

    pub fn plot(name: String, timeline: &Timeline) -> Self {
        let mut snapshot = timeline.clone();
        for scene in &mut snapshot.scenes {
            scene.manuscript = None;
            scene.bible_links.clear();
            scene.reference_documents.clear();
        }
        Self::new(name, Content::Plot(snapshot))
    }

    pub fn scene_fields(name: String, timeline: &Timeline) -> Self {
        Self::new(name, Content::SceneFields(timeline.fields.clone()))
    }

    pub fn character_fields(name: String, bible: &StoryBible) -> Self {
        Self::new(
            name,
            Content::CharacterFields(bible.fields_for(RecordKind::Character).cloned().collect()),
        )
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!(
                "Unsupported story template version {}.",
                self.version
            ));
        }
        if self.name.trim().is_empty() {
            return Err("Give the template a name.".into());
        }
        match &self.content {
            Content::Plot(timeline) => {
                timeline.validate()?;
                if timeline
                    .scenes
                    .iter()
                    .any(|scene| scene.manuscript.is_some() || !scene.bible_links.is_empty() || !scene.reference_documents.is_empty())
                {
                    return Err("A portable plot template cannot include project links.".into());
                }
            }
            Content::SceneFields(fields) => {
                if fields.is_empty() {
                    return Err("A scene field template needs at least one field.".into());
                }
                Timeline {
                    fields: fields.clone(),
                    ..Timeline::new()
                }
                .validate()?;
            }
            Content::CharacterFields(fields) => {
                if fields.is_empty()
                    || fields
                        .iter()
                        .any(|field| field.record_kind != RecordKind::Character)
                {
                    return Err("A character field template needs character fields.".into());
                }
                StoryBible {
                    fields: fields.clone(),
                    ..StoryBible::default()
                }
                .validate()?;
            }
        }
        Ok(())
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err("The story template exceeds 16 MB.".into());
        }
        let template: Self = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Invalid story template. {error}"))?;
        template.validate()?;
        Ok(template)
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let data = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        if data.len() as u64 > MAX_FILE_BYTES {
            return Err("The story template exceeds 16 MB.".into());
        }
        writing::write_output(&data, path).map_err(|error| error.to_string())
    }

    /// Build the new value off to the side so a field conflict leaves the plan untouched.
    pub fn apply(
        &self,
        timeline: &mut Option<Timeline>,
        bible: &mut StoryBible,
    ) -> Result<(), String> {
        self.validate()?;
        match &self.content {
            Content::Plot(source) => {
                let mut destination = timeline.clone().unwrap_or_else(|| Timeline {
                    unit_label: source.unit_label.clone(),
                    units: Vec::new(),
                    plotlines: Vec::new(),
                    scenes: Vec::new(),
                    fields: Vec::new(),
                });
                let fields = merge_scene_fields(&mut destination.fields, &source.fields)?;
                let mut units = HashMap::new();
                for (index, unit) in source.units.iter().enumerate() {
                    let id = Uuid::new_v4();
                    let title =
                        if unit.title.is_empty() && source.unit_label != destination.unit_label {
                            source.unit_title(index)
                        } else {
                            unit.title.clone()
                        };
                    units.insert(unit.id, id);
                    destination.units.push(Unit { id, title });
                }
                let mut lines = HashMap::new();
                for line in &source.plotlines {
                    let id = Uuid::new_v4();
                    lines.insert(line.id, id);
                    destination.plotlines.push(Plotline { id, ..line.clone() });
                }
                destination.scenes.extend(source.scenes.iter().map(|scene| {
                    Scene {
                        id: Uuid::new_v4(),
                        unit: units[&scene.unit],
                        plotline: lines[&scene.plotline],
                        attributes: scene
                            .attributes
                            .iter()
                            .map(|(id, value)| (fields[id], value.clone()))
                            .collect(),
                        ..scene.clone()
                    }
                }));
                destination.validate()?;
                *timeline = Some(destination);
            }
            Content::SceneFields(fields) => {
                let mut destination = timeline.clone().unwrap_or_default();
                merge_scene_fields(&mut destination.fields, fields)?;
                destination.validate()?;
                *timeline = Some(destination);
            }
            Content::CharacterFields(fields) => {
                let mut destination = bible.clone();
                for field in fields {
                    let name = &field.definition.name;
                    if let Some(existing) =
                        destination
                            .fields_for(RecordKind::Character)
                            .find(|existing| {
                                existing
                                    .definition
                                    .name
                                    .trim()
                                    .eq_ignore_ascii_case(name.trim())
                            })
                    {
                        if existing.definition.kind != field.definition.kind
                            || existing.paragraph != field.paragraph
                        {
                            return Err(field_conflict(name));
                        }
                        continue;
                    }
                    let mut copy = field.clone();
                    copy.definition.id = Uuid::new_v4();
                    copy.definition.scrivener_id = None;
                    for choice in &mut copy.definition.options {
                        choice.id = Uuid::new_v4();
                    }
                    destination.fields.push(copy);
                }
                destination.validate()?;
                *bible = destination;
            }
        }
        Ok(())
    }
}

fn field_conflict(name: &str) -> String {
    format!("The field “{name}” already exists with a different type.")
}

fn merge_scene_fields(
    destination: &mut Vec<SceneField>,
    source: &[SceneField],
) -> Result<HashMap<Uuid, Uuid>, String> {
    let mut ids = HashMap::new();
    for field in source {
        let name = field.name.trim().to_lowercase();
        let id = if let Some(existing) = destination
            .iter()
            .find(|existing| existing.name.trim().to_lowercase() == name)
        {
            if existing.paragraph != field.paragraph {
                return Err(field_conflict(&field.name));
            }
            existing.id
        } else {
            let id = Uuid::new_v4();
            destination.push(SceneField {
                id,
                ..field.clone()
            });
            id
        };
        ids.insert(field.id, id);
    }
    Ok(ids)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Starter {
    LastFerry,
    RippleEffect,
    BorrowedName,
}

impl Starter {
    pub const ALL: [Self; 3] = [Self::LastFerry, Self::RippleEffect, Self::BorrowedName];

    pub fn name(self) -> &'static str {
        match self {
            Self::LastFerry => "The Last Ferry",
            Self::RippleEffect => "Ripple Effect",
            Self::BorrowedName => "Borrowed Name",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::LastFerry => {
                "A three-beat plot about a missing passenger and the cost of going back."
            }
            Self::RippleEffect => {
                "Scene fields for a choice and the consequence that reaches someone else."
            }
            Self::BorrowedName => {
                "Character fields for a public promise and a concealed obligation."
            }
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Self::LastFerry => "Plot",
            Self::RippleEffect => "Scene Fields",
            Self::BorrowedName => "Character Fields",
        }
    }

    pub fn template(self) -> Template {
        let content = match self {
            Self::LastFerry => Content::Plot(last_ferry()),
            Self::RippleEffect => Content::SceneFields(
                [
                    ("Choice at the crossing", false),
                    ("Who bears the consequence?", true),
                ]
                .into_iter()
                .map(|(name, paragraph)| SceneField {
                    id: Uuid::new_v4(),
                    name: name.into(),
                    paragraph,
                })
                .collect(),
            ),
            Self::BorrowedName => Content::CharacterFields(
                [
                    ("Promise made aloud", false),
                    ("Obligation kept quiet", true),
                ]
                .into_iter()
                .map(|(name, paragraph)| BibleField {
                    record_kind: RecordKind::Character,
                    definition: FieldDefinition::new(name, FieldKind::Text),
                    paragraph,
                })
                .collect(),
            ),
        };
        Template::new(self.name().into(), content)
    }
}

fn last_ferry() -> Timeline {
    let units: Vec<_> = ["Departure", "Against the Current", "The Return"]
        .into_iter()
        .map(|title| Unit {
            title: title.into(),
            ..Unit::default()
        })
        .collect();
    let plotlines: Vec<_> = [
        ("Passenger count", PlanColor::Teal),
        ("Family debt", PlanColor::Ochre),
    ]
    .into_iter()
    .map(|(title, color)| Plotline {
        id: Uuid::new_v4(),
        title: title.into(),
        color,
    })
    .collect();
    let scenes = [
        (0, 0, "An empty coat", "The deckhand finds a soaked coat over a warm seat. Who checked the ticket?"),
        (1, 0, "The other landing", "A signal lamp flashes from the abandoned landing. Who knows the old reply?"),
        (1, 1, "The unpaid fare", "The captain recognizes the signal and refuses to turn. What would the return expose?"),
        (2, 0, "One extra ticket", "The deckhand punches a ticket that changes the passenger count. Who accepts the explanation?"),
    ]
    .into_iter()
    .map(|(unit, line, title, description)| Scene {
        title: title.into(),
        description: description.into(),
        ..Scene::new(units[unit].id, plotlines[line].id)
    })
    .collect();
    Timeline {
        unit_label: "Beat".into(),
        units,
        plotlines,
        scenes,
        fields: Vec::new(),
    }
}

#[cfg(test)]
mod tests;
