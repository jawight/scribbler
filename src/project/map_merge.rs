use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use uuid::Uuid;

use super::{Project, ProjectError};
use crate::{
    handoff_reconciliation::{
        Ancestor, Conflict, Resolutions, Version, planning_merge_ancestor, planning_record_matches,
    },
    maps::{Map, MapPin},
    planning::StoryBible,
};

#[derive(Default)]
pub struct MapMergeReview {
    pub conflicts: Vec<Conflict>,
    pub warnings: Vec<String>,
}

impl Project {
    /// Stage Maps and referenced story records alongside the existing Binder merge.
    pub fn stage_related_merge_review(
        &self,
        source: &Self,
        choices: &Resolutions,
        interrupted: impl FnMut() -> bool,
    ) -> Result<(Self, Option<Uuid>, MapMergeReview), ProjectError> {
        let (mut staged, collection) = self.stage_related_merge(source, interrupted)?;
        let mut merge = Merge {
            choices,
            ancestor: planning_merge_ancestor(self, source).map_err(|_| {
                ProjectError::Invalid("could not verify the shared planning revision")
            })?,
            review: MapMergeReview::default(),
        };
        staged.maps = merge.records(
            "map",
            &self.maps,
            &source.maps,
            |map| map.id,
            |map| map.title.clone(),
            Ancestor::map_digest,
            |merge, local, incoming, name, key| merge.map(local, incoming, name, key),
        );
        let backgrounds: BTreeSet<_> = self
            .maps
            .iter()
            .chain(&source.maps)
            .map(|map| map.background)
            .collect();
        for id in backgrounds {
            let (Some(local), Some(incoming), Some(merged)) =
                (self.get(id), source.get(id), staged.get_mut(id))
            else {
                continue;
            };
            if local.attachments != incoming.attachments {
                merged.attachments = merge.select_background(
                    id,
                    &local.title,
                    &local.attachments,
                    &incoming.attachments,
                );
            }
        }
        staged.review_changed_map_backgrounds(self);
        let dependencies = |project: &Project| {
            let places: BTreeSet<_> = project
                .maps
                .iter()
                .flat_map(|map| &map.pins)
                .filter_map(|pin| pin.place)
                .collect();
            let mut needed = places.clone();
            for record in &project.story_bible.records {
                if places.contains(&record.id) {
                    needed.extend(&record.tags);
                }
            }
            needed
        };
        let needed: BTreeSet<_> = dependencies(self)
            .union(&dependencies(source))
            .copied()
            .collect();
        let deleted = merge.bible(&mut staged.story_bible, &source.story_bible, &needed, self);
        for id in deleted {
            let bible = if self.story_bible.record(id).is_some() {
                &self.story_bible
            } else {
                &source.story_bible
            };
            crate::maps::detach_place(&mut staged.maps, bible, id);
            for timeline in
                staged
                    .timeline
                    .iter_mut()
                    .chain(staged.story_series.iter_mut().flat_map(|series| {
                        series
                            .books
                            .iter_mut()
                            .filter_map(|book| book.timeline.as_mut())
                    }))
            {
                timeline.detach_bible_record(id);
            }
        }
        Ok((staged, collection, merge.review))
    }
}

struct Merge<'a> {
    choices: &'a Resolutions,
    ancestor: Option<&'a Ancestor>,
    review: MapMergeReview,
}

