use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::project::{Kind, Project};

const VERSION: u32 = 1;
const DECISIONS_VERSION: u32 = 1;
type Fields = BTreeMap<String, Value>;
type Digests = BTreeMap<String, String>;
type Orders = BTreeMap<Option<Uuid>, Vec<Uuid>>;

/// One common saved revision, with fingerprints instead of copied document payloads.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Ancestor {
    version: u32,
    project_id: Uuid,
    settings: Digests,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    map_pins: BTreeMap<Uuid, String>,
    items: BTreeMap<Uuid, ItemRevision>,
    root_order: Vec<Uuid>,
    child_order: BTreeMap<Uuid, Vec<Uuid>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct ItemRevision {
    parent: Option<Uuid>,
    fields: Digests,
}

/// Compact evidence of explicit choices made against one verified ancestor.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ConflictDecisions {
    version: u32,
    lineage: String,
    fields: BTreeMap<String, FieldDecision>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    trash: BTreeMap<Uuid, StateDecision<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    presence: BTreeMap<Uuid, StateDecision<ScopePresence>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    sibling_order: BTreeMap<String, StateDecision<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    subtrees: BTreeMap<Uuid, SubtreeDecision>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct SubtreeDecision {
    kind: SubtreeKind,
    additional_members: BTreeSet<Uuid>,
    states: StateDecision<ScopePresence>,
}

struct PendingSubtreeDecision {
    kind: SubtreeKind,
    additional_members: BTreeSet<Uuid>,
    states: PendingDecision<ScopePresence>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct StateDecision<State> {
    reviewed: [State; 2],
    accepted: State,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum ScopePresence {
    Absent,
    Present(String),
}

enum PendingDecision<State> {
    Explicit([State; 2]),
    Carried(StateDecision<State>),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct FieldDecision {
    reviewed_current: Option<String>,
    reviewed_incoming: Option<String>,
    accepted: Option<String>,
}

impl FieldDecision {
    fn matches(
        &self,
        base: Option<&String>,
        current: Option<&String>,
        incoming: Option<&String>,
    ) -> bool {
        self.accepted.as_ref() == current
            && self.reviewed_incoming.as_ref() == incoming
            && (self.accepted == self.reviewed_current || self.accepted == self.reviewed_incoming)
            && matches!(
                delta(
                    base,
                    self.reviewed_current.as_ref(),
                    self.reviewed_incoming.as_ref()
                ),
                Delta::Conflict
            )
    }
}

pub(crate) fn read_decisions<'de, D>(deserializer: D) -> Result<Option<ConflictDecisions>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    // Older or malformed proof cannot prevent an ordinary project review.
    let data = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(data).ok())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Version {
    Current,
    Incoming,
}

pub type Resolutions = BTreeMap<String, Version>;

pub struct Conflict {
    pub key: String,
    pub label: String,
    pub current: String,
    pub incoming: String,
}

#[derive(Default)]
pub struct Review {
    pub changes: Vec<String>,
    pub conflicts: Vec<Conflict>,
    pub structural_problem: Option<String>,
    pub result: Option<Project>,
}

struct Content {
    settings: Fields,
    map_pins: BTreeMap<Uuid, String>,
    nodes: BTreeMap<Uuid, Node>,
    orders: Orders,
}

#[derive(Clone)]
struct Node {
    parent: Option<Uuid>,
    fields: Fields,
    modified_at: Option<Value>,
}

impl Ancestor {
    pub fn capture(project: &Project) -> serde_json::Result<Self> {
        Content::new(project)?.manifest(project.id)
    }

    fn valid_for(&self, id: Uuid) -> bool {
        if self.version != VERSION
            || self.project_id != id
            || ["draft", "research", "trash"].into_iter().any(|kind| {
                let expected = digest(&Value::String(kind.into())).expect("kind serializes");
                self.root_order
                    .iter()
                    .filter(|id| {
                        self.items.get(id).and_then(|item| item.fields.get("kind"))
                            == Some(&expected)
                    })
                    .count()
                    != 1
            })
            || !valid_digests(&self.settings)
            || !self.map_pins.values().all(|digest| valid_digest(digest))
            || self.items.values().any(|item| !valid_digests(&item.fields))
            || self
                .child_order
                .keys()
                .any(|parent| !self.items.contains_key(parent))
        {
            return false;
        }
        let mut visited = BTreeSet::new();
        let mut pending = vec![(None, self.root_order.as_slice())];
        while let Some((parent, children)) = pending.pop() {
            for id in children {
                if !visited.insert(*id)
                    || self.items.get(id).is_none_or(|item| item.parent != parent)
                {
                    return false;
                }
                if let Some(children) = self.child_order.get(id) {
                    pending.push((Some(*id), children));
                }
            }
        }
        visited.len() == self.items.len()
    }

    pub fn for_export(project: &Project) -> serde_json::Result<Self> {
        match &project.handoff_ancestor {
            Some(ancestor) if ancestor.valid_for(project.id) => Ok(ancestor.clone()),
            _ => Self::capture(project),
        }
    }

    fn leaf_token(&self, id: Uuid) -> serde_json::Result<Option<String>> {
        let Some(item) = self.items.get(&id) else {
            return Ok(None);
        };
        if !self.order(Some(id)).is_empty() {
            return Ok(None);
        }
        let order = self.order(item.parent);
        let Some(position) = order.iter().position(|sibling| *sibling == id) else {
            return Ok(None);
        };
        // Bind the leaf's position relative to its siblings. Reordering only other siblings
        // on the same side of the leaf does not change the leaf's position.
        let before: BTreeSet<_> = order[..position].iter().collect();
        let after: BTreeSet<_> = order[position + 1..].iter().collect();
        digest(&serde_json::to_value((id, item, before, after))?).map(Some)
    }

    fn leaf_presence(&self, id: Uuid) -> serde_json::Result<Option<ScopePresence>> {
        if self.items.contains_key(&id) {
            self.leaf_token(id)
                .map(|token| token.map(ScopePresence::Present))
        } else {
            Ok(Some(ScopePresence::Absent))
        }
    }

    fn order(&self, parent: Option<Uuid>) -> &[Uuid] {
        match parent {
            None => &self.root_order,
            Some(id) => self.child_order.get(&id).map_or(&[], Vec::as_slice),
        }
    }
}

fn valid_digests(fields: &Digests) -> bool {
    fields.values().all(|digest| valid_digest(digest))
}

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

const MAPS_PREFIX: &str = "maps/";
const BIBLE_PREFIX: &str = "story_bible/";

fn split_records(
    settings: &mut Map<String, Value>,
    prefix: &str,
    records: Value,
    nested_id: Option<&str>,
) {
    let Value::Array(records) = records else {
        return;
    };
    let mut order = Vec::new();
    for record in records {
        let value = nested_id.and_then(|key| record.get(key)).unwrap_or(&record);
        let id = value["id"].as_str().expect("record serializes its ID");
        order.push(Value::String(id.to_owned()));
        settings.insert(format!("{prefix}{id}"), record);
    }
    if !order.is_empty() {
        settings.insert(format!("{prefix}order"), Value::Array(order));
    }
}

fn join_records(settings: &mut Map<String, Value>, prefix: &str) -> Vec<Value> {
    let order = settings.remove(&format!("{prefix}order"));
    let keys: Vec<_> = settings
        .keys()
        .filter(|key| key.starts_with(prefix))
        .cloned()
        .collect();
    let ordered = order
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let mut records: Vec<_> = ordered
        .filter_map(|id| settings.remove(&format!("{prefix}{id}")))
        .collect();
    records.extend(keys.into_iter().filter_map(|key| settings.remove(&key)));
    records
}

fn join_bible(settings: &mut Map<String, Value>) {
    let mut bible = Map::new();
    for kind in ["records", "categories", "fields"] {
        let records = join_records(settings, &format!("{BIBLE_PREFIX}{kind}/"));
        if !records.is_empty() {
            bible.insert(kind.into(), Value::Array(records));
        }
    }
    if !bible.is_empty() {
        settings.insert("story_bible".into(), Value::Object(bible));
    }
}

impl Content {
    fn new(project: &Project) -> serde_json::Result<Self> {
        let Value::Object(mut settings) = serde_json::to_value(project)? else {
            unreachable!("project serializes as an object");
        };
        let mut nodes = BTreeMap::new();
        let mut orders = BTreeMap::new();
        read_items(
            settings.remove("items").unwrap(),
            None,
            &mut nodes,
            &mut orders,
        );
        settings.remove("id");
        settings.remove("handoff_ancestor");
        settings.remove("handoff_decisions");
        settings.remove("external_sync_config");
        if let Some(maps) = settings.remove("maps") {
            split_records(&mut settings, MAPS_PREFIX, maps, None);
        }
        if let Some(Value::Object(bible)) = settings.remove("story_bible") {
            for (kind, records) in bible {
                let nested_id = (kind == "fields").then_some("definition");
                split_records(
                    &mut settings,
                    &format!("{BIBLE_PREFIX}{kind}/"),
                    records,
                    nested_id,
                );
            }
        }
        Ok(Self {
            settings: settings.into_iter().collect(),
            map_pins: project
                .maps
                .iter()
                .flat_map(|map| &map.pins)
                .map(|pin| Ok((pin.id, digest(&serde_json::to_value(pin)?)?)))
                .collect::<serde_json::Result<_>>()?,
            nodes,
            orders,
        })
    }

    fn manifest(&self, project_id: Uuid) -> serde_json::Result<Ancestor> {
        Ok(Ancestor {
            version: VERSION,
            project_id,
            settings: fingerprint(&self.settings)?,
            map_pins: self.map_pins.clone(),
            items: self
                .nodes
                .iter()
                .map(|(id, node)| {
                    Ok((
                        *id,
                        ItemRevision {
                            parent: node.parent,
                            fields: fingerprint(&node.fields)?,
                        },
                    ))
                })
                .collect::<serde_json::Result<_>>()?,
            root_order: self.order(None).to_vec(),
            child_order: self
                .orders
                .iter()
                .filter_map(|(parent, order)| Some((parent.as_ref().copied()?, order.clone())))
                .collect(),
        })
    }

    fn order(&self, parent: Option<Uuid>) -> &[Uuid] {
        self.orders.get(&parent).map_or(&[], Vec::as_slice)
    }
}

fn read_items(
    items: Value,
    parent: Option<Uuid>,
    nodes: &mut BTreeMap<Uuid, Node>,
    orders: &mut Orders,
) {
    let Value::Array(items) = items else {
        unreachable!("items serialize as an array")
    };
    let mut order = Vec::new();
    for item in items {
        let Value::Object(mut item) = item else {
            unreachable!("item serializes as an object")
        };
        let id = serde_json::from_value(item.remove("id").unwrap()).expect("serialized item ID");
        read_items(item.remove("children").unwrap(), Some(id), nodes, orders);
        let modified_at = item.remove("modified_at");
        // These representations describe one editable body or one set of inspector notes.
        let mut fields: Fields = item.into_iter().collect();
        for group in [
            ["text", "rich_text", "script"].as_slice(),
            &["notes", "note_links", "note_formatting"],
        ] {
            for field in group {
                if let Some(value) = fields.remove(*field) {
                    let entry = fields
                        .entry(group[0].to_owned())
                        .or_insert_with(|| Value::Object(Map::new()));
                    entry
                        .as_object_mut()
                        .unwrap()
                        .insert(field.to_string(), value);
                }
            }
        }
        nodes.insert(
            id,
            Node {
                parent,
                fields,
                modified_at,
            },
        );
        order.push(id);
    }
    if !order.is_empty() {
        orders.insert(parent, order);
    }
}

fn fingerprint(fields: &Fields) -> serde_json::Result<Digests> {
    fields
        .iter()
        .map(|(key, value)| Ok((key.clone(), digest(value)?)))
        .collect()
}

fn digest(value: &Value) -> serde_json::Result<String> {
    // serde_json::Value stores object keys in sorted order in this build.
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}

pub fn revision(project: &Project) -> serde_json::Result<String> {
    digest(&serde_json::to_value(project)?)
}

pub fn same_content(current: &Project, incoming: &Project) -> serde_json::Result<bool> {
    Ok(current.id == incoming.id && Ancestor::capture(current)? == Ancestor::capture(incoming)?)
}

#[derive(Clone, Copy)]
enum Delta {
    Unchanged,
    One(Version),
    Both,
    Conflict,
}

fn delta<T: Eq>(base: Option<&T>, current: Option<&T>, incoming: Option<&T>) -> Delta {
    if current == incoming {
        if current == base {
            Delta::Unchanged
        } else {
            Delta::Both
        }
    } else if current == base {
        Delta::One(Version::Incoming)
    } else if incoming == base {
        Delta::One(Version::Current)
    } else {
        Delta::Conflict
    }
}

fn common_ancestor<'a>(
    current: &'a Project,
    incoming: &'a Project,
    local_revision: &Ancestor,
    remote_revision: &Ancestor,
) -> Option<&'a Ancestor> {
    [
        current.handoff_ancestor.as_ref(),
        incoming.handoff_ancestor.as_ref(),
    ]
    .into_iter()
    .flatten()
    .find(|base| {
        base.valid_for(current.id)
            && (current.handoff_ancestor.as_ref() == incoming.handoff_ancestor.as_ref()
                || *base == local_revision
                || *base == remote_revision)
    })
}

