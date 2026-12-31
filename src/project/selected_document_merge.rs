use std::collections::{HashMap, HashSet};

use super::{Item, Kind, Project, ProjectError, Snapshot, find};
use crate::{
    organization::ReferenceTarget,
    rich_text::{RichText, TextLink},
};
use uuid::Uuid;

impl Project {
    pub fn can_merge_selected_documents(&self, ordered: &[Uuid]) -> bool {
        let Some(trash) = self.items.iter().find(|item| item.kind == Kind::Trash) else {
            return false;
        };
        let mut seen = HashSet::new();
        ordered.len() >= 2
            && ordered.iter().all(|&id| {
                seen.insert(id)
                    && find(&trash.children, id).is_none()
                    && self.get(id).is_some_and(|item| {
                        matches!(item.kind, Kind::Text | Kind::Folder)
                            && !item.has_linked_media()
                            && item.managed_media().is_none()
                    })
            })
    }

    /// Prepare the entire edit, including recovery, before publishing it.
    pub fn stage_selected_document_merge(
        &self,
        ordered: &[Uuid],
        separator: &str,
    ) -> Result<Self, ProjectError> {
        self.validate()?;
        if !self.can_merge_selected_documents(ordered) {
            return Err(ProjectError::Invalid(
                "select at least two text documents or folders to merge",
            ));
        }
        let survivor = ordered[0];
        let selected: HashSet<_> = ordered.iter().copied().collect();
        let sources: Vec<_> = ordered.iter().map(|&id| self.get(id).unwrap()).collect();
        let mut staged = self.clone();
        let result = staged.get_mut(survivor).unwrap();
        let mut snapshots = Vec::<Snapshot>::new();
        let mut dates = HashMap::new();
        for (index, source) in sources.iter().enumerate() {
            if index != 0 {
                append_body(
                    &mut result.text,
                    &mut result.rich_text,
                    &mut result.script,
                    &source.text,
                    &source.rich_text,
                    &source.script,
                    separator,
                );
                let offset = append_optional(&mut result.notes, source.notes.as_deref(), "\n\n");
                if let Some(offset) = offset {
                    append_rich(&mut result.note_formatting, &source.note_formatting, offset);
                    result
                        .note_links
                        .extend(source.note_links.iter().cloned().map(|mut link| {
                            link.range.start += offset;
                            link.range.end += offset;
                            link
                        }));
                }
                append_optional(&mut result.synopsis, source.synopsis.as_deref(), "\n");
                for attachment in &source.attachments {
                    if !result.attachments.contains(attachment) {
                        result.attachments.push(attachment.clone());
                    }
                }
            }
            for snapshot in &source.text_snapshots {
                if let Some(&position) = snapshot
                    .captured_at_unix
                    .as_ref()
                    .and_then(|date| dates.get(date))
                {
                    let prior: &mut Snapshot = &mut snapshots[position];
                    append_body(
                        &mut prior.text,
                        &mut prior.rich_text,
                        &mut prior.script,
                        &snapshot.text,
                        &snapshot.rich_text,
                        &snapshot.script,
                        separator,
                    );
                } else {
                    if let Some(date) = snapshot.captured_at_unix {
                        dates.insert(date, snapshots.len());
                    }
                    let mut snapshot = snapshot.clone();
                    if index != 0 {
                        snapshot.id = Uuid::new_v4();
                    }
                    snapshots.push(snapshot);
                }
            }
        }
        snapshots.sort_by_key(|snapshot| snapshot.captured_at_unix);
        for snapshot in &mut snapshots {
            if let Some(rich) = &mut snapshot.rich_text {
                rich.validate_ranges(&snapshot.text);
            }
        }
        result.text_snapshots = snapshots;
        if let Some(rich) = &mut result.rich_text {
            rich.validate_ranges(&result.text);
        }
        TextLink::validate_ranges(
            &mut result.note_links,
            result.notes.as_deref().unwrap_or_default(),
        );
        result.mark_body_modified();
        result.mark_synopsis_modified();
        result.mark_notes_modified();

        if let Some(org) = &mut staged.organization_state {
            let keywords: Vec<_> = ordered
                .iter()
                .flat_map(|&id| org.item_keywords(id).map(|keyword| keyword.id))
                .collect();
            for keyword in keywords {
                org.assign_keyword(survivor, keyword)
                    .expect("existing keyword");
            }
            let bookmarks: Vec<_> = ordered
                .iter()
                .flat_map(|&id| org.bookmarks_for(Some(id)).cloned())
                .collect();
            let mut targets = Vec::new();
            for bookmark in bookmarks {
                let keep = !targets.contains(&bookmark.target)
                    && !matches!(bookmark.target, ReferenceTarget::Item(id) if selected.contains(&id));
                if keep {
                    targets.push(bookmark.target.clone());
                    if bookmark.owner != Some(survivor) {
                        let id = org
                            .add_bookmark(Some(survivor), bookmark.title, bookmark.target)
                            .map_err(|_| {
                                ProjectError::Invalid("could not preserve a document bookmark")
                            })?;
                        org.set_bookmark_title_formatting(id, bookmark.title_formatting);
                    }
                } else if bookmark.owner == Some(survivor) {
                    org.remove_bookmark(bookmark.id);
                }
            }
        }

        let mut recovered = Vec::new();
        promote_children(&mut staged.items, &selected, survivor, &mut recovered);
        staged
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Trash)
            .expect("validated Trash root")
            .children
            .extend(recovered);
        staged.validate()?;
        Ok(staged)
    }
}

fn promote_children(
    items: &mut Vec<Item>,
    selected: &HashSet<Uuid>,
    survivor: Uuid,
    recovered: &mut Vec<Item>,
) {
    for mut item in std::mem::take(items) {
        promote_children(&mut item.children, selected, survivor, recovered);
        if selected.contains(&item.id) {
            let children = std::mem::take(&mut item.children);
            if item.id == survivor {
                items.push(item);
            } else {
                recovered.push(item);
            }
            items.extend(children);
        } else {
            items.push(item);
        }
    }
}

fn append_optional(
    destination: &mut Option<String>,
    source: Option<&str>,
    separator: &str,
) -> Option<usize> {
    let source = source.filter(|text| !text.is_empty())?;
    let destination = destination.get_or_insert_with(String::new);
    if !destination.is_empty() {
        destination.push_str(separator);
    }
    let offset = destination.len();
    destination.push_str(source);
    Some(offset)
}

fn append_rich(destination: &mut Option<RichText>, source: &Option<RichText>, offset: usize) {
    if let Some(source) = source {
        destination
            .get_or_insert_with(Default::default)
            .append_at(offset, source.clone());
    }
}

fn append_body(
    body: &mut String,
    rich: &mut Option<RichText>,
    script: &mut Option<crate::scriptwriting::ScriptDocument>,
    source: &str,
    source_rich: &Option<RichText>,
    source_script: &Option<crate::scriptwriting::ScriptDocument>,
    separator: &str,
) {
    if source.is_empty() {
        append_rich(rich, source_rich, body.len());
        return;
    }
    if !body.is_empty() {
        body.push_str(separator);
    }
    if script.is_some() || source_script.is_some() {
        script
            .get_or_insert_with(|| {
                let mut script = crate::scriptwriting::ScriptDocument::from_body(body);
                script.set_enabled(false);
                script
            })
            .append_fragment(body, source, source_script.as_ref());
    }
    append_rich(rich, source_rich, body.len());
    body.push_str(source);
}
