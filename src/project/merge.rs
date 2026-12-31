use std::cmp::Ordering;

use super::{Item, ItemTimestamp, Kind, Project, ProjectError, find, parent_of};
use crate::{
    organization::ReferenceTarget,
    progress::WritingProgress,
    rich_text::{FormatChange, RichText},
};
use uuid::Uuid;

const RESULT_NAME: &str = "Merged Documents";

impl Project {
    /// Stage changes in a separate project, yielding before each Binder item.
    pub fn stage_related_merge(
        &self,
        source: &Self,
        mut interrupted: impl FnMut() -> bool,
    ) -> Result<(Self, Option<Uuid>), ProjectError> {
        if self.id != source.id {
            return Err(ProjectError::Invalid("the source project is unrelated"));
        }
        source.validate()?;
        let mut staged = self.clone();
        let mut result = MergeResult::default();
        staged.merge_siblings(source, &source.items, None, &mut result, &mut interrupted)?;
        if interrupted() {
            return Err(interrupted_merge());
        }

        let new_bookmarks = staged.merge_project_bookmarks(source);
        if !result.summary.text.is_empty() {
            result.affected.insert(0, result.summary.id);
            let mut folder = Item::new("Project Merge", Kind::Folder);
            folder.children.push(result.summary);
            staged.items.push(folder);
        }
        let collection = if result.affected.is_empty() && !new_bookmarks {
            None
        } else {
            Some(
                staged
                    .organization_state
                    .get_or_insert_with(Default::default)
                    .set_standard_collection(RESULT_NAME, result.affected),
            )
        };
        staged.validate()?;
        Ok((staged, collection))
    }

    fn merge_siblings(
        &mut self,
        source: &Self,
        siblings: &[Item],
        parent: Option<Uuid>,
        result: &mut MergeResult,
        interrupted: &mut impl FnMut() -> bool,
    ) -> Result<(), ProjectError> {
        for (index, original) in siblings.iter().enumerate() {
            if interrupted() {
                return Err(interrupted_merge());
            }
            if original.kind == Kind::Trash {
                continue;
            }
            if !original.kind.is_root() {
                if let Some(destination) = self.get(original.id) {
                    if !destination.kind.is_root()
                        && !same_date(&original.modified_at, &destination.modified_at)
                    {
                        let newer = newer_date(&original.modified_at, &destination.modified_at);
                        let mut incoming = original.clone();
                        incoming.children.clear();
                        self.prepare_merge_item(source, &mut incoming, newer);
                        let item = self.get_mut(original.id).expect("matched item exists");
                        let item_changed =
                            merge_item(item, &incoming, newer, source, &mut result.summary);
                        let target_changed = newer
                            && WritingProgress::copy_document_target(
                                &mut self.targets,
                                source.targets.as_ref(),
                                original.id,
                                original.id,
                            );
                        if item_changed || target_changed {
                            result.affected.push(original.id);
                        }
                    }
                } else {
                    let mut incoming = original.clone();
                    incoming.children.clear();
                    self.prepare_merge_item(source, &mut incoming, true);
                    let placement = index
                        .checked_sub(1)
                        .and_then(|index| self.merge_neighbor(siblings[index].id, true))
                        .or_else(|| {
                            siblings
                                .get(index + 1)
                                .and_then(|next| self.merge_neighbor(next.id, false))
                        });
                    let (parent, position) = match placement {
                        Some(placement) => placement,
                        None => match parent {
                            Some(parent) if self.get(parent).is_some() => (Some(parent), None),
                            None => (None, None),
                            Some(_) => {
                                let group = *result.fallback.get_or_insert_with(|| {
                                    let group = Item::new(&source.title, Kind::Folder);
                                    let id = group.id;
                                    self.items.push(group);
                                    id
                                });
                                (Some(group), None)
                            }
                        },
                    };
                    let container = match parent {
                        Some(parent) => {
                            &mut self.get_mut(parent).expect("resolved parent").children
                        }
                        None => &mut self.items,
                    };
                    container.insert(position.unwrap_or(container.len()), incoming);
                    WritingProgress::copy_document_target(
                        &mut self.targets,
                        source.targets.as_ref(),
                        original.id,
                        original.id,
                    );
                    result.affected.push(original.id);
                }
            }
            self.merge_siblings(
                source,
                &original.children,
                Some(original.id),
                result,
                interrupted,
            )?;
        }
        Ok(())
    }