pub(crate) fn planning_merge_ancestor<'a>(
    current: &'a Project,
    incoming: &'a Project,
) -> serde_json::Result<Option<&'a Ancestor>> {
    if current.handoff_ancestor.is_none() && incoming.handoff_ancestor.is_none() {
        return Ok(None);
    }
    Ok(common_ancestor(
        current,
        incoming,
        &Ancestor::capture(current)?,
        &Ancestor::capture(incoming)?,
    ))
}

impl Ancestor {
    pub(crate) fn map_digest(&self, id: Uuid) -> Option<&str> {
        self.settings
            .get(&format!("{MAPS_PREFIX}{id}"))
            .map(String::as_str)
    }

    pub(crate) fn pin_digest(&self, id: Uuid) -> Option<&str> {
        self.map_pins.get(&id).map(String::as_str)
    }

    pub(crate) fn bible_digest(&self, id: Uuid) -> Option<&str> {
        self.settings
            .get(&format!("{BIBLE_PREFIX}records/{id}"))
            .map(String::as_str)
    }
}

pub(crate) fn planning_record_matches(value: &impl Serialize, baseline: &str) -> bool {
    serde_json::to_value(value)
        .and_then(|value| digest(&value))
        .is_ok_and(|actual| actual == baseline)
}

pub fn reconcile(
    current: &Project,
    incoming: &Project,
    choices: &Resolutions,
) -> serde_json::Result<Option<Review>> {
    if current.id != incoming.id {
        return Ok(None);
    }
    let mut local = Content::new(current)?;
    let mut remote = Content::new(incoming)?;
    let legacy_bible = [
        current.handoff_ancestor.as_ref(),
        incoming.handoff_ancestor.as_ref(),
    ]
    .into_iter()
    .flatten()
    .any(|base| base.settings.contains_key("story_bible"));
    if legacy_bible {
        for content in [&mut local, &mut remote] {
            let mut settings: Map<_, _> =
                std::mem::take(&mut content.settings).into_iter().collect();
            join_bible(&mut settings);
            content.settings = settings.into_iter().collect();
        }
    }
    let local_revision = local.manifest(current.id)?;
    let remote_revision = remote.manifest(current.id)?;
    let Some(base) = common_ancestor(current, incoming, &local_revision, &remote_revision) else {
        return Ok(None);
    };
    let lineage = digest(&serde_json::to_value(base)?)?;
    let prior = current
        .handoff_decisions
        .as_ref()
        .filter(|decisions| decisions.version == DECISIONS_VERSION && decisions.lineage == lineage);
    let mut merge = Merge {
        choices,
        prior,
        decisions: BTreeMap::new(),
        trash_decisions: BTreeMap::new(),
        presence_decisions: BTreeMap::new(),
        order_decisions: BTreeMap::new(),
        subtree_decisions: BTreeMap::new(),
        review: Review::default(),
    };
    let current_trash = trash_root(current);
    let incoming_trash = trash_root(incoming);
    let trash_roots = [current_trash, incoming_trash];
    let subtrees = match subtree_conflicts(base, [&local_revision, &remote_revision], trash_roots) {
        Ok(subtrees) => subtrees,
        Err(problem) => {
            merge.review.structural_problem = Some(problem);
            return Ok(Some(merge.review));
        }
    };
    let revisions = [&local_revision, &remote_revision];
    if let Some(prior) = prior {
        for (&root, decision) in &prior.subtrees {
            if !base.items.contains_key(&root)
                || decision
                    .additional_members
                    .iter()
                    .any(|id| base.items.contains_key(id))
                || !decision.has_reviewed_conflict()
            {
                continue;
            }
            let mut known = subtree_members(base, root);
            known.extend(&decision.additional_members);
            let (local, peer) = (
                subtree_state(revisions[0], root, &known)?,
                subtree_state(revisions[1], root, &known)?,
            );
            if local.is_none() || peer.is_none() {
                merge.review.structural_problem = Some(subtree_fallback(
                    "A known descendant moved across a previously reviewed subtree boundary.",
                ));
                return Ok(Some(merge.review));
            }
            if local.as_ref() == Some(&decision.states.accepted)
                && peer.as_ref() == Some(&decision.states.reviewed[1])
            {
                merge.subtree_decisions.insert(
                    root,
                    PendingSubtreeDecision {
                        kind: decision.kind,
                        additional_members: decision.additional_members.clone(),
                        states: PendingDecision::Carried(decision.states.clone()),
                    },
                );
            }
        }
    }
    let settings = merge.fields(
        "settings",
        "Project",
        &base.settings,
        (&local.settings, &local_revision.settings),
        (&remote.settings, &remote_revision.settings),
    );
    let ids: BTreeSet<_> = base
        .items
        .keys()
        .chain(local.nodes.keys())
        .chain(remote.nodes.keys())
        .copied()
        .collect();
    let mut merged = BTreeMap::new();
    let mut subtree_members = BTreeSet::new();
    let mut subtree_order = BTreeMap::new();
    for subtree in subtrees {
        let sources = [&local, &remote];
        let active = sources[subtree.active];
        let title = parent_label(Some(subtree.root), active);
        let (key, label) = match subtree.kind {
            SubtreeKind::Deleted => ("subtree-presence", "Subtree deletion"),
            SubtreeKind::Trashed => ("subtree-trash", "Move subtree to Trash or Edit"),
        };
        let key = format!("{}/{key}", subtree.root);
        let label = format!("{title} · {label}");
        let reusable = merge
            .subtree_decisions
            .get(&subtree.root)
            .is_some_and(|decision| decision.kind == subtree.kind);
        let choice = if reusable {
            merge
                .review
                .changes
                .push(format!("Previously resolved · {label}"));
            Version::Current
        } else {
            merge.subtree_decisions.remove(&subtree.root);
            if choices.contains_key(&key) {
                let mut known = subtree.original.clone();
                known.extend(&subtree.sides[0]);
                known.extend(&subtree.sides[1]);
                if let (Some(local), Some(peer)) = (
                    subtree_state(revisions[0], subtree.root, &known)?,
                    subtree_state(revisions[1], subtree.root, &known)?,
                ) {
                    merge.subtree_decisions.insert(
                        subtree.root,
                        PendingSubtreeDecision {
                            kind: subtree.kind,
                            additional_members: known
                                .difference(&subtree.original)
                                .copied()
                                .collect(),
                            states: PendingDecision::Explicit([local, peer]),
                        },
                    );
                }
            }
            merge.select(Delta::Conflict, key, label, || {
                let preview = |side: usize| {
                    if subtree.sides[side].is_empty() {
                        "Permanently deleted with its descendants".to_owned()
                    } else {
                        subtree_preview(subtree.root, sources[side])
                    }
                };
                (preview(0), preview(1))
            })
        };
        subtree_members.extend(subtree.original);
        for side in &subtree.sides {
            subtree_members.extend(side);
        }
        let selected = usize::from(choice == Version::Incoming);
        let source = sources[selected];
        for &id in &subtree.sides[selected] {
            merged.insert(id, source.nodes[&id].clone());
            subtree_order.insert(id, source.order(Some(id)).to_vec());
        }
    }
    for id in ids {
        if subtree_members.contains(&id) {
            continue;
        }
        let versions = [local.nodes.get(&id), remote.nodes.get(&id)];
        let revisions = [
            local_revision.items.get(&id),
            remote_revision.items.get(&id),
        ];
        let original = base.items.get(&id);
        let title = versions
            .iter()
            .flatten()
            .find_map(|node| node.fields.get("title")?.as_str())
            .unwrap_or("Removed item");
        let key = id.to_string();
        if original.is_some()
            && base.order(Some(id)).is_empty()
            && merge.carry_presence(id, title, [&local_revision, &remote_revision])?
        {
            if let Some(node) = versions[0] {
                merged.insert(id, node.clone());
            }
            continue;
        }
        match versions {
            [Some(first), Some(second)] => {
                let first_revision = revisions[0].unwrap();
                let second_revision = revisions[1].unwrap();
                if let Some(original) = original {
                    let local_trashed = current_trash.is_some()
                        && first.parent == current_trash
                        && original.parent != current_trash;
                    let remote_trashed = incoming_trash.is_some()
                        && second.parent == incoming_trash
                        && original.parent != incoming_trash;
                    let competing = match (local_trashed, remote_trashed) {
                        (true, false) => branch_changed(id, base, &remote_revision),
                        (false, true) => branch_changed(id, base, &local_revision),
                        _ => false,
                    };
                    let choice = merge.select_trash(
                        id,
                        title,
                        competing,
                        [base, &local_revision, &remote_revision],
                        || (node_preview(first, &local), node_preview(second, &remote)),
                    )?;
                    if let Some(choice) = choice {
                        let selected = if choice == Version::Current {
                            first
                        } else {
                            second
                        };
                        merged.insert(id, selected.clone());
                        continue;
                    }
                    if competing {
                        merge.review.structural_problem = Some(subtree_fallback(
                            "The competing Trash move could not be isolated to one subtree.",
                        ));
                        return Ok(Some(merge.review));
                    }
                }
                let empty = Digests::new();
                let fields = merge.fields(
                    &key,
                    title,
                    original.map_or(&empty, |item| &item.fields),
                    (&first.fields, &first_revision.fields),
                    (&second.fields, &second_revision.fields),
                );
                let placement = delta(
                    original.map(|item| &item.parent),
                    Some(&first.parent),
                    Some(&second.parent),
                );
                let parent_key = format!("{key}/parent");
                let parent_name = format!("{title} · Parent");
                let parent_previews = || {
                    (
                        parent_label(first.parent, &local),
                        parent_label(second.parent, &remote),
                    )
                };
                let parent_choice = if matches!(placement, Delta::Conflict) {
                    let versions =
                        [original, Some(first_revision), Some(second_revision)].map(|item| {
                            item.map(|item| {
                                item.parent
                                    .map_or_else(|| "root".to_owned(), |id| id.to_string())
                            })
                        });
                    merge.select_field(
                        versions.each_ref().map(Option::as_ref),
                        parent_key,
                        parent_name,
                        parent_previews,
                    )
                } else {
                    merge.select(placement, parent_key, parent_name, parent_previews)
                };
                let prefer_remote = !matches!(parent_choice, Version::Current)
                    || original
                        .is_some_and(|item| item == first_revision && item != second_revision);
                let modified_at = if prefer_remote {
                    &second.modified_at
                } else {
                    &first.modified_at
                }
                .clone();
                merged.insert(
                    id,
                    Node {
                        parent: match parent_choice {
                            Version::Current => first.parent,
                            Version::Incoming => second.parent,
                        },
                        fields,
                        modified_at,
                    },
                );
            }
            [None, None] => {
                merge
                    .review
                    .changes
                    .push(format!("Removed in both copies · {id}"));
            }
            _ => {
                let present = usize::from(versions[0].is_none());
                let side = [Version::Current, Version::Incoming][present];
                let change = match original {
                    None => Delta::One(side),
                    Some(_)
                        if branch_changed(
                            id,
                            base,
                            [&local_revision, &remote_revision][present],
                        ) =>
                    {
                        Delta::Conflict
                    }
                    Some(_) => Delta::One([Version::Incoming, Version::Current][present]),
                };
                let presence_key = format!("{key}/presence");
                if matches!(change, Delta::Conflict)
                    && choices.contains_key(&presence_key)
                    && base.order(Some(id)).is_empty()
                    && let (Some(local), Some(peer)) = (
                        local_revision.leaf_presence(id)?,
                        remote_revision.leaf_presence(id)?,
                    )
                {
                    merge
                        .presence_decisions
                        .insert(id, PendingDecision::Explicit([local, peer]));
                }
                let choice = merge.select(
                    change,
                    presence_key,
                    format!("{title} · Item presence"),
                    || {
                        let preview = |node: Option<&Node>| {
                            node.map_or_else(
                                || "Deleted".to_owned(),
                                |node| {
                                    preview(&Value::Object(
                                        node.fields.clone().into_iter().collect(),
                                    ))
                                },
                            )
                        };
                        (preview(versions[0]), preview(versions[1]))
                    },
                );
                if choice == side {
                    let node = versions[present].unwrap();
                    merged.insert(
                        id,
                        Node {
                            parent: node.parent,
                            fields: node.fields.clone(),
                            modified_at: node.modified_at.clone(),
                        },
                    );
                }
            }
        }
    }

    if merge
        .review
        .conflicts
        .iter()
        .all(|conflict| choices.contains_key(&conflict.key))
    {
        let mut membership: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for (id, node) in &merged {
            membership.entry(node.parent).or_default().insert(*id);
        }
        let mut orders = Orders::new();
        for (parent, members) in membership {
            if let Some(order) = parent.and_then(|id| subtree_order.remove(&id)) {
                orders.insert(parent, order);
                continue;
            }
            let current_order = local.order(parent);
            let incoming_order = remote.order(parent);
            let baseline = base.order(parent);
            let order = merge.order(
                parent,
                &members,
                baseline,
                [(current_order, &local), (incoming_order, &remote)],
            )?;
            orders.insert(parent, order);
        }
        if merge
            .review
            .conflicts
            .iter()
            .all(|conflict| choices.contains_key(&conflict.key))
        {
            match assemble(current, incoming, settings, merged, &orders) {
                Ok(mut result) => {
                    result.handoff_ancestor = Some(base.clone());
                    let (trash, presence, subtrees) = if merge.trash_decisions.is_empty()
                        && merge.presence_decisions.is_empty()
                        && merge.subtree_decisions.is_empty()
                    {
                        (BTreeMap::new(), BTreeMap::new(), BTreeMap::new())
                    } else {
                        let accepted = Ancestor::capture(&result)?;
                        (
                            finish_leaf_decisions(
                                &accepted,
                                merge.trash_decisions,
                                Ancestor::leaf_token,
                            )?,
                            finish_leaf_decisions(
                                &accepted,
                                merge.presence_decisions,
                                Ancestor::leaf_presence,
                            )?,
                            finish_subtree_decisions(base, &accepted, merge.subtree_decisions)?,
                        )
                    };
                    if !merge.decisions.is_empty()
                        || !trash.is_empty()
                        || !presence.is_empty()
                        || !merge.order_decisions.is_empty()
                        || !subtrees.is_empty()
                    {
                        result.handoff_decisions = Some(ConflictDecisions {
                            version: DECISIONS_VERSION,
                            lineage,
                            fields: merge.decisions,
                            trash,
                            presence,
                            sibling_order: merge.order_decisions,
                            subtrees,
                        });
                    }
                    merge.review.result = Some(result);
                }
                Err(problem) => merge.review.structural_problem = Some(problem),
            }
        }
    }
    Ok(Some(merge.review))
}

