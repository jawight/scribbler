//! Planning data independent of the manuscript Binder.

mod bible;
mod series;
pub mod templates;

pub use bible::{BibleField, BibleRecord, RecordKind, StoryBible};
pub use series::{Book, Series, TimelineScope};

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timeline {
    pub unit_label: String,
    pub units: Vec<Unit>,
    pub plotlines: Vec<Plotline>,
    pub scenes: Vec<Scene>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<SceneField>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unit {
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
}

impl Default for Unit {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            title: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plotline {
    pub id: Uuid,
    pub title: String,
    pub color: PlanColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanColor {
    Slate,
    Teal,
    Moss,
    Ochre,
    Plum,
    Rose,
}

impl PlanColor {
    pub const ALL: [Self; 6] = [
        Self::Slate,
        Self::Teal,
        Self::Moss,
        Self::Ochre,
        Self::Plum,
        Self::Rose,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Slate => "Slate",
            Self::Teal => "Teal",
            Self::Moss => "Moss",
            Self::Ochre => "Ochre",
            Self::Plum => "Plum",
            Self::Rose => "Rose",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scene {
    pub id: Uuid,
    pub unit: Uuid,
    pub plotline: Uuid,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<PlanColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manuscript: Option<Uuid>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<Uuid, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bible_links: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reference_documents: Vec<Uuid>,
}

impl Scene {
    pub fn new(unit: Uuid, plotline: Uuid) -> Self {
        Self {
            id: Uuid::new_v4(),
            unit,
            plotline,
            title: String::new(),
            description: String::new(),
            color: None,
            manuscript: None,
            attributes: BTreeMap::new(),
            bible_links: Vec::new(),
            reference_documents: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneField {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub paragraph: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropPosition {
    End,
    Before(Uuid),
    After(Uuid),
}

impl Timeline {
    pub fn new() -> Self {
        Self {
            unit_label: "Chapter".into(),
            units: vec![Unit::default()],
            plotlines: vec![Plotline {
                id: Uuid::new_v4(),
                title: "Main plot".into(),
                color: PlanColor::Teal,
            }],
            scenes: Vec::new(),
            fields: Vec::new(),
        }
    }

    pub fn unit_title(&self, index: usize) -> String {
        let unit = &self.units[index];
        if unit.title.is_empty() {
            format!("{} {}", self.unit_label, index + 1)
        } else {
            unit.title.clone()
        }
    }

    pub fn scene(&self, id: Uuid) -> Option<&Scene> {
        self.scenes.iter().find(|scene| scene.id == id)
    }

    pub fn stack(&self, unit: Uuid, plotline: Uuid) -> impl Iterator<Item = &Scene> {
        self.scenes
            .iter()
            .filter(move |scene| scene.unit == unit && scene.plotline == plotline)
    }

    /// Read a heading one stack rank at a time, following plotline order at each rank.
    pub fn ordered_scenes(&self, unit: Uuid) -> impl Iterator<Item = &Scene> {
        use std::collections::HashMap;

        let lanes: HashMap<_, _> = self
            .plotlines
            .iter()
            .enumerate()
            .map(|(index, line)| (line.id, index))
            .collect();
        let mut ranks = vec![0; lanes.len()];
        let mut scenes: Vec<_> = self
            .scenes
            .iter()
            .filter(|scene| scene.unit == unit)
            .filter_map(|scene| {
                let lane = *lanes.get(&scene.plotline)?;
                let rank = ranks[lane];
                ranks[lane] += 1;
                Some(((rank, lane), scene))
            })
            .collect();
        scenes.sort_unstable_by_key(|(position, _)| *position);
        scenes.into_iter().map(|(_, scene)| scene)
    }

    pub fn move_scene(
        &mut self,
        id: Uuid,
        unit: Uuid,
        plotline: Uuid,
        position: DropPosition,
    ) -> bool {
        let Some(source) = self.scenes.iter().position(|scene| scene.id == id) else {
            return false;
        };
        if !self.units.iter().any(|candidate| candidate.id == unit)
            || !self
                .plotlines
                .iter()
                .any(|candidate| candidate.id == plotline)
        {
            return false;
        }
        let target = match position {
            DropPosition::End => self
                .scenes
                .iter()
                .rposition(|scene| scene.unit == unit && scene.plotline == plotline)
                .map_or(self.scenes.len(), |index| index + 1),
            DropPosition::Before(anchor) | DropPosition::After(anchor) => {
                let Some(index) = self.scenes.iter().position(|scene| {
                    scene.id == anchor && scene.unit == unit && scene.plotline == plotline
                }) else {
                    return false;
                };
                index + usize::from(matches!(position, DropPosition::After(_)))
            }
        };
        let target = target - usize::from(source < target);
        let source_scene = &self.scenes[source];
        if source == target && source_scene.unit == unit && source_scene.plotline == plotline {
            return false;
        }
        let mut scene = self.scenes.remove(source);
        scene.unit = unit;
        scene.plotline = plotline;
        self.scenes.insert(target, scene);
        true
    }

    pub fn detach_bible_record(&mut self, id: Uuid) {
        for scene in &mut self.scenes {
            scene.bible_links.retain(|link| *link != id);
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.unit_label.trim().is_empty() || self.units.is_empty() || self.plotlines.is_empty() {
            return Err("a story timeline requires a heading label, unit and plotline");
        }
        let units: HashSet<_> = self.units.iter().map(|unit| unit.id).collect();
        let plotlines: HashSet<_> = self.plotlines.iter().map(|plotline| plotline.id).collect();
        let fields: HashSet<_> = self.fields.iter().map(|field| field.id).collect();
        let mut scenes = HashSet::new();
        let field_names: HashSet<_> = self
            .fields
            .iter()
            .map(|field| field.name.trim().to_lowercase())
            .collect();
        if units.len() != self.units.len()
            || plotlines.len() != self.plotlines.len()
            || fields.len() != self.fields.len()
            || field_names.len() != self.fields.len()
            || field_names.contains("")
            || self
                .plotlines
                .iter()
                .any(|line| line.title.trim().is_empty())
            || self.scenes.iter().any(|scene| {
                !scenes.insert(scene.id)
                    || !units.contains(&scene.unit)
                    || !plotlines.contains(&scene.plotline)
                    || scene.title.trim().is_empty()
                    || scene.attributes.keys().any(|id| !fields.contains(id))
                    || scene.reference_documents.iter().collect::<HashSet<_>>().len()
                        != scene.reference_documents.len()
            })
        {
            return Err("invalid story timeline labels, identifiers or references");
        }
        // A Binder item can be moved to Trash, later restored, or purged. Keep its UUID
        // here so the UI can report an unavailable link and the user can replace it.
        Ok(())
    }
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new()
    }
}

fn valid_planning_image(image: &crate::rich_text::InlineImage) -> bool {
    use crate::rich_text::{ImageSource, MAX_IMAGE_BYTES};

    match &image.source {
        ImageSource::Embedded(data) => data.len() <= MAX_IMAGE_BYTES.div_ceil(3) * 4,
        ImageSource::Binder(_) | ImageSource::BinderUnavailable(_) => true,
        ImageSource::Linked(_) => false,
    }
}
