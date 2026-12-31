use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::{Item, Kind, Project};
use crate::{metadata::StoryType, planning::RecordKind, rich_text::RichText};

impl Project {
    /// Move legacy Story Reference content into editable Research documents.
    pub fn migrate_story_documents(&mut self) -> bool {
        if self.story_bible.is_empty() {
            return false;
        }
        fn collect_ids(items: &[Item], ids: &mut HashSet<Uuid>) {
            for item in items {
                ids.insert(item.id);
                collect_ids(&item.children, ids);
            }
        }
        let mut item_ids = HashSet::new();
        collect_ids(&self.items, &mut item_ids);
        let Some(research) = self
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Research)
        else {
            return false;
        };
        let bible = std::mem::take(&mut self.story_bible);

        for category in &bible.categories {
            if !self.metadata.story_categories.iter().any(|choice| {
                choice
                    .name
                    .trim()
                    .eq_ignore_ascii_case(category.name.trim())
            }) {
                let mut category = category.clone();
                if self
                    .metadata
                    .story_categories
                    .iter()
                    .any(|choice| choice.id == category.id)
                {
                    category.id = Uuid::new_v4();
                }
                self.metadata.story_categories.push(category);
            }
        }

        let mut fields = HashMap::new();
        for field in &bible.fields {
            let mut definition = field.definition.clone();
            if self
                .metadata
                .fields
                .iter()
                .any(|field| field.id == definition.id)
            {
                definition.id = Uuid::new_v4();
            }
            definition.scrivener_id = None;
            definition.story_type = Some(story_type(field.record_kind));
            definition.text_display.wraps |= field.paragraph;
            let kind = definition.story_type.expect("assigned story type").name();
            let name = definition.name.clone();
            let mut suffix = 1;
            while self.metadata.fields.iter().any(|other| {
                other
                    .name
                    .trim()
                    .eq_ignore_ascii_case(definition.name.trim())
            }) {
                definition.name = if suffix == 1 {
                    format!("{name} ({kind})")
                } else {
                    format!("{name} ({kind} {suffix})")
                };
                suffix += 1;
            }
            fields.insert(field.definition.id, definition.id);
            self.metadata.fields.push(definition);
        }

        let mut documents = HashMap::new();
        if !bible.records.is_empty() {
            let mut group = Item::new("Story Reference", Kind::Folder);
            group.included = false;
            let organization = self.organization_state.get_or_insert_with(Default::default);
            let keywords: HashMap<_, _> = bible
                .records
                .iter()
                .filter(|record| record.kind == RecordKind::Tag)
                .map(|tag| (tag.id, organization.find_or_create_keyword(&tag.name)))
                .collect();
            for record in &bible.records {
                let mut item = Item::new(&record.name, Kind::Text);
                if item_ids.insert(record.id) {
                    item.id = record.id;
                }
                item.included = false;
                item.text.clone_from(&record.description);
                item.metadata.story_type = Some(story_type(record.kind));
                item.metadata.story_books.clone_from(&record.books);
                if let Some(category) = record
                    .category
                    .and_then(|id| bible.categories.iter().find(|entry| entry.id == id))
                {
                    item.metadata.story_category = self
                        .metadata
                        .story_categories
                        .iter()
                        .find(|entry| entry.name.trim().eq_ignore_ascii_case(category.name.trim()))
                        .map_or_else(|| category.name.clone(), |entry| entry.name.clone());
                }
                item.metadata.custom.extend(
                    record
                        .values
                        .iter()
                        .filter_map(|(id, value)| Some((*fields.get(id)?, value.clone()))),
                );
                if let Some(image) = &record.image {
                    let mut rich = RichText::default();
                    let anchor = item.text.len();
                    rich.insert_inline_image(
                        &mut item.text,
                        anchor..anchor,
                        image.name.clone(),
                        image.source.clone(),
                    );
                    item.rich_text = Some(rich);
                }
                for tag in record.tags.iter().chain(std::iter::once(&record.id)) {
                    if let Some(id) = keywords.get(tag) {
                        let _ = organization.assign_keyword(item.id, *id);
                    }
                }
                documents.insert(record.id, item.id);
                group.children.push(item);
            }
            research.children.push(group);
        }

        let book_timelines = self
            .story_series
            .iter_mut()
            .flat_map(|series| &mut series.books)
            .filter_map(|book| book.timeline.as_mut());
        for timeline in self.timeline.iter_mut().chain(book_timelines) {
            for scene in &mut timeline.scenes {
                scene.reference_documents.extend(
                    std::mem::take(&mut scene.bible_links)
                        .into_iter()
                        .filter_map(|id| documents.get(&id).copied()),
                );
            }
        }
        for pin in self.maps.iter_mut().flat_map(|map| &mut map.pins) {
            if let Some(document) = pin.place.and_then(|id| documents.get(&id)) {
                pin.add_link(crate::maps::MapTarget::Document(*document));
            }
            pin.set_place(&bible, None);
        }
        true
    }
}

fn story_type(kind: RecordKind) -> StoryType {
    match kind {
        RecordKind::Character => StoryType::Person,
        RecordKind::Place => StoryType::Place,
        RecordKind::Note | RecordKind::Tag => StoryType::Note,
    }
}

#[cfg(test)]
mod tests;