fn finish_leaf_decisions<State: Eq>(
    accepted: &Ancestor,
    pending: BTreeMap<Uuid, PendingDecision<State>>,
    state: impl Fn(&Ancestor, Uuid) -> serde_json::Result<Option<State>>,
) -> serde_json::Result<BTreeMap<Uuid, StateDecision<State>>> {
    let mut decisions = BTreeMap::new();
    for (id, pending) in pending {
        let Some(token) = state(accepted, id)? else {
            continue;
        };
        match pending {
            PendingDecision::Explicit(reviewed) => {
                decisions.insert(
                    id,
                    StateDecision {
                        reviewed,
                        accepted: token,
                    },
                );
            }
            PendingDecision::Carried(decision) if decision.accepted == token => {
                decisions.insert(id, decision);
            }
            PendingDecision::Carried(_) => {}
        }
    }
    Ok(decisions)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum SubtreeKind {
    Deleted,
    Trashed,
}

impl SubtreeDecision {
    fn has_reviewed_conflict(&self) -> bool {
        let absent = self
            .states
            .reviewed
            .iter()
            .filter(|state| **state == ScopePresence::Absent)
            .count();
        match self.kind {
            SubtreeKind::Deleted => absent == 1,
            SubtreeKind::Trashed => {
                absent == 0
                    && self.states.accepted != ScopePresence::Absent
                    && self.states.reviewed[0] != self.states.reviewed[1]
            }
        }
    }
}

fn subtree_state(
    revision: &Ancestor,
    root: Uuid,
    known: &BTreeSet<Uuid>,
) -> serde_json::Result<Option<ScopePresence>> {
    let Some(item) = revision.items.get(&root) else {
        return Ok((!known.iter().any(|id| revision.items.contains_key(id)))
            .then_some(ScopePresence::Absent));
    };
    let members = subtree_members(revision, root);
    if known
        .difference(&members)
        .any(|id| revision.items.contains_key(id))
    {
        return Ok(None);
    }
    let order = revision.order(item.parent);
    let Some(position) = order.iter().position(|id| *id == root) else {
        return Ok(None);
    };
    let before: BTreeSet<_> = order[..position].iter().collect();
    let after: BTreeSet<_> = order[position + 1..].iter().collect();
    let mut ancestry = Vec::new();
    let mut parent = item.parent;
    while let Some(id) = parent {
        ancestry.push(id);
        parent = revision.items.get(&id).and_then(|parent| parent.parent);
    }
    let nodes: Vec<_> = members
        .iter()
        .map(|id| (id, &revision.items[id], revision.order(Some(*id))))
        .collect();
    digest(&serde_json::to_value((
        root, ancestry, before, after, nodes,
    ))?)
    .map(|token| Some(ScopePresence::Present(token)))
}

fn finish_subtree_decisions(
    base: &Ancestor,
    accepted: &Ancestor,
    pending: BTreeMap<Uuid, PendingSubtreeDecision>,
) -> serde_json::Result<BTreeMap<Uuid, SubtreeDecision>> {
    let mut decisions = BTreeMap::new();
    for (
        root,
        PendingSubtreeDecision {
            kind,
            additional_members,
            states,
        },
    ) in pending
    {
        let mut known = subtree_members(base, root);
        known.extend(&additional_members);
        let Some(token) = subtree_state(accepted, root, &known)? else {
            continue;
        };
        let states = match states {
            PendingDecision::Explicit(reviewed) => StateDecision {
                reviewed,
                accepted: token,
            },
            PendingDecision::Carried(decision) if decision.accepted == token => decision,
            PendingDecision::Carried(_) => continue,
        };
        decisions.insert(
            root,
            SubtreeDecision {
                kind,
                additional_members,
                states,
            },
        );
    }
    Ok(decisions)
}

struct SubtreeConflict {
    root: Uuid,
    active: usize,
    kind: SubtreeKind,
    original: BTreeSet<Uuid>,
    sides: [BTreeSet<Uuid>; 2],
}

fn subtree_conflicts(
    base: &Ancestor,
    branches: [&Ancestor; 2],
    trash_roots: [Option<Uuid>; 2],
) -> Result<Vec<SubtreeConflict>, String> {
    let mut scopes = Vec::new();
    for active in 0..2 {
        let other = 1 - active;
        let kept = branches[active];
        let changed = branches[other];
        for (&root, item) in &base.items {
            let active_item = kept.items.get(&root);
            let other_item = changed.items.get(&root);
            let had_children = !base.order(Some(root)).is_empty();
            let has_children = branches
                .iter()
                .any(|revision| !revision.order(Some(root)).is_empty());
            let moved_to_trash = |side: usize, version: Option<&ItemRevision>| {
                let trash = trash_roots[side];
                trash.is_some()
                    && version
                        .is_some_and(|revision| revision.parent == trash && item.parent != trash)
            };
            let kind = if other_item.is_none()
                && had_children
                && item
                    .parent
                    .is_none_or(|parent| changed.items.contains_key(&parent))
            {
                // Start at the outermost deletion. Child conflicts belong to that subtree.
                SubtreeKind::Deleted
            } else if (had_children || has_children)
                && moved_to_trash(other, other_item)
                && !moved_to_trash(active, active_item)
            {
                SubtreeKind::Trashed
            } else {
                continue;
            };
            if active_item.is_none() {
                if kind == SubtreeKind::Deleted {
                    let diverged_survivor = subtree_members(base, root)
                        .into_iter()
                        .any(|id| kept.items.contains_key(&id) != changed.items.contains_key(&id));
                    if diverged_survivor {
                        return Err(subtree_fallback(
                            "A descendant moved outside a deleted subtree boundary.",
                        ));
                    }
                }
                continue;
            }
            if branch_changed(root, base, kept) {
                scopes.push(SubtreeConflict {
                    root,
                    active,
                    kind,
                    original: subtree_members(base, root),
                    sides: branches.map(|revision| {
                        if revision.items.contains_key(&root) {
                            subtree_members(revision, root)
                        } else {
                            BTreeSet::new()
                        }
                    }),
                });
            }
        }
    }

    let mut claimed = BTreeSet::new();
    for scope in &scopes {
        let mut all = scope.original.clone();
        all.extend(&scope.sides[0]);
        all.extend(&scope.sides[1]);
        if all.iter().any(|id| !claimed.insert(*id)) {
            return Err(subtree_fallback("The affected subtree scopes overlap."));
        }
    }
    for scope in &scopes {
        let mut all = scope.original.clone();
        all.extend(&scope.sides[0]);
        all.extend(&scope.sides[1]);
        let active = branches[scope.active];
        let moved_root = base.items[&scope.root].parent != active.items[&scope.root].parent;
        let crossing = branches
            .iter()
            .zip(&scope.sides)
            .any(|(revision, members)| {
                all.difference(members)
                    .any(|id| revision.items.contains_key(id))
                    || members
                        .difference(&scope.original)
                        .any(|id| base.items.contains_key(id))
            });
        if crossing {
            return Err(subtree_fallback(
                "An item moved across an affected subtree boundary.",
            ));
        }
        if moved_root {
            return Err(subtree_fallback(
                "The retained subtree root moved to another parent.",
            ));
        }
    }
    Ok(scopes)
}

fn subtree_members(revision: &Ancestor, root: Uuid) -> BTreeSet<Uuid> {
    let mut members = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        members.insert(id);
        pending.extend(revision.order(Some(id)));
    }
    members
}