impl Merge<'_> {
    fn select<T: Clone + Eq + Serialize>(
        &mut self,
        key: &str,
        label: &str,
        local: &T,
        incoming: &T,
    ) -> T {
        if local == incoming {
            return local.clone();
        }
        self.review.conflicts.push(Conflict {
            key: key.into(),
            label: label.into(),
            current: preview(local),
            incoming: preview(incoming),
        });
        match self.choices.get(key) {
            Some(Version::Incoming) => incoming.clone(),
            _ => local.clone(),
        }
    }

    fn select_background(
        &mut self,
        id: Uuid,
        title: &str,
        current: &[super::Attachment],
        incoming: &[super::Attachment],
    ) -> Vec<super::Attachment> {
        let key = format!("map-image/{id}/attachments");
        let names = |assets: &[super::Attachment]| {
            assets
                .iter()
                .map(|asset| asset.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        self.review.conflicts.push(Conflict {
            key: key.clone(),
            label: format!("{title} · Map image versions differ"),
            current: names(current),
            incoming: names(incoming),
        });
        match self.choices.get(&key) {
            Some(Version::Incoming) => incoming.to_vec(),
            _ => current.to_vec(),
        }
    }

    fn keep_only<T: Clone + Eq + Serialize>(
        &mut self,
        key: &str,
        name: &str,
        item: &T,
        present_in: Version,
        baseline: Option<&str>,
    ) -> bool {
        let Some(baseline) = baseline else {
            let (missing, present) = match present_in {
                Version::Current => ("incoming", "current"),
                Version::Incoming => ("current", "incoming"),
            };
            self.review.warnings.push(format!(
                "{name} is absent from the {missing} project. Kept the {present} record."
            ));
            return true;
        };
        if planning_record_matches(item, baseline) {
            self.review.warnings.push(format!(
                "{name}: apply the deletion from the shared revision."
            ));
            return false;
        }
        let (local, incoming) = match present_in {
            Version::Current => (Some(item), None),
            Version::Incoming => (None, Some(item)),
        };
        self.select(key, &format!("{name} · Delete or Edit"), &local, &incoming)
            .is_some()
    }

    fn records<T: Clone + Eq + Serialize>(
        &mut self,
        prefix: &str,
        local: &[T],
        incoming: &[T],
        id: impl Fn(&T) -> Uuid,
        name: impl Fn(&T) -> String,
        baseline_for: for<'a> fn(&'a Ancestor, Uuid) -> Option<&'a str>,
        mut both: impl FnMut(&mut Self, &T, &T, &str, &str) -> T,
    ) -> Vec<T> {
        let local_ids: BTreeSet<_> = local.iter().map(&id).collect();
        let incoming_by_id: BTreeMap<_, _> = incoming.iter().map(|item| (id(item), item)).collect();
        let common_local: Vec<_> = local
            .iter()
            .map(&id)
            .filter(|id| incoming_by_id.contains_key(id))
            .collect();
        let common_incoming: Vec<_> = incoming
            .iter()
            .map(&id)
            .filter(|id| local_ids.contains(id))
            .collect();
        let order = self.select(
            &format!("{prefix}/order"),
            &format!("{prefix} order"),
            &common_local,
            &common_incoming,
        );
        let mut result: Vec<_> = local
            .iter()
            .filter_map(|item| {
                let id = id(item);
                let key = format!("{prefix}/{id}");
                let name = name(item);
                if let Some(peer) = incoming_by_id.get(&id) {
                    Some(both(self, item, peer, &name, &key))
                } else {
                    let baseline = self.ancestor.and_then(|base| baseline_for(base, id));
                    self.keep_only(&key, &name, item, Version::Current, baseline)
                        .then(|| item.clone())
                }
            })
            .collect();
        let mut slots = result
            .iter()
            .enumerate()
            .filter_map(|(index, item)| incoming_by_id.contains_key(&id(item)).then_some(index))
            .zip(order)
            .collect::<Vec<_>>();
        for (index, wanted) in slots.drain(..) {
            if let Some(other) = result.iter().position(|item| id(item) == wanted) {
                result.swap(index, other);
            }
        }
        for item in incoming
            .iter()
            .filter(|item| !local_ids.contains(&id(item)))
        {
            let id = id(item);
            let baseline = self.ancestor.and_then(|base| baseline_for(base, id));
            if self.keep_only(
                &format!("{prefix}/{id}"),
                &name(item),
                item,
                Version::Incoming,
                baseline,
            ) {
                result.push(item.clone());
            }
        }
        result
    }

    fn map(&mut self, local: &Map, incoming: &Map, name: &str, key: &str) -> Map {
        let mut map = local.clone();
        map.title = self.select(
            &format!("{key}/title"),
            &format!("{name} · title"),
            &local.title,
            &incoming.title,
        );
        map.background = self.select(
            &format!("{key}/background"),
            &format!("{name} · background"),
            &local.background,
            &incoming.background,
        );
        map.needs_placement_review = if local.background != incoming.background {
            true
        } else {
            self.select(
                &format!("{key}/review"),
                &format!("{name} · placement review"),
                &local.needs_placement_review,
                &incoming.needs_placement_review,
            )
        };
        map.pins = self.records(
            &format!("{key}/pins"),
            &local.pins,
            &incoming.pins,
            |pin| pin.id,
            |pin| pin.label.clone(),
            Ancestor::pin_digest,
            |merge, a, b, title, key| merge.pin(a, b, title, key),
        );
        map
    }

    fn pin(&mut self, local: &MapPin, incoming: &MapPin, name: &str, key: &str) -> MapPin {
        let mut pin = local.clone();
        pin.position = self.select(
            &format!("{key}/position"),
            &format!("{name} · pin position"),
            &local.position,
            &incoming.position,
        );
        (pin.label, pin.place) = self.select(
            &format!("{key}/place"),
            &format!("{name} · name and Place"),
            &(local.label.clone(), local.place),
            &(incoming.label.clone(), incoming.place),
        );
        pin.links = self.select(
            &format!("{key}/links"),
            &format!("{name} · linked content and order"),
            &local.links,
            &incoming.links,
        );
        pin
    }

    fn bible(
        &mut self,
        staged: &mut StoryBible,
        incoming: &StoryBible,
        needed: &BTreeSet<Uuid>,
        destination: &Project,
    ) -> Vec<Uuid> {
        let mut deleted = Vec::new();
        for id in needed {
            let key = format!("bible/{id}");
            let baseline = self.ancestor.and_then(|base| base.bible_digest(*id));
            let mut record = match (staged.record(*id), incoming.record(*id)) {
                (Some(local), Some(peer)) => self.select(
                    &key,
                    &format!("{} · {}", local.kind.singular(), local.name),
                    local,
                    peer,
                ),
                (Some(record), None) | (None, Some(record)) => {
                    let present = if incoming.record(*id).is_some() {
                        Version::Incoming
                    } else {
                        Version::Current
                    };
                    if !self.keep_only(&key, &record.name, record, present, baseline) {
                        deleted.push(*id);
                        continue;
                    }
                    record.clone()
                }
                (None, None) => continue,
            };
            record.books.retain(|id| {
                if destination
                    .planning_books()
                    .iter()
                    .any(|book| book.id == *id)
                {
                    return true;
                }
                self.review.warnings.push(format!(
                    "{}: omitted unavailable book association {id}.",
                    record.name
                ));
                false
            });
            staged.upsert_record(record);
        }

        // Dependencies are considered even when the same definition is also used by
        // an unrelated local record. Retain its usable local definition on absence.
        let categories: BTreeSet<_> = staged
            .records
            .iter()
            .chain(&incoming.records)
            .filter(|record| needed.contains(&record.id))
            .filter_map(|record| record.category)
            .collect();
        for choice in incoming
            .categories
            .iter()
            .filter(|choice| categories.contains(&choice.id))
        {
            if let Some(local) = staged
                .categories
                .iter_mut()
                .find(|local| local.id == choice.id)
            {
                *local = self.select(
                    &format!("bible/category/{}", choice.id),
                    &format!("Category · {}", choice.name),
                    local,
                    choice,
                );
            } else {
                let mut choice = choice.clone();
                let name = super::map_transfer::available_name(&choice.name, |name| {
                    staged
                        .categories
                        .iter()
                        .any(|other| super::map_transfer::same_name(&other.name, name))
                });
                if choice.name != name {
                    self.review
                        .warnings
                        .push(format!("Category {} imported as {name}.", choice.name));
                    choice.name = name;
                }
                staged.categories.push(choice);
            }
        }

        let fields: BTreeSet<_> = staged
            .records
            .iter()
            .chain(&incoming.records)
            .filter(|record| needed.contains(&record.id))
            .flat_map(|record| record.values.keys().copied())
            .collect();
        for field in incoming
            .fields
            .iter()
            .filter(|field| fields.contains(&field.definition.id))
        {
            if let Some(local) = staged
                .fields
                .iter_mut()
                .find(|local| local.definition.id == field.definition.id)
            {
                *local = self.select(
                    &format!("bible/field/{}", field.definition.id),
                    &format!("Field · {}", field.definition.name),
                    local,
                    field,
                );
            } else {
                let mut field = field.clone();
                let name = super::map_transfer::available_name(&field.definition.name, |name| {
                    staged.fields.iter().any(|other| {
                        other.record_kind == field.record_kind
                            && super::map_transfer::same_name(&other.definition.name, name)
                    })
                });
                if field.definition.name != name {
                    self.review.warnings.push(format!(
                        "Field {} imported as {name}.",
                        field.definition.name
                    ));
                    field.definition.name = name;
                }
                staged.fields.push(field);
            }
        }
        for id in &deleted {
            staged.remove_record(*id);
        }
        deleted
    }
}

