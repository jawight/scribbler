use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Side {
    Desktop,
    Mobile,
}

pub(super) struct Hierarchy<'a, 'input> {
    records: HashMap<Uuid, SourceRecord<'a, 'input>>,
    children: HashMap<Option<Uuid>, Vec<Uuid>>,
    order: Vec<Uuid>,
}

struct SourceRecord<'a, 'input> {
    node: Node<'a, 'input>,
    parent: Option<Uuid>,
    position: usize,
}

impl<'a, 'input> Hierarchy<'a, 'input> {
    pub(super) fn read(project: Node<'a, 'input>) -> io::Result<Self> {
        let (_, order) = pending::hierarchy(project)?;
        let binder = child(project, "Binder").expect("validated Binder");
        let mut records = HashMap::with_capacity(order.len());
        let mut children = HashMap::<_, Vec<_>>::new();
        let nodes = binder
            .descendants()
            .filter(|node| node.has_tag_name("BinderItem"));
        for (id, node) in order.iter().copied().zip(nodes) {
            let parent = node
                .parent()
                .filter(|container| *container != binder)
                .and_then(|container| container.parent())
                .map(|parent| {
                    Uuid::parse_str(parent.attribute("UUID").expect("validated parent UUID"))
                        .expect("validated parent identity")
                });
            let siblings = children.entry(parent).or_default();
            let position = siblings.len();
            siblings.push(id);
            records.insert(
                id,
                SourceRecord {
                    node,
                    parent,
                    position,
                },
            );
        }
        Ok(Self {
            records,
            children,
            order,
        })
    }