fn subtree_fallback(reason: &str) -> String {
    format!("{reason} Save the incoming and current versions as separate copies to preserve both.")
}

fn subtree_preview(root: Uuid, source: &Content) -> String {
    let mut pending = vec![(root, 0)];
    let mut rows = vec![format!(
        "Parent: {}",
        parent_label(source.nodes[&root].parent, source)
    )];
    while let Some((id, depth)) = pending.pop() {
        let indent = "  ".repeat(depth);
        rows.push(format!("{indent}{}", parent_label(Some(id), source)));
        if let Some(text) = source.nodes[&id]
            .fields
            .get("text")
            .and_then(|body| body["text"].as_str())
            && !text.is_empty()
        {
            rows.push(format!(
                "{indent}{}",
                preview(&Value::String(text.to_owned()))
            ));
        }
        pending.extend(
            source
                .order(Some(id))
                .iter()
                .rev()
                .map(|child| (*child, depth + 1)),
        );
        if rows.len() > 100 {
            rows.push("… Open this copy to inspect the remaining descendants.".into());
            break;
        }
    }
    rows.join("\n")
}

fn trash_root(project: &Project) -> Option<Uuid> {
    project
        .items
        .iter()
        .find(|item| item.kind == Kind::Trash)
        .map(|item| item.id)
}