    fn merge_neighbor(&self, id: Uuid, after: bool) -> Option<(Option<Uuid>, Option<usize>)> {
        let parent = parent_of(&self.items, id);
        let siblings = parent.map_or(&self.items, |parent| &parent.children);
        let index = siblings.iter().position(|item| item.id == id)?;
        Some((parent.map(|item| item.id), Some(index + usize::from(after))))
    }

    fn prepare_merge_item(&mut self, source: &Self, item: &mut Item, metadata: bool) {
        if metadata {
            self.metadata
                .remap_copied_item(&source.metadata, item, true);
        }
        let styles = source
            .formatting
            .styles
            .iter()
            .filter_map(|style| {
                self.formatting
                    .styles
                    .iter()
                    .find(|candidate| candidate.name == style.name && candidate.kind == style.kind)
                    .map(|candidate| (style.id, candidate.id))
            })
            .collect();
        for rich in item
            .rich_text
            .iter_mut()
            .chain(item.note_formatting.iter_mut())
            .chain(
                item.text_snapshots
                    .iter_mut()
                    .filter_map(|snapshot| snapshot.rich_text.as_mut()),
            )
        {
            rich.remap_named_styles(&styles);
        }
    }

    fn merge_project_bookmarks(&mut self, source: &Self) -> bool {
        let Some(source) = &source.organization_state else {
            return false;
        };
        let mut changed = false;
        for bookmark in source.bookmarks_for(None) {
            if bookmark.target.validate().is_err()
                || matches!(bookmark.target, ReferenceTarget::Item(id) if find(&self.items, id).is_none())
            {
                continue;
            }
            let organization = self.organization_state.get_or_insert_with(Default::default);
            if organization
                .bookmarks_for(None)
                .any(|existing| existing.id == bookmark.id || existing.target == bookmark.target)
            {
                continue;
            }
            let id = organization
                .add_bookmark(None, &bookmark.title, bookmark.target.clone())
                .expect("validated bookmark");
            organization.set_bookmark_title_formatting(id, bookmark.title_formatting.clone());
            changed = true;
        }
        changed
    }
}

struct MergeResult {
    affected: Vec<Uuid>,
    fallback: Option<Uuid>,
    summary: Item,
}

impl Default for MergeResult {
    fn default() -> Self {
        Self {
            affected: Vec::new(),
            fallback: None,
            summary: Item::new("Merge Summary", Kind::Text),
        }
    }
}

fn interrupted_merge() -> ProjectError {
    std::io::Error::new(
        std::io::ErrorKind::Interrupted,
        "The merge was interrupted.",
    )
    .into()
}

fn same_date(source: &Option<ItemTimestamp>, destination: &Option<ItemTimestamp>) -> bool {
    match (source, destination) {
        (Some(source), Some(destination)) => {
            source == destination || compare_dates(source, destination) == Some(Ordering::Equal)
        }
        _ => false,
    }
}

fn newer_date(source: &Option<ItemTimestamp>, destination: &Option<ItemTimestamp>) -> bool {
    match (source, destination) {
        (Some(source), Some(destination)) => {
            compare_dates(source, destination) == Some(Ordering::Greater)
        }
        (Some(_), None) => true,
        _ => false,
    }
}

fn compare_dates(source: &ItemTimestamp, destination: &ItemTimestamp) -> Option<Ordering> {
    Some(
        source
            .unix_timestamp_nanos()?
            .cmp(&destination.unix_timestamp_nanos()?),
    )
}