    pub(super) fn record(&self, id: Uuid) -> Option<Node<'a, 'input>> {
        self.records.get(&id).map(|record| record.node)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum RecordSource {
    Desktop(Uuid),
    Mobile(Uuid),
    Conflicts,
    ConflictDate(String),
    Untracked,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PayloadSource {
    Desktop(Uuid),
    Incoming(Uuid),
    Shared(Uuid),
    None,
}

#[derive(Debug)]
pub(super) struct PlannedItem {
    pub(super) record: RecordSource,
    pub(super) payload: PayloadSource,
    pub(super) children: Vec<Uuid>,
}

impl PlannedItem {
    fn new(record: RecordSource, payload: PayloadSource) -> Self {
        Self {
            record,
            payload,
            children: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub(super) struct Plan {
    pub(super) roots: Vec<Uuid>,
    pub(super) items: HashMap<Uuid, PlannedItem>,
    pub(super) obsolete_desktop: HashSet<Uuid>,
    reserved_ids: HashSet<Uuid>,
    date: String,
    recovery_group: Option<Uuid>,
}

impl Plan {
    /// Append a copy selected by content reconciliation, sharing the location
    /// and fresh identity pool used for unique-item recovery.
    pub(super) fn append_conflict_copy(
        &mut self,
        desktop: &Hierarchy<'_, '_>,
        mobile: &Hierarchy<'_, '_>,
        record: RecordSource,
        payload: PayloadSource,
    ) -> Uuid {
        let group = self.conflict_group(desktop, mobile);
        let id = self.fresh();
        self.items
            .get_mut(&group)
            .expect("placed conflict group")
            .children
            .push(id);
        self.items.insert(id, PlannedItem::new(record, payload));
        id
    }

    fn fresh(&mut self) -> Uuid {
        loop {
            let id = Uuid::new_v4();
            if self.reserved_ids.insert(id) {
                return id;
            }
        }
    }

    fn existing_record<'a, 'input>(
        &self,
        desktop: &Hierarchy<'a, 'input>,
        mobile: &Hierarchy<'a, 'input>,
        id: Uuid,
    ) -> Option<Node<'a, 'input>> {
        match self.items[&id].record {
            RecordSource::Desktop(id) => desktop.record(id),
            RecordSource::Mobile(id) => mobile.record(id),
            _ => None,
        }
    }

    fn conflict_group(&mut self, desktop: &Hierarchy<'_, '_>, mobile: &Hierarchy<'_, '_>) -> Uuid {
        if let Some(id) = self.recovery_group {
            return id;
        }
        let conflicts = self.roots.iter().copied().find(|&id| {
            self.existing_record(desktop, mobile, id)
                .is_some_and(|node| {
                    node.attribute("Type") == Some("Folder")
                        && text(node, "Title") == Some("Conflicts")
                })
        });
        let conflicts = conflicts.unwrap_or_else(|| {
            let position = self
                .roots
                .iter()
                .position(|&id| {
                    self.existing_record(desktop, mobile, id)
                        .is_some_and(|node| node.attribute("Type") == Some("ResearchFolder"))
                })
                .map_or(self.roots.len(), |index| index + 1);
            let id = self.fresh();
            self.roots.insert(position, id);
            self.items.insert(
                id,
                PlannedItem::new(RecordSource::Conflicts, PayloadSource::None),
            );
            id
        });
        let group = self.items[&conflicts].children.iter().copied().find(|&id| {
            self.existing_record(desktop, mobile, id)
                .and_then(|node| text(node, "Title"))
                == Some(self.date.as_str())
        });
        let group = group.unwrap_or_else(|| {
            let id = self.fresh();
            self.items
                .get_mut(&conflicts)
                .expect("placed Conflicts folder")
                .children
                .insert(0, id);
            self.items.insert(
                id,
                PlannedItem::new(
                    RecordSource::ConflictDate(self.date.clone()),
                    PayloadSource::None,
                ),
            );
            id
        });
        self.recovery_group = Some(group);
        group
    }
}

struct Planner<'a, 'desktop, 'desktop_input, 'mobile, 'mobile_input> {
    desktop: &'a Hierarchy<'desktop, 'desktop_input>,
    mobile: &'a Hierarchy<'mobile, 'mobile_input>,
    plan: Plan,
    parents: HashMap<Uuid, Option<Uuid>>,
}

pub(super) fn reconcile(
    base: Side,
    desktop: &Hierarchy<'_, '_>,
    mobile: &Hierarchy<'_, '_>,
    incoming_directories: &HashSet<Uuid>,
    conflict_date: &str,
) -> Plan {
    let mut planner = Planner {
        desktop,
        mobile,
        plan: Plan {
            roots: Vec::new(),
            items: HashMap::new(),
            obsolete_desktop: HashSet::new(),
            reserved_ids: desktop
                .order
                .iter()
                .chain(&mobile.order)
                .chain(incoming_directories)
                .copied()
                .collect(),
            date: conflict_date.to_owned(),
            recovery_group: None,
        },
        parents: HashMap::new(),
    };
    match base {
        Side::Desktop => {
            planner.seed(desktop, mobile, base, incoming_directories);
            planner.desktop_base(incoming_directories);
        }
        Side::Mobile => {
            planner.seed(mobile, desktop, base, incoming_directories);
            planner.mobile_base(incoming_directories);
        }
    }
    planner.plan.obsolete_desktop = desktop
        .order
        .iter()
        .copied()
        .filter(|id| !planner.plan.items.contains_key(id))
        .collect();
    planner.plan
}

#[derive(Default)]
struct Recovery {
    order: Vec<(Uuid, Uuid, PlannedItem)>,
    identities: HashMap<Uuid, Uuid>,
}

impl Recovery {
    fn push(&mut self, original: Uuid, identity: Uuid, item: PlannedItem) {
        self.order.push((original, identity, item));
        self.identities.insert(original, identity);
    }
}

impl Planner<'_, '_, '_, '_, '_> {
    fn seed(
        &mut self,
        source: &Hierarchy<'_, '_>,
        other: &Hierarchy<'_, '_>,
        side: Side,
        incoming: &HashSet<Uuid>,
    ) {
        self.plan.roots.clone_from(&source.children[&None]);
        for &id in &source.order {
            let source_record = &source.records[&id];
            let record = match side {
                Side::Desktop => RecordSource::Desktop(id),
                Side::Mobile => RecordSource::Mobile(id),
            };
            let payload = if other.records.contains_key(&id) {
                PayloadSource::Shared(id)
            } else {
                match side {
                    Side::Desktop => PayloadSource::Desktop(id),
                    Side::Mobile if incoming.contains(&id) => PayloadSource::Incoming(id),
                    Side::Mobile => PayloadSource::None,
                }
            };
            let mut item = PlannedItem::new(record, payload);
            if let Some(children) = source.children.get(&Some(id)) {
                item.children.clone_from(children);
            }
            self.plan.items.insert(id, item);
            self.parents.insert(id, source_record.parent);
        }
    }

    fn desktop_base(&mut self, incoming: &HashSet<Uuid>) {
        let mut recovered = Recovery::default();
        for &id in &self.mobile.order {
            if !incoming.contains(&id)
                || self.plan.items.contains_key(&id)
                || is_special(self.mobile.records[&id].node)
            {
                continue;
            }
            let item = PlannedItem::new(RecordSource::Mobile(id), PayloadSource::Incoming(id));
            if let Some((parent, position)) = self.direct(self.mobile, id, &recovered) {
                self.insert(id, item, parent, position);
            } else {
                recovered.push(id, id, item);
            }
        }

        let mut untracked: Vec<_> = incoming
            .iter()
            .copied()
            .filter(|id| {
                !self.desktop.records.contains_key(id) && !self.mobile.records.contains_key(id)
            })
            .collect();
        untracked.sort_unstable();
        for id in untracked {
            let identity = self.plan.fresh();
            recovered.push(
                id,
                identity,
                PlannedItem::new(RecordSource::Untracked, PayloadSource::Incoming(id)),
            );
        }
        self.finish_recovery(self.mobile, recovered);
    }

    fn mobile_base(&mut self, incoming: &HashSet<Uuid>) {
        let mut directory_recovery = Recovery::default();
        for &id in &self.desktop.order {
            if !incoming.contains(&id)
                || self.mobile.records.contains_key(&id)
                || is_special(self.desktop.records[&id].node)
            {
                continue;
            }
            let item = PlannedItem::new(RecordSource::Desktop(id), PayloadSource::Incoming(id));
            if let Some((parent, position)) = self.direct(self.desktop, id, &directory_recovery) {
                self.insert(id, item, parent, position);
            } else {
                let identity = self.plan.fresh();
                directory_recovery.push(id, identity, item);
            }
        }
        self.finish_recovery(self.desktop, directory_recovery);

        let mut record_recovery = Recovery::default();
        for &id in &self.desktop.order {
            if self.plan.items.contains_key(&id) || is_special(self.desktop.records[&id].node) {
                continue;
            }
            let item = PlannedItem::new(RecordSource::Desktop(id), PayloadSource::Desktop(id));
            if let Some((parent, position)) = self.direct(self.desktop, id, &record_recovery) {
                self.insert(id, item, parent, position);
            } else {
                record_recovery.push(id, id, item);
            }
        }
        self.finish_recovery(self.desktop, record_recovery);
        self.prune_mobile_trash(incoming);
    }

    fn direct(
        &self,
        source: &Hierarchy<'_, '_>,
        id: Uuid,
        recovery: &Recovery,
    ) -> Option<(Option<Uuid>, usize)> {
        let SourceRecord {
            parent, position, ..
        } = source.records[&id];
        if parent.is_some_and(|id| !self.parents.contains_key(&id)) {
            return None;
        }

        let siblings = &source.children[&parent];
        if position > 0
            && let Some((anchor_parent, anchor_position)) = self.location(siblings[position - 1])
        {
            return Some((anchor_parent, anchor_position + 1));
        }
        if position + 2 < siblings.len() {
            let following = siblings[position + 1];
            if let Some(location) = self.location(following) {
                return Some(location);
            }
            if parent.is_some() && recovery.identities.contains_key(&following) {
                return None;
            }
        }
        let position = if position == 0 {
            0
        } else {
            self.children(parent).len()
        };
        Some((parent, position))
    }

    fn location(&self, id: Uuid) -> Option<(Option<Uuid>, usize)> {
        let parent = *self.parents.get(&id)?;
        let position = self
            .children(parent)
            .iter()
            .position(|candidate| *candidate == id)
            .expect("placed identity in its parent's child list");
        Some((parent, position))
    }

    fn children(&self, parent: Option<Uuid>) -> &[Uuid] {
        match parent {
            Some(id) => &self.plan.items[&id].children,
            None => &self.plan.roots,
        }
    }

    fn children_mut(&mut self, parent: Option<Uuid>) -> &mut Vec<Uuid> {
        match parent {
            Some(id) => {
                &mut self
                    .plan
                    .items
                    .get_mut(&id)
                    .expect("placed parent")
                    .children
            }
            None => &mut self.plan.roots,
        }
    }

    fn insert(&mut self, id: Uuid, item: PlannedItem, parent: Option<Uuid>, position: usize) {
        self.children_mut(parent).insert(position, id);
        self.parents.insert(id, parent);
        self.plan.items.insert(id, item);
    }

    fn finish_recovery(&mut self, source: &Hierarchy<'_, '_>, recovery: Recovery) {
        if recovery.order.is_empty() {
            return;
        }
        let group = self.plan.conflict_group(self.desktop, self.mobile);
        for (original, identity, item) in recovery.order {
            let parent = source
                .records
                .get(&original)
                .and_then(|record| record.parent)
                .and_then(|parent| recovery.identities.get(&parent))
                .copied()
                .unwrap_or(group);
            let position = self.children(Some(parent)).len();
            self.insert(identity, item, Some(parent), position);
        }
    }

    fn prune_mobile_trash(&mut self, incoming: &HashSet<Uuid>) {
        let trash = self.plan.roots.iter().copied().find(|&id| {
            self.plan
                .existing_record(self.desktop, self.mobile, id)
                .is_some_and(|node| node.attribute("Type") == Some("TrashFolder"))
        });
        let Some(trash) = trash else { return };
        let mut retained_parents = vec![trash];
        while let Some(parent) = retained_parents.pop() {
            let children = std::mem::take(self.children_mut(Some(parent)));
            let mut candidates: Vec<_> = children.into_iter().rev().collect();
            let mut retained = Vec::new();
            while let Some(id) = candidates.pop() {
                if self.desktop.records.contains_key(&id) || incoming.contains(&id) {
                    retained.push(id);
                    retained_parents.push(id);
                    self.parents.insert(id, Some(parent));
                } else {
                    let removed = self
                        .plan
                        .items
                        .remove(&id)
                        .expect("placed Trash descendant");
                    self.parents.remove(&id);
                    candidates.extend(removed.children.into_iter().rev());
                }
            }
            *self.children_mut(Some(parent)) = retained;
        }
    }
}

fn is_special(node: Node<'_, '_>) -> bool {
    matches!(
        node.attribute("Type"),
        Some("DraftFolder" | "ResearchFolder" | "TrashFolder")
    )
}

#[cfg(test)]
mod tests;