fn node_preview(node: &Node, content: &Content) -> String {
    format!(
        "Parent: {}\n{}",
        parent_label(node.parent, content),
        preview(&Value::Object(node.fields.clone().into_iter().collect())),
    )
}

fn branch_changed(id: Uuid, base: &Ancestor, branch: &Ancestor) -> bool {
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        let before = &base.items[&id];
        let Some(after) = branch.items.get(&id) else {
            return true;
        };
        if before != after || base.order(Some(id)) != branch.order(Some(id)) {
            return true;
        }
        let old = base.order(before.parent);
        let new = branch.order(after.parent);
        if old != new
            && old.iter().any(|other| {
                (other != &id)
                    && orientation(old, id, *other)
                        .zip(orientation(new, id, *other))
                        .is_some_and(|(first, second)| first != second)
            })
        {
            return true;
        }
        pending.extend(base.order(Some(id)));
    }
    false
}

fn orientation(order: &[Uuid], first: Uuid, second: Uuid) -> Option<bool> {
    let first = order.iter().position(|id| *id == first)?;
    let second = order.iter().position(|id| *id == second)?;
    Some(first < second)
}

struct Merge<'a> {
    choices: &'a Resolutions,
    prior: Option<&'a ConflictDecisions>,
    decisions: BTreeMap<String, FieldDecision>,
    trash_decisions: BTreeMap<Uuid, PendingDecision<String>>,
    presence_decisions: BTreeMap<Uuid, PendingDecision<ScopePresence>>,
    order_decisions: BTreeMap<String, StateDecision<String>>,
    subtree_decisions: BTreeMap<Uuid, PendingSubtreeDecision>,
    review: Review,
}