fn preview(value: &impl Serialize) -> String {
    let mut value = serde_json::to_value(value).expect("map data serializes");
    if let Some(image) = value.get_mut("image") {
        *image = image.get("name").cloned().unwrap_or_default();
    }
    if value.is_null() {
        return "Deleted".into();
    }
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        maps::MapPosition,
        planning::{BibleRecord, RecordKind},
    };

    fn mapped_project() -> (Project, Uuid) {
        let mut project = Project::new("Related");
        let mut place = BibleRecord::new(RecordKind::Place);
        place.name = "City".into();
        let mut map = Map::new("Map", Uuid::new_v4());
        let mut pin = MapPin::new("Pin", MapPosition { x: 200, y: 400 });
        pin.place = Some(place.id);
        map.pins.push(pin);
        project.maps.push(map);
        let id = place.id;
        project.story_bible.records.push(place);
        (project, id)
    }

    #[test]
    fn related_merge_reviews_positions_and_places_without_binder_changes() {
        let (mut current, _) = mapped_project();
        let mut incoming = current.clone();
        current.maps[0].pins[0].position.x = 800;
        incoming.maps[0].pins[0].position.x = 900;
        current.story_bible.records[0].name = "Local".into();
        incoming.story_bible.records[0].name = "Incoming".into();
        let (_, collection, review) = current
            .stage_related_merge_review(&incoming, &Default::default(), || false)
            .unwrap();
        assert!(collection.is_none());
        assert_eq!(review.conflicts.len(), 2);
        let choices = review
            .conflicts
            .iter()
            .map(|conflict| (conflict.key.clone(), Version::Incoming))
            .collect();
        let (resolved, _, _) = current
            .stage_related_merge_review(&incoming, &choices, || false)
            .unwrap();
        resolved.validate().unwrap();
        assert_eq!(resolved.maps[0].pins[0].position.x, 900);
        assert_eq!(resolved.story_bible.records[0].name, "Incoming");
    }

    #[test]
    fn verified_place_deletion_versus_edit_requires_choice_and_detaches_pins() {
        let (mut current, place) = mapped_project();
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        let mut incoming = current.clone();
        current.story_bible.records[0].name = "Current name".into();
        crate::maps::detach_place(&mut incoming.maps, &incoming.story_bible, place);
        incoming.story_bible.remove_record(place);
        let (_, _, review) = current
            .stage_related_merge_review(&incoming, &Default::default(), || false)
            .unwrap();
        let deletion = review
            .conflicts
            .iter()
            .find(|conflict| conflict.incoming == "Deleted")
            .unwrap();
        let choices = [(deletion.key.clone(), Version::Incoming)].into();
        let (resolved, _, _) = current
            .stage_related_merge_review(&incoming, &choices, || false)
            .unwrap();
        resolved.validate().unwrap();
        assert!(resolved.story_bible.record(place).is_none());
        assert_eq!(resolved.maps[0].pins[0].place, None);
        assert_eq!(resolved.maps[0].pins[0].label, "Current name");

        current.handoff_ancestor = None;
        incoming.handoff_ancestor = None;
        let (retained, _, review) = current
            .stage_related_merge_review(&incoming, &Default::default(), || false)
            .unwrap();
        assert!(retained.story_bible.record(place).is_some());
        assert!(
            review
                .warnings
                .iter()
                .any(|warning| warning.contains("absent"))
        );
    }
}
