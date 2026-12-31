use std::collections::{BTreeMap, HashMap, HashSet};

use roxmltree::Node;
use uuid::Uuid;

use crate::{
    group_views::SavedCardPosition,
    organization::{CardArrangement, CollectionKind, CollectionView},
    project::{ItemTimestamp, Project},
};

use super::{child, text};

pub(super) fn import(tree: Node<'_, '_>, binder: Node<'_, '_>, project: &mut Project) {
    let items: Vec<_> = binder
        .descendants()
        .filter(|item| item.has_tag_name("BinderItem"))
        .filter_map(|item| Some((item, item_uuid(item)?)))
        .collect();
    let binder_ids: HashSet<_> = items.iter().map(|(_, id)| *id).collect();
    let mut collection_ids = HashSet::new();
    let mut decimal_ids = HashMap::new();
    for &(item, id) in &items {
        if let Some(number) = item.attribute("ID").and_then(decimal_id) {
            decimal_ids
                .entry(number)
                .and_modify(|mapped| *mapped = None)
                .or_insert(Some(id));
        }
    }

    for (item, group) in items {
        let Some(settings) =
            child(item, "CorkboardAndOutliner").and_then(|view| child(view, "CorkboardSettings"))
        else {
            continue;
        };
        let members = child(item, "Children")
            .into_iter()
            .flat_map(|children| children.children())
            .filter(|item| item.has_tag_name("BinderItem"))
            .filter_map(item_uuid)
            .collect();
        project
            .group_views
            .set_arrangement(group, arrangement(settings));
        project
            .group_views
            .set_saved_positions(group, saved_positions(settings, &members, &decimal_ids));
    }

    for collection in child(tree, "Collections")
        .into_iter()
        .flat_map(|collections| collections.children())
        .filter(|node| node.has_tag_name("Collection"))
    {
        if collection.attribute("Type") != Some("Arbitrary") {
            continue;
        }
        let items = collection_members(collection, &binder_ids, &decimal_ids);
        let id = collection
            .attribute("ID")
            .and_then(|value| Uuid::parse_str(value.trim()).ok())
            .filter(|id| !binder_ids.contains(id) && !collection_ids.contains(id))
            .unwrap_or_else(Uuid::new_v4);
        let settings = child(collection, "CorkboardSettings");
        if let Some(settings) = settings {
            project.group_views.set_saved_positions(
                id,
                saved_positions(settings, &items.iter().copied().collect(), &decimal_ids),
            );
        }
        let organization = project
            .organization_state
            .get_or_insert_with(Default::default);
        organization.insert_collection(
            id,
            text(collection, "Title").unwrap_or(""),
            CollectionKind::Standard { items },
        );
        collection_ids.insert(id);
        if let Some(settings) = settings {
            let _ = organization.set_collection_view(
                id,
                CollectionView {
                    arrangement: arrangement(settings),
                    ..Default::default()
                },
            );
        }
    }
}

fn item_uuid(node: Node<'_, '_>) -> Option<Uuid> {
    Uuid::parse_str(node.attribute("UUID")?).ok()
}

fn decimal_id(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        value.parse().ok()
    } else {
        None
    }
}

fn arrangement(settings: Node<'_, '_>) -> CardArrangement {
    let explicit = text(settings, "Arrangement").map(str::trim);
    match explicit.filter(|value| !value.is_empty()) {
        Some(value) if value.eq_ignore_ascii_case("Freeform") => CardArrangement::Freeform,
        Some(value) if value.eq_ignore_ascii_case("ByThread") => CardArrangement::LabelLanes,
        Some(_) => CardArrangement::Linear,
        None if text(settings, "FreeformMode")
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("Yes")) =>
        {
            CardArrangement::Freeform
        }
        None => CardArrangement::Linear,
    }
}

pub(super) fn saved_search_view(collection: Node<'_, '_>) -> CollectionView {
    let arrangement = child(collection, "CorkboardSettings")
        .map(arrangement)
        .filter(|value| *value == CardArrangement::LabelLanes)
        .unwrap_or_default();
    CollectionView {
        arrangement,
        ..Default::default()
    }
}

fn collection_members(
    collection: Node<'_, '_>,
    binder_ids: &HashSet<Uuid>,
    decimal_ids: &HashMap<u64, Option<Uuid>>,
) -> Vec<Uuid> {
    if let Some(modern) = child(collection, "BinderUUIDs") {
        return modern
            .text()
            .unwrap_or("")
            .split(',')
            .filter_map(|value| Uuid::parse_str(value.trim()).ok())
            .filter(|id| binder_ids.contains(id))
            .collect();
    }
    child(collection, "BinderIDs")
        .into_iter()
        .flat_map(|members| members.children())
        .filter(|item| item.has_tag_name("BinderID"))
        .filter_map(|item| {
            decimal_ids
                .get(&decimal_id(item.text()?)?)
                .copied()
                .flatten()
        })
        .collect()
}

fn saved_positions(
    settings: Node<'_, '_>,
    members: &HashSet<Uuid>,
    decimal_ids: &HashMap<u64, Option<Uuid>>,
) -> BTreeMap<Uuid, SavedCardPosition> {
    let mut legacy = BTreeMap::new();
    let mut modern = BTreeMap::new();
    for record in child(settings, "FreeformCorkboardDocuments")
        .into_iter()
        .flat_map(|records| records.children())
    {
        let Some(value) = record.text().map(str::trim) else {
            continue;
        };
        let (id, positions) = match record.tag_name().name() {
            "IndexCardBinderUUID" => (Uuid::parse_str(value).ok(), &mut modern),
            "IndexCardBinderID" => (
                decimal_id(value).and_then(|id| decimal_ids.get(&id).copied().flatten()),
                &mut legacy,
            ),
            _ => continue,
        };
        if let Some(id) = id.filter(|id| members.contains(id)) {
            positions.insert(id, saved_point(record));
        }
    }
    // Modern IDs take precedence when both forms name the same member.
    legacy.extend(modern);
    legacy
        .into_iter()
        .filter_map(|(id, point)| Some((id, point?)))
        .collect()
}

fn saved_point(record: Node<'_, '_>) -> Option<SavedCardPosition> {
    let timestamp = record
        .attribute("TimeStamp")
        .map(|value| ItemTimestamp::Imported(value.trim().to_owned()))
        .filter(|value| value.unix_timestamp_nanos().is_some());
    let point = record.attribute("Position")?;
    let Some((x, y)) = point.split_once(',').filter(|(_, y)| !y.contains(',')) else {
        return SavedCardPosition::new(0.0, 0.0, timestamp);
    };
    SavedCardPosition::new(x.trim().parse().ok()?, y.trim().parse().ok()?, timestamp)
}

#[cfg(test)]
mod tests;