impl Merge<'_> {
    fn select(
        &mut self,
        delta: Delta,
        key: String,
        label: String,
        previews: impl FnOnce() -> (String, String),
    ) -> Version {
        match delta {
            Delta::Unchanged => Version::Current,
            Delta::One(side) => {
                let side_label = if side == Version::Current {
                    "Current"
                } else {
                    "Incoming"
                };
                self.review.changes.push(format!("{side_label} · {label}"));
                side
            }
            Delta::Both => {
                self.review.changes.push(format!("Both · {label}"));
                Version::Current
            }
            Delta::Conflict => {
                let (current, incoming) = previews();
                let choice = self.choices.get(&key).copied().unwrap_or(Version::Current);
                self.review.conflicts.push(Conflict {
                    key,
                    label,
                    current,
                    incoming,
                });
                choice
            }
        }
    }

    fn carry_presence(
        &mut self,
        id: Uuid,
        title: &str,
        [current, incoming]: [&Ancestor; 2],
    ) -> serde_json::Result<bool> {
        let Some(prior) = self.prior.and_then(|decisions| decisions.presence.get(&id)) else {
            return Ok(false);
        };
        let (Some(local), Some(peer)) = (current.leaf_presence(id)?, incoming.leaf_presence(id)?)
        else {
            return Ok(false);
        };
        if prior.accepted != local
            || prior.reviewed[1] != peer
            || prior
                .reviewed
                .iter()
                .filter(|state| **state == ScopePresence::Absent)
                .count()
                != 1
        {
            return Ok(false);
        }
        if local != peer {
            self.review
                .changes
                .push(format!("Previously resolved · {title} · Item presence"));
        }
        self.presence_decisions
            .insert(id, PendingDecision::Carried(prior.clone()));
        Ok(true)
    }

    fn select_trash(
        &mut self,
        id: Uuid,
        title: &str,
        competing: bool,
        [base, current, incoming]: [&Ancestor; 3],
        previews: impl FnOnce() -> (String, String),
    ) -> serde_json::Result<Option<Version>> {
        let prior = self.prior.and_then(|decisions| decisions.trash.get(&id));
        if (!competing && prior.is_none()) || !base.order(Some(id)).is_empty() {
            return Ok(None);
        }
        let (Some(local), Some(peer)) = (current.leaf_token(id)?, incoming.leaf_token(id)?) else {
            return Ok(None);
        };

        let label = format!("{title} · Move to Trash or Edit");
        if let Some(prior) = prior
            && prior.accepted == local
            && prior.reviewed[1] == peer
            && prior.reviewed[0] != peer
        {
            if competing {
                self.review
                    .changes
                    .push(format!("Previously resolved · {label}"));
            }
            self.trash_decisions
                .insert(id, PendingDecision::Carried(prior.clone()));
            return Ok(Some(Version::Current));
        }
        if !competing {
            return Ok(None);
        }

        let key = format!("{id}/trash");
        if self.choices.contains_key(&key) {
            self.trash_decisions
                .insert(id, PendingDecision::Explicit([local, peer]));
        }
        Ok(Some(self.select(Delta::Conflict, key, label, previews)))
    }

    fn select_field(
        &mut self,
        [base, current, incoming]: [Option<&String>; 3],
        key: String,
        label: String,
        previews: impl FnOnce() -> (String, String),
    ) -> Version {
        let change = delta(base, current, incoming);
        if let Some(decision) = self.prior.and_then(|prior| prior.fields.get(&key))
            && decision.matches(base, current, incoming)
        {
            if matches!(change, Delta::Conflict) {
                self.review
                    .changes
                    .push(format!("Previously resolved · {label}"));
            }
            self.decisions.insert(key, decision.clone());
            return Version::Current;
        }

        if matches!(change, Delta::Conflict)
            && let Some(choice) = self.choices.get(&key)
        {
            let accepted = match choice {
                Version::Current => current,
                Version::Incoming => incoming,
            };
            self.decisions.insert(
                key.clone(),
                FieldDecision {
                    reviewed_current: current.cloned(),
                    reviewed_incoming: incoming.cloned(),
                    accepted: accepted.cloned(),
                },
            );
        }
        self.select(change, key, label, previews)
    }

    fn fields(
        &mut self,
        key: &str,
        label: &str,
        base: &Digests,
        current: (&Fields, &Digests),
        incoming: (&Fields, &Digests),
    ) -> Fields {
        let fields: BTreeSet<_> = base
            .keys()
            .chain(current.0.keys())
            .chain(incoming.0.keys())
            .collect();
        let mut merged = Fields::new();
        for field in fields {
            let local = current.0.get(field);
            let remote = incoming.0.get(field);
            let record_name = |field_name| {
                local
                    .or(remote)
                    .and_then(|value| value.get(field_name))
                    .and_then(Value::as_str)
                    .unwrap_or(field.as_str())
            };
            let name = match field.as_str() {
                "text" => "Document body",
                "notes" => "Inspector notes",
                "importedAttachments" => "Attachments",
                "isExpanded" => "Binder expansion",
                "text_snapshots" => "Snapshots",
                "maps/order" => "Map order",
                "story_bible/records/order" => "Story Reference record order",
                "story_bible/categories/order" => "Story Reference category order",
                "story_bible/fields/order" => "Story Reference field order",
                other if other.starts_with(MAPS_PREFIX) => record_name("title"),
                other if other.starts_with(BIBLE_PREFIX) => record_name("name"),
                other => other,
            };
            let version = self.select_field(
                [base.get(field), current.1.get(field), incoming.1.get(field)],
                format!("{key}/field/{field}"),
                format!("{label} · {name}"),
                || {
                    let show =
                        |value: Option<&Value>| value.map_or_else(|| "Removed".to_owned(), preview);
                    (show(local), show(remote))
                },
            );
            if let Some(value) = match version {
                Version::Current => local,
                Version::Incoming => remote,
            } {
                merged.insert(field.clone(), value.clone());
            }
        }
        merged
    }

    fn order(
        &mut self,
        parent: Option<Uuid>,
        members: &BTreeSet<Uuid>,
        base: &[Uuid],
        versions: [(&[Uuid], &Content); 2],
    ) -> serde_json::Result<Vec<Uuid>> {
        let [(current, local), (incoming, remote)] = versions;
        let same_membership = [base, current, incoming].into_iter().all(|order| {
            order.len() == members.len() && order.iter().all(|id| members.contains(id))
        });
        let label = format!("{} · Binder order", parent_label(parent, local));
        let key = format!("order/{parent:?}");
        if same_membership
            && let Some(prior) = self
                .prior
                .and_then(|decisions| decisions.sibling_order.get(&key))
        {
            let current_token = order_token(parent, current)?;
            let incoming_token = order_token(parent, incoming)?;
            if prior.accepted == current_token
                && prior.reviewed[1] == incoming_token
                && prior.reviewed[0] != prior.reviewed[1]
                && prior.reviewed.contains(&prior.accepted)
            {
                if current_token != incoming_token {
                    self.review
                        .changes
                        .push(format!("Previously resolved · {label}"));
                }
                self.order_decisions.insert(key, prior.clone());
                return Ok(current.to_vec());
            }
        }
        let filtered = |source: &[Uuid]| {
            source
                .iter()
                .filter(|id| members.contains(id))
                .copied()
                .collect::<Vec<_>>()
        };
        let base = filtered(base);
        let current = filtered(current);
        let incoming = filtered(incoming);
        let change = delta(Some(&base), Some(&current), Some(&incoming));
        match change {
            Delta::Unchanged | Delta::Both if current.len() == members.len() => {
                self.select(change, key, label, || unreachable!());
                return Ok(current);
            }
            Delta::One(side) => {
                let order = if side == Version::Current {
                    &current
                } else {
                    &incoming
                };
                if order.len() == members.len() {
                    self.select(change, key, label, || unreachable!());
                    return Ok(order.clone());
                }
            }
            _ => {}
        }

        if let Some(order) = merge_order(members, &base, &current, &incoming) {
            self.review.changes.push(format!("Combined · {label}"));
            return Ok(order);
        }
        let list = |order: &[Uuid], source: &Content| {
            order
                .iter()
                .map(|id| parent_label(Some(*id), source))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let explicit = self.choices.contains_key(&key);
        let choice = self.select(Delta::Conflict, key.clone(), label, || {
            (list(&current, local), list(&incoming, remote))
        });
        if same_membership {
            let selected = if choice == Version::Current {
                &current
            } else {
                &incoming
            };
            if explicit {
                self.order_decisions.insert(
                    key,
                    StateDecision {
                        reviewed: [
                            order_token(parent, &current)?,
                            order_token(parent, &incoming)?,
                        ],
                        accepted: order_token(parent, selected)?,
                    },
                );
            }
            return Ok(selected.clone());
        }
        let (preferred, other) = match choice {
            Version::Current => (current, incoming),
            Version::Incoming => (incoming, current),
        };
        // Keep the chosen relative order and still retain independently added items.
        let preferred_pairs = preferred.windows(2).map(|pair| (pair[0], pair[1]));
        let order = sorted_order(
            members,
            preferred_pairs.chain(
                other
                    .windows(2)
                    .filter(|pair| !preferred.contains(&pair[0]) && !preferred.contains(&pair[1]))
                    .map(|pair| (pair[0], pair[1])),
            ),
        );
        Ok(order.expect("disjoint acyclic order constraints"))
    }
}

fn order_token(parent: Option<Uuid>, order: &[Uuid]) -> serde_json::Result<String> {
    digest(&serde_json::to_value((parent, order))?)
}

fn merge_order(
    members: &BTreeSet<Uuid>,
    base: &[Uuid],
    current: &[Uuid],
    incoming: &[Uuid],
) -> Option<Vec<Uuid>> {
    let current_items: BTreeSet<_> = current.iter().copied().collect();
    let incoming_items: BTreeSet<_> = incoming.iter().copied().collect();
    let current_common = current.iter().filter(|id| incoming_items.contains(id));
    let incoming_common = incoming.iter().filter(|id| current_items.contains(id));
    if current_common.eq(incoming_common) {
        // Independent insertions with an unchanged shared order need only adjacent constraints.
        return sorted_order(
            members,
            current
                .windows(2)
                .chain(incoming.windows(2))
                .map(|pair| (pair[0], pair[1])),
        );
    }

    let positions = |order: &[Uuid]| {
        order
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index))
            .collect::<BTreeMap<_, _>>()
    };
    let positions = [positions(base), positions(current), positions(incoming)];
    let mut edges = Vec::new();
    for (index, first) in members.iter().enumerate() {
        for second in members.iter().skip(index + 1) {
            let [base, local, remote] = positions
                .each_ref()
                .map(|position| Some(position.get(first)? < position.get(second)?));
            let orientation = match (local, remote) {
                (Some(local), Some(remote)) => {
                    match delta(base.as_ref(), Some(&local), Some(&remote)) {
                        Delta::Conflict => return None,
                        Delta::One(Version::Incoming) => Some(remote),
                        _ => Some(local),
                    }
                }
                _ => local.or(remote),
            };
            match orientation {
                Some(true) => edges.push((*first, *second)),
                Some(false) => edges.push((*second, *first)),
                None => {}
            }
        }
    }
    sorted_order(members, edges)
}

fn sorted_order(
    members: &BTreeSet<Uuid>,
    edges: impl IntoIterator<Item = (Uuid, Uuid)>,
) -> Option<Vec<Uuid>> {
    let mut incoming: BTreeMap<_, usize> = members.iter().map(|id| (*id, 0)).collect();
    let mut outgoing: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (before, after) in edges {
        *incoming.get_mut(&after).unwrap() += 1;
        outgoing.entry(before).or_default().push(after);
    }
    let mut ready: BTreeSet<_> = incoming
        .iter()
        .filter_map(|(id, degree)| (*degree == 0).then_some(*id))
        .collect();
    let mut order = Vec::with_capacity(members.len());
    while let Some(id) = ready.pop_first() {
        order.push(id);
        for successor in outgoing.remove(&id).into_iter().flatten() {
            let degree = incoming.get_mut(&successor).unwrap();
            *degree -= 1;
            if *degree == 0 {
                ready.insert(successor);
            }
        }
    }
    (order.len() == members.len()).then_some(order)
}