fn merge_item(
    item: &mut Item,
    source: &Item,
    newer_binder: bool,
    source_project: &Project,
    summary: &mut Item,
) -> bool {
    // Capture fallback dates before updating the Binder date.
    let before = MergeDates::effective(item);
    let incoming = MergeDates::effective(source);
    let mut changed = false;
    if newer_binder {
        let binder_changed = item.title != source.title
            || item.kind != source.kind
            || item.included != source.included
            || item.binder_separator != source.binder_separator
            || item.label != source.label
            || item.status != source.status
            || item.icon != source.icon
            || item.metadata != source.metadata
            || item.attachments != source.attachments
            || item.external_media != source.external_media
            || item.external_media_requires_relink != source.external_media_requires_relink
            || item.external_media_alias_format != source.external_media_alias_format;
        item.title.clone_from(&source.title);
        item.kind = source.kind;
        item.included = source.included;
        item.binder_separator = source.binder_separator;
        item.label.clone_from(&source.label);
        item.status.clone_from(&source.status);
        item.icon = source.icon;
        item.metadata.clone_from(&source.metadata);
        item.attachments.clone_from(&source.attachments);
        item.external_media.clone_from(&source.external_media);
        item.external_media_requires_relink = source.external_media_requires_relink;
        item.external_media_alias_format = source.external_media_alias_format;
        item.modified_at.clone_from(&source.modified_at);
        changed |= binder_changed;
    }

    let mut dates = before.clone();
    if item.text != source.text
        || item.rich_text != source.rich_text
        || item.script != source.script
    {
        if !source.text.is_empty() {
            if item.text.is_empty() || newer_date(&incoming.body, &before.body) {
                if !item.text.is_empty() {
                    let snapshot = item.snapshot("Before Project Merge");
                    item.text_snapshots.push(snapshot);
                }
                item.text.clone_from(&source.text);
                item.rich_text.clone_from(&source.rich_text);
                item.script.clone_from(&source.script);
                dates.body.clone_from(&incoming.body);
                changed = true;
            } else if !item.text_snapshots.iter().any(|snapshot| {
                snapshot.text == source.text
                    && snapshot.rich_text == source.rich_text
                    && snapshot.script == source.script
            }) {
                item.text_snapshots
                    .push(source.snapshot(format!("From {}", source_project.title)));
                changed = true;
            }
        }
        for snapshot in &source.text_snapshots {
            if !item
                .text_snapshots
                .iter()
                .any(|entry| entry.id == snapshot.id)
            {
                item.text_snapshots.push(snapshot.clone());
                changed = true;
            }
        }
    }

    let local_synopsis = item.synopsis.as_deref().unwrap_or_default();
    let source_synopsis = source.synopsis.as_deref().unwrap_or_default();
    if !source_synopsis.is_empty() && local_synopsis != source_synopsis {
        if !local_synopsis.is_empty() {
            add_conflict(
                summary,
                &item.title,
                "Synopsis",
                local_synopsis,
                source_synopsis,
            );
            changed = true;
        }
        if local_synopsis.is_empty() || newer_date(&incoming.synopsis, &before.synopsis) {
            item.synopsis.clone_from(&source.synopsis);
            dates.synopsis.clone_from(&incoming.synopsis);
            changed = true;
        }
    }

    let local_notes = item.notes.as_deref().unwrap_or_default();
    let source_notes = source.notes.as_deref().unwrap_or_default();
    if !source_notes.is_empty() && item.note_snapshot() != source.note_snapshot() {
        if !local_notes.is_empty() {
            add_conflict(summary, &item.title, "Notes", local_notes, source_notes);
            changed = true;
        }
        if local_notes.is_empty() || newer_date(&incoming.notes, &before.notes) {
            item.restore_note(source.note_snapshot());
            dates.notes.clone_from(&incoming.notes);
            changed = true;
        }
    }

    if newer_binder || dates != before {
        item.merge_dates = dates;
    }
    changed
}

fn add_conflict(summary: &mut Item, title: &str, field: &str, destination: &str, source: &str) {
    let heading = format!("{title} — {field}");
    let start = summary.text.len();
    summary.text.push_str(&heading);
    let end = summary.text.len();
    summary.text.push_str(&format!(
        "
Destination
{destination}

Source
{source}

"
    ));
    summary
        .rich_text
        .get_or_insert_with(RichText::default)
        .apply(&summary.text, start..end, FormatChange::Bold(true));
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(super) struct MergeDates {
    pub body: Option<ItemTimestamp>,
    pub synopsis: Option<ItemTimestamp>,
    pub notes: Option<ItemTimestamp>,
}

impl MergeDates {
    pub(super) fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub(super) fn effective(item: &Item) -> Self {
        Self {
            body: item
                .merge_dates
                .body
                .clone()
                .or_else(|| item.modified_at.clone()),
            synopsis: item
                .merge_dates
                .synopsis
                .clone()
                .or_else(|| item.modified_at.clone()),
            notes: item
                .merge_dates
                .notes
                .clone()
                .or_else(|| item.modified_at.clone()),
        }
    }
}