fn assemble(
    current: &Project,
    incoming: &Project,
    settings: Fields,
    mut nodes: BTreeMap<Uuid, Node>,
    orders: &Orders,
) -> Result<Project, String> {
    fn item(id: Uuid, nodes: &mut BTreeMap<Uuid, Node>, orders: &Orders) -> Value {
        let node = nodes.remove(&id).expect("each merged node is visited once");
        let mut data: Map<_, _> = node.fields.into_iter().collect();
        for group in ["text", "notes"] {
            if let Some(Value::Object(fields)) = data.remove(group) {
                data.extend(fields);
            }
        }
        if let Some(timestamp) = node.modified_at {
            data.insert("modified_at".into(), timestamp);
        }
        data.insert("id".into(), Value::String(id.to_string()));
        let children = orders
            .get(&Some(id))
            .into_iter()
            .flatten()
            .map(|child| item(*child, nodes, orders))
            .collect();
        data.insert("children".into(), Value::Array(children));
        Value::Object(data)
    }
    let mut data: Map<_, _> = settings.into_iter().collect();
    data.insert("id".into(), Value::String(current.id.to_string()));
    let maps = join_records(&mut data, MAPS_PREFIX);
    data.insert("maps".into(), Value::Array(maps));
    join_bible(&mut data);
    let roots = orders
        .get(&None)
        .into_iter()
        .flatten()
        .map(|root| item(*root, &mut nodes, orders))
        .collect();
    if !nodes.is_empty() {
        return Err("The combined hierarchy leaves items without a parent or creates a cycle. Review your choices or save the versions as separate projects.".into());
    }
    data.insert("items".into(), Value::Array(roots));
    let mut project: Project =
        serde_json::from_value(Value::Object(data)).map_err(|error| error.to_string())?;
    for record in current
        .story_bible
        .records
        .iter()
        .chain(&incoming.story_bible.records)
    {
        if record.kind == crate::planning::RecordKind::Place
            && project.story_bible.record(record.id).is_none()
        {
            // The reviewed Story Reference result removed the Place. Pins retained
            // from the other copy still need the last displayed name.
            let source = if current.story_bible.record(record.id).is_some() {
                &current.story_bible
            } else {
                &incoming.story_bible
            };
            crate::maps::detach_place(&mut project.maps, source, record.id);
            for timeline in
                project
                    .timeline
                    .iter_mut()
                    .chain(project.story_series.iter_mut().flat_map(|series| {
                        series
                            .books
                            .iter_mut()
                            .filter_map(|book| book.timeline.as_mut())
                    }))
            {
                timeline.detach_bible_record(record.id);
            }
        }
    }
    project.review_changed_map_backgrounds(current);
    project.validate().map_err(|error| error.to_string())?;
    Ok(project)
}

fn parent_label(parent: Option<Uuid>, source: &Content) -> String {
    let Some(id) = parent else {
        return "Project root".into();
    };
    source
        .nodes
        .get(&id)
        .and_then(|node| node.fields.get("title"))
        .and_then(Value::as_str)
        .map_or_else(|| id.to_string(), str::to_owned)
}

fn preview(value: &Value) -> String {
    let text = match value {
        Value::String(value) => value.clone(),
        other => serde_json::to_string_pretty(other).expect("JSON value serializes"),
    };
    let end = text
        .char_indices()
        .nth(6000)
        .map_or(text.len(), |(index, _)| index);
    if end == text.len() {
        text
    } else {
        format!(
            "{}\n… Preview shortened. Open the respective copy to inspect all content.",
            &text[..end]
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Attachment, Item};

    fn branches() -> (Project, Project, Uuid, Uuid, Uuid) {
        let mut current = Project::new("Shared");
        let draft = current.items[0].id;
        let first = current.items[0].children[0].id;
        let second = Item::new("Second", Kind::Text);
        let second_id = second.id;
        assert!(current.insert(second, draft, None));
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        let incoming = current.clone();
        (current, incoming, draft, first, second_id)
    }

    fn plan(current: &Project, incoming: &Project, choices: &Resolutions) -> Review {
        reconcile(current, incoming, choices).unwrap().unwrap()
    }

    #[test]
    fn independent_items_and_fields_preserve_stable_identity() {
        let (mut current, mut incoming, draft, first, second) = branches();
        current.get_mut(first).unwrap().text = "Local edit".into();
        incoming.get_mut(first).unwrap().notes = Some("Incoming notes".into());
        incoming.get_mut(second).unwrap().text = "Incoming edit".into();
        let review = plan(&current, &incoming, &Resolutions::new());
        assert!(review.conflicts.is_empty());
        assert!(
            review
                .changes
                .iter()
                .any(|change| change.starts_with("Current"))
        );
        assert!(
            review
                .changes
                .iter()
                .any(|change| change.starts_with("Incoming"))
        );
        let merged = review.result.unwrap();
        let children = &merged.get(draft).unwrap().children;
        assert_eq!(
            children.iter().map(|item| item.id).collect::<Vec<_>>(),
            [first, second]
        );
        assert_eq!(children[0].text, "Local edit");
        assert_eq!(children[0].notes.as_deref(), Some("Incoming notes"));
        assert_eq!(children[1].text, "Incoming edit");
    }

    #[test]
    fn competing_edits_and_trash_require_explicit_resolution() {
        let (mut current, mut incoming, draft, first, _) = branches();
        current.get_mut(first).unwrap().text = "Version A".into();
        incoming.get_mut(first).unwrap().text = "Version B".into();
        let review = plan(&current, &incoming, &Resolutions::new());
        assert!(review.result.is_none());
        let [conflict] = review.conflicts.as_slice() else {
            panic!("expected one content conflict")
        };
        assert!(conflict.current.contains("Version A"));
        assert!(conflict.incoming.contains("Version B"));
        let choices = Resolutions::from([(conflict.key.clone(), Version::Incoming)]);
        assert_eq!(
            plan(&current, &incoming, &choices)
                .result
                .unwrap()
                .get(first)
                .unwrap()
                .text,
            "Version B"
        );

        assert!(current.trash(&[first]));
        let review = plan(&current, &incoming, &Resolutions::new());
        assert!(review.result.is_none());
        let [conflict] = review.conflicts.as_slice() else {
            panic!("expected one Trash conflict")
        };
        assert!(conflict.current.contains("Trash"));
        assert!(conflict.incoming.contains("Version B"));
        let choices = Resolutions::from([(conflict.key.clone(), Version::Incoming)]);
        let resolved = plan(&current, &incoming, &choices).result.unwrap();
        assert!(
            resolved
                .get(draft)
                .unwrap()
                .children
                .iter()
                .any(|item| item.id == first)
        );
        assert_eq!(resolved.get(first).unwrap().text, "Version B");

        assert!(current.purge_trash_items(&[first]));
        let review = plan(&current, &incoming, &Resolutions::new());
        assert!(review.result.is_none());
        let [conflict] = review.conflicts.as_slice() else {
            panic!("expected one deletion conflict")
        };
        assert_eq!(conflict.current, "Deleted");
        let choices = Resolutions::from([(conflict.key.clone(), Version::Current)]);
        assert!(
            plan(&current, &incoming, &choices)
                .result
                .unwrap()
                .get(first)
                .is_none()
        );
    }

    #[test]
    fn trash_receipt_binds_the_accepted_merged_order() {
        let (mut current, mut peer, _, leaf, separate) = branches();
        let research = peer.items[1].id;
        let cleanup = Item::new("Peer file to trash", Kind::Text);
        let cleanup_id = cleanup.id;
        assert!(peer.insert(cleanup.clone(), research, None));
        assert!(current.insert(cleanup, research, None));
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        peer.handoff_ancestor = current.handoff_ancestor.clone();
        assert!(current.trash(&[leaf]));
        assert!(peer.trash(&[cleanup_id]));
        peer.get_mut(leaf).unwrap().text = "Edited by peer".into();

        let initial = plan(&current, &peer, &Resolutions::new());
        let [conflict] = initial.conflicts.as_slice() else {
            panic!("expected one leaf Trash conflict");
        };
        let choices = Resolutions::from([(conflict.key.clone(), Version::Current)]);
        let accepted = plan(&current, &peer, &choices).result.unwrap();
        assert_ne!(
            Ancestor::capture(&current)
                .unwrap()
                .leaf_token(leaf)
                .unwrap(),
            Ancestor::capture(&accepted)
                .unwrap()
                .leaf_token(leaf)
                .unwrap()
        );
        peer.get_mut(separate).unwrap().text = "Independent change".into();
        let later = plan(&accepted, &peer, &Resolutions::new());
        assert!(later.conflicts.is_empty());
        assert_eq!(
            later.result.unwrap().get(separate).unwrap().text,
            "Independent change"
        );
    }

    #[test]
    fn presence_receipt_binds_the_kept_leaf_in_its_merged_placement() {
        let (mut current, mut peer, draft, leaf, separate) = branches();
        current.get_mut(leaf).unwrap().text = "Local edit to leaf".into();
        assert!(peer.trash(&[leaf]));
        assert!(peer.purge_trash_items(&[leaf]));
        let addition = Item::new("New peer sibling", Kind::Text);
        let addition_id = addition.id;
        assert!(peer.insert(addition, draft, None));
        let initial = plan(&current, &peer, &Resolutions::new());
        let [conflict] = initial.conflicts.as_slice() else {
            panic!("expected one leaf presence conflict");
        };
        let choices = Resolutions::from([(conflict.key.clone(), Version::Current)]);
        let accepted = plan(&current, &peer, &choices).result.unwrap();
        assert!(accepted.get(addition_id).is_some());
        assert_ne!(
            Ancestor::capture(&current)
                .unwrap()
                .leaf_presence(leaf)
                .unwrap(),
            Ancestor::capture(&accepted)
                .unwrap()
                .leaf_presence(leaf)
                .unwrap()
        );

        peer.get_mut(separate).unwrap().text = "Independent change".into();
        let later = plan(&accepted, &peer, &Resolutions::new());
        assert!(later.conflicts.is_empty());
        let result = later.result.unwrap();
        assert_eq!(result.get(leaf).unwrap().text, "Local edit to leaf");
        assert_eq!(result.get(separate).unwrap().text, "Independent change");
    }

    #[test]
    fn manifest_is_compact_and_rejects_unverified_ancestry() {
        let (mut current, _, _, first, _) = branches();
        current.handoff_ancestor = None;
        let attachment = "A".repeat(24_000);
        current
            .get_mut(first)
            .unwrap()
            .attachments
            .push(Attachment {
                name: "Handoff.txt".into(),
                data_base64: attachment.clone(),
            });
        let ancestor = Ancestor::capture(&current).unwrap();
        let json = serde_json::to_string(&ancestor).unwrap();
        assert!(json.len() < 4000);
        assert!(!json.contains(&attachment));
        let mut incoming = current.clone();
        incoming.handoff_ancestor = Some(ancestor);
        incoming.get_mut(first).unwrap().text = "Transferred edit".into();
        assert!(
            plan(&current, &incoming, &Resolutions::new())
                .result
                .is_some()
        );
        current.title = "Local rename".into();
        assert!(
            reconcile(&current, &incoming, &Resolutions::new())
                .unwrap()
                .is_none()
        );
        current.handoff_ancestor = incoming.handoff_ancestor.clone();
        assert!(
            plan(&current, &incoming, &Resolutions::new())
                .result
                .is_some()
        );
        let base = incoming.handoff_ancestor.as_mut().unwrap();
        base.root_order.push(base.root_order[0]);
        assert!(
            reconcile(&current, &incoming, &Resolutions::new())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn identical_edits_and_independent_additions_apply_once() {
        let (mut current, mut incoming, draft, first, second) = branches();
        current.get_mut(first).unwrap().text = "Same edit".into();
        incoming.get_mut(first).unwrap().text = "Same edit".into();
        let local_addition = Item::new("Local", Kind::Text);
        let incoming_addition = Item::new("Incoming", Kind::Text);
        let local_id = local_addition.id;
        let incoming_id = incoming_addition.id;
        assert!(current.insert(local_addition, draft, Some(1)));
        assert!(incoming.insert(incoming_addition, draft, Some(1)));
        let review = plan(&current, &incoming, &Resolutions::new());
        assert!(review.conflicts.is_empty());
        assert!(
            review
                .changes
                .iter()
                .any(|change| change.starts_with("Both"))
        );
        let result = review.result.unwrap();
        let children: Vec<_> = result
            .get(draft)
            .unwrap()
            .children
            .iter()
            .map(|item| item.id)
            .collect();
        assert_eq!(children.len(), 4);
        assert_eq!(children[0], first);
        assert_eq!(children[3], second);
        assert!(children[1..3].contains(&local_id));
        assert!(children[1..3].contains(&incoming_id));
    }

    #[test]
    fn an_order_conflict_with_mixed_membership_cannot_create_a_receipt() {
        let (mut current, _, draft, a, b) = branches();
        let third = Item::new("Third", Kind::Text);
        let c = third.id;
        assert!(current.insert(third, draft, None));
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        let mut incoming = current.clone();
        assert!(current.file_items_beside(&[b], a, false));
        assert!(incoming.file_items_beside(&[c], b, false));
        let fourth = Item::new("New peer sibling", Kind::Text);
        let d = fourth.id;
        assert!(incoming.insert(fourth, draft, None));

        let initial = plan(&current, &incoming, &Resolutions::new());
        let [conflict] = initial.conflicts.as_slice() else {
            panic!("expected a Binder order conflict");
        };
        let choices = Resolutions::from([(conflict.key.clone(), Version::Current)]);
        let result = plan(&current, &incoming, &choices).result.unwrap();
        assert!(result.get(d).is_some());
        assert!(result.handoff_decisions.is_none());

        incoming.get_mut(b).unwrap().text = "Independent edit".into();
        let repeat = plan(&result, &incoming, &Resolutions::new());
        assert_eq!(repeat.conflicts.len(), 1);
        assert!(repeat.result.is_none());
    }

    #[test]
    fn hierarchy_cycles_prevent_reconciled_publication() {
        let mut current = Project::new("Folders");
        let draft = current.items[0].id;
        let folders = [
            Item::new("One", Kind::Folder),
            Item::new("Two", Kind::Folder),
        ];
        let [first, second] = folders.each_ref().map(|item| item.id);
        for folder in folders {
            assert!(current.insert(folder, draft, None));
        }
        current.handoff_ancestor = Some(Ancestor::capture(&current).unwrap());
        let mut incoming = current.clone();
        assert!(current.move_into(&[first], second, None));
        assert!(incoming.move_into(&[second], first, None));
        let review = plan(&current, &incoming, &Resolutions::new());
        assert!(review.result.is_none());
        assert!(review.structural_problem.unwrap().contains("cycle"));
    }
}

#[cfg(test)]
mod maps_tests {
    use super::*;
    use crate::{
        maps::{Map, MapPin, MapPosition},
        planning::{BibleRecord, RecordKind},
    };

    #[test]
    fn handoff_reviews_divergent_maps_and_place_deletion_independently() {
        let mut local = Project::new("Maps");
        let mut place = BibleRecord::new(RecordKind::Place);
        place.name = "City".into();
        let id = place.id;
        local.story_bible.records.push(place);
        let mut map = Map::new("Region", Uuid::new_v4());
        let mut pin = MapPin::new("Landmark", MapPosition { x: 30, y: 90 });
        pin.place = Some(id);
        map.pins.push(pin);
        local.maps.push(map);
        local.handoff_ancestor = Some(Ancestor::capture(&local).unwrap());
        let mut incoming = local.clone();
        local.maps[0].pins[0].position.x = 99;
        local.story_bible.records[0].name = "Local City".into();
        crate::maps::detach_place(&mut incoming.maps, &incoming.story_bible, id);
        incoming.story_bible.remove_record(id);

        let review = reconcile(&local, &incoming, &Resolutions::new())
            .unwrap()
            .unwrap();
        assert!(review.result.is_none());
        let map = review
            .conflicts
            .iter()
            .find(|conflict| conflict.label.contains("Region"))
            .unwrap();
        let place = review
            .conflicts
            .iter()
            .find(|conflict| conflict.label.contains("Local City"))
            .unwrap();
        let choices = [
            (map.key.clone(), Version::Current),
            (place.key.clone(), Version::Incoming),
        ]
        .into();
        let result = reconcile(&local, &incoming, &choices)
            .unwrap()
            .unwrap()
            .result
            .unwrap();
        assert!(result.story_bible.record(id).is_none());
        assert_eq!(result.maps[0].pins[0].label, "Local City");
        assert_eq!(result.maps[0].pins[0].place, None);
        assert_eq!(result.maps[0].pins[0].position.x, 99);
    }
}
