use super::*;
use crate::organization::ReferenceTarget;
use crate::project::ResearchMediaKind;
use mobile_open::{
    content_precedence::{ContentDecision, FieldSources, ItemContent, RichText, Side},
    structure::{self, BaseHierarchy, BinderItem, Candidate},
    unique_items::{self, PayloadSource, RecordSource},
};
use std::time::SystemTime;

mod payload;
mod placement;

pub(super) struct PendingUpdate<'a, 'input> {
    pub(super) root: &'a Path,
    pub(super) manifest: &'a Path,
    pub(super) desktop: Node<'a, 'input>,
    pub(super) desktop_binder: Node<'a, 'input>,
    pub(super) desktop_data: &'a Path,
    pub(super) incoming: Node<'a, 'input>,
    pub(super) incoming_binder: Node<'a, 'input>,
    pub(super) directories: &'a HashMap<Uuid, PathBuf>,
    pub(super) staged: &'a HashMap<Uuid, StagedItem>,
    pub(super) staging_root: &'a Path,
    pub(super) snapshot_mobile_updates: bool,
    pub(super) transfer_has_members: bool,
    pub(super) converted: Option<legacy::ConvertedDesktop>,
}

pub(super) use payload::companion_payload;

pub(super) fn open(mut update: PendingUpdate<'_, '_>) -> io::Result<ScrivenerImport> {
    let desktop = BinderRecords::read(update.desktop, update.desktop_binder)?;
    let mobile = BinderRecords::read(update.incoming, update.incoming_binder)?;
    let converted = update.converted.take();
    let is_legacy = converted.is_some();
    let desktop_directories = if let Some(converted) = &converted {
        converted
            .items
            .iter()
            .map(|(&id, item)| (id, item.path.clone()))
            .collect()
    } else {
        if member_exists(update.root, &update.root.join("Files/Docs"))? {
            return Err(invalid(
                "Divergent reconciliation of legacy desktop document data is unsupported.",
            ));
        }
        pending::payload_directories(update.root, update.desktop_data)?
    };
    let desktop_ids = desktop_directories.keys().copied().collect();
    let mobile_ids = update.directories.keys().copied().collect();
    let reference_path = update.root.join("Mobile/structure.cache");
    let reference = read_limited(update.root, &reference_path, INVENTORY_LIMIT)
        .ok()
        .flatten();
    let base = match structure::select_base(
        Candidate {
            items: &desktop.order,
            data_directories: &desktop_ids,
        },
        Candidate {
            items: &mobile.order,
            data_directories: &mobile_ids,
        },
        mobile.trash,
        reference.as_deref(),
    ) {
        BaseHierarchy::Desktop => Side::Desktop,
        BaseHierarchy::Mobile => Side::Mobile,
    };
    let cache = cached_dates(reference.as_deref())?;
    let (desktop_stage, desktop_items, converted_import) = if let Some(converted) = converted {
        (converted.staging, converted.items, Some(converted.import))
    } else {
        let mut desktop_stage = Staging::default();
        let mut desktop_items = HashMap::new();
        for (&id, dir) in &desktop_directories {
            if desktop.nodes.contains_key(&id) {
                let captured = desktop_stage.capture_item(update.root, dir, None, true)?;
                desktop_items.insert(id, captured);
            }
        }
        (desktop_stage, desktop_items, None)
    };
    let desktop_payloads = payload::DirectorySet::new(&desktop_stage.root, &desktop_items);
    let mobile_payloads = payload::DirectorySet::new(update.staging_root, update.staged);
    let (mut result, mut originals) = materialize_sources(
        &update,
        &desktop,
        &mobile,
        &desktop_payloads,
        &mobile_payloads,
        converted_import,
    )?;
    let desktop_tree = unique_items::Hierarchy::read(update.desktop)?;
    let mobile_tree = unique_items::Hierarchy::read(update.incoming)?;
    let mut plan = unique_items::reconcile(
        placement::side(base),
        &desktop_tree,
        &mobile_tree,
        &mobile_ids,
        &placement::conflict_date(),
    );
    if !update.transfer_has_members && !plan.obsolete_desktop.is_empty() {
        return Err(invalid(
            "An empty transfer inventory cannot authorize removals.",
        ));
    }
    let mut reconciled = HashMap::new();
    let script_format = result.project.script_format.clone().unwrap_or_default();

    for &BinderItem { id, .. } in &desktop.order {
        let Some(mobile_node) = mobile.nodes.get(&id).copied() else {
            continue;
        };
        let desktop_node = desktop.nodes[&id];
        if !matches!(
            plan.items.get(&id).map(|item| item.payload),
            Some(PayloadSource::Shared(_))
        ) {
            continue;
        }
        let desktop_date = binder_date(desktop_node)?;
        let mobile_date = binder_date(mobile_node)?;
        let pair = originals.get(id);
        let mut item = pair.side(base).clone();
        if is_legacy {
            item.text_snapshots.clone_from(&pair.desktop.text_snapshots);
        }
        let newer_record = match (desktop_date, mobile_date, base) {
            (Some(d), Some(m), Side::Desktop) if m > d => Some(Side::Mobile),
            (Some(d), Some(m), Side::Mobile) if d > m => Some(Side::Desktop),
            _ => None,
        };
        let attributes_changed = newer_record.is_some_and(|side| {
            let donor = pair.side(side);
            item.created_at.clone_from(&donor.created_at);
            let changed = payload::apply_record(&mut item, donor);
            let compared =
                changed || extra_attributes(desktop_node) != extra_attributes(mobile_node);
            if compared {
                item.modified_at.clone_from(&donor.modified_at);
            }
            compared
        });
        let mut script_mode =
            newer_record.map_or_else(|| item.script_mode(), |side| pair.side(side).script_mode());
        let Some(mobile_dir) = mobile_payloads.participating(id) else {
            payload::apply_whole(&mut item, pair.desktop, desktop_payloads.directory(id));
            payload::configure_script(&mut item, script_mode, &script_format);
            reconciled.insert(id, item);
            continue;
        };
        let desktop_dir = desktop_payloads.directory(id);
        let current_date = if base == Side::Desktop && attributes_changed {
            mobile_date
        } else {
            desktop_date
        };
        let cached = cache.get(&id).copied();
        if cached.is_some() && current_date.is_none() {
            return Err(invalid(
                "A cached item date has no usable current Binder date.",
            ));
        }
        let compare = mobile_open::content_precedence::needs_comparison(
            true,
            cached,
            current_date.unwrap_or(UNIX_EPOCH),
        );
        let same_body = || {
            if is_legacy {
                payload::same_legacy_body_group(pair, desktop_dir, mobile_dir)
            } else {
                same_body_group(desktop_dir, mobile_dir)
            }
        };
        let selected_body = if compare {
            let d = payload::Comparison::read(desktop_dir, desktop_node)?;
            let m = payload::Comparison::read(Some(mobile_dir), mobile_node)?;
            match mobile_open::content_precedence::compare_content(
                &d.content(
                    desktop_date.unwrap_or(UNIX_EPOCH),
                    is_legacy.then_some(pair.desktop),
                ),
                &m.content(
                    mobile_date.unwrap_or(UNIX_EPOCH),
                    is_legacy.then_some(pair.mobile),
                ),
                base,
            ) {
                ContentDecision::Fields(fields) => {
                    let selected_body = fields.body;
                    payload::apply_fields(&mut item, pair, desktop_dir, mobile_dir, fields)?;
                    selected_body
                }
                ContentDecision::Conflict { shared } => {
                    if desktop_date.is_none() || mobile_date.is_none() {
                        return Err(invalid(
                            "Competing payloads require usable Binder item dates.",
                        ));
                    }
                    let other_side = opposite(shared);
                    let winner_dir = if shared == Side::Desktop {
                        desktop_dir
                    } else {
                        Some(mobile_dir)
                    };
                    if is_legacy
                        && shared == Side::Mobile
                        && legacy::has_linked_notes(pair.desktop)
                        && !member_exists(mobile_dir.root, &mobile_dir.path.join("content.rtf"))?
                    {
                        payload::apply_ordinary_with_body(
                            &mut item,
                            pair,
                            desktop_dir,
                            mobile_dir,
                            Side::Desktop,
                        )?;
                    } else {
                        payload::apply_whole(&mut item, pair.side(shared), winner_dir);
                    }
                    let (record, payload) = match other_side {
                        Side::Desktop => (RecordSource::Desktop(id), PayloadSource::Desktop(id)),
                        Side::Mobile => (RecordSource::Mobile(id), PayloadSource::Incoming(id)),
                    };
                    let copy_id =
                        plan.append_conflict_copy(&desktop_tree, &mobile_tree, record, payload);
                    let mut copy = pair.side(other_side).clone();
                    copy.id = copy_id;
                    if is_legacy {
                        copy.text_snapshots.clear();
                    }
                    copy.title.push_str(" (Conflicted Copy)");
                    let (shared_title, copy_title) = (item.title.clone(), copy.title.clone());
                    reconciled.insert(copy_id, copy);
                    let organization = result
                        .project
                        .organization_state
                        .get_or_insert_with(Default::default);
                    for (owner, title, target) in
                        [(id, copy_title, copy_id), (copy_id, shared_title, id)]
                    {
                        organization
                            .add_bookmark(Some(owner), title, ReferenceTarget::Item(target))
                            .map_err(|error| invalid(error.to_string()))?;
                    }
                    Some(shared)
                }
            }
        } else {
            if base == Side::Desktop {
                payload::apply_record(&mut item, pair.mobile);
                item.modified_at.clone_from(&pair.mobile.modified_at);
                item.created_at.clone_from(&pair.mobile.created_at);
                script_mode = pair.mobile.script_mode();
            }
            if is_legacy {
                let body = if same_body()? {
                    Side::Desktop
                } else {
                    Side::Mobile
                };
                payload::apply_ordinary_with_body(&mut item, pair, desktop_dir, mobile_dir, body)?;
                Some(body)
            } else {
                payload::apply_ordinary(&mut item, pair, desktop_dir, mobile_dir)?;
                Some(Side::Mobile)
            }
        };
        if update.snapshot_mobile_updates
            && selected_body != Some(Side::Desktop)
            && !pair.desktop.text.is_empty()
            && !same_body()?
        {
            item.text_snapshots
                .push(pair.desktop.snapshot("Mobile Sync"));
        }
        payload::configure_script(&mut item, script_mode, &script_format);
        reconciled.insert(id, item);
    }
    result.project.items = placement::materialize(&plan, &mut originals, reconciled)?;
    result
        .project
        .playback_positions_ms
        .retain(|id, _| plan.items.contains_key(id));
    if let Some(targets) = &mut result.project.targets {
        for id in &plan.obsolete_desktop {
            targets.set_document_target(*id, Default::default());
        }
    }
    if (!is_legacy
        && pending::payload_directories(update.root, update.desktop_data)? != desktop_directories)
        || read_limited(update.root, &reference_path, INVENTORY_LIMIT)
            .ok()
            .flatten()
            != reference
    {
        return Err(invalid(
            "The source project changed during Open. Try opening it again.",
        ));
    }
    result
        .project
        .validate()
        .map_err(|error| invalid(error.to_string()))?;
    Ok(result)
}

struct BinderRecords<'a, 'input> {
    order: Vec<BinderItem>,
    nodes: HashMap<Uuid, Node<'a, 'input>>,
    trash: Option<Uuid>,
}

impl<'a, 'input> BinderRecords<'a, 'input> {
    fn read(tree: Node<'a, 'input>, binder: Node<'a, 'input>) -> io::Result<Self> {
        pending::hierarchy(tree)?;
        let mut order = Vec::new();
        let mut nodes = HashMap::new();
        let mut trash = None;
        for node in binder
            .descendants()
            .filter(|node| node.has_tag_name("BinderItem"))
        {
            let id = Uuid::parse_str(node.attribute("UUID").expect("validated item identity"))
                .expect("validated UUID");
            let depth = node
                .ancestors()
                .skip(1)
                .filter(|node| node.has_tag_name("BinderItem"))
                .count();
            order.push(BinderItem { id, depth });
            nodes.insert(id, node);
            if node.attribute("Type") == Some("TrashFolder") {
                trash = Some(id);
            }
        }
        Ok(Self {
            order,
            nodes,
            trash,
        })
    }
}

fn extra_attributes<'a>(node: Node<'a, '_>) -> [Option<&'a str>; 9] {
    let metadata = child(node, "MetaData");
    let media = child(node, "MediaSettings");
    let settings = child(node, "TextSettings");
    [
        node.attribute("Type"),
        metadata.and_then(|meta| text(meta, "IconFileName")),
        metadata.and_then(|meta| text(meta, "FileExtension")),
        metadata.and_then(|meta| text(meta, "ShowSynopsisImage")),
        metadata.and_then(|meta| text(meta, "IndexCardImageFileExtension")),
        media.and_then(|media| text(media, "IsAlias")),
        media
            .and_then(|media| child(media, "IsAlias"))
            .and_then(|alias| alias.attribute("Path")),
        media.and_then(|media| text(media, "OriginalURL")),
        settings.and_then(|settings| text(settings, "TextMode")),
    ]
}

fn opposite(side: Side) -> Side {
    match side {
        Side::Desktop => Side::Mobile,
        Side::Mobile => Side::Desktop,
    }
}

fn binder_date(node: Node<'_, '_>) -> io::Result<Option<SystemTime>> {
    node.attribute("Modified")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(parse_date)
        .transpose()
}

fn parse_date(raw: &str) -> io::Result<SystemTime> {
    use time::{
        OffsetDateTime, format_description::well_known::Rfc3339, macros::format_description,
    };
    OffsetDateTime::parse(raw, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(raw, format_description!(
            "[year]-[month]-[day] [hour]:[minute]:[second] [offset_hour sign:mandatory][offset_minute]"
        )))
        .map(SystemTime::from)
        .map_err(|_| invalid("The mobile revision contains an unsupported item date."))
}

fn cached_dates(contents: Option<&[u8]>) -> io::Result<HashMap<Uuid, SystemTime>> {
    let mut dates = HashMap::new();
    if let Some(text) = contents.and_then(|bytes| std::str::from_utf8(bytes).ok()) {
        for line in text.lines() {
            if let Some((id, value)) = line.trim_start_matches('\t').split_once('[')
                && let (Ok(id), Some(value)) =
                    (Uuid::parse_str(id.trim_end()), value.strip_suffix(']'))
                && let Ok(timestamp) = parse_date(value)
                && dates.insert(id, timestamp).is_some()
            {
                return Err(invalid("The structural reference repeats an item date."));
            }
        }
    }
    Ok(dates)
}

struct Originals {
    desktop: HashMap<Uuid, Item>,
    mobile: HashMap<Uuid, Item>,
    untracked: HashMap<Uuid, Item>,
}

#[derive(Clone, Copy)]
struct Pair<'a> {
    desktop: &'a Item,
    mobile: &'a Item,
}

impl<'a> Pair<'a> {
    fn side(self, side: Side) -> &'a Item {
        match side {
            Side::Desktop => self.desktop,
            Side::Mobile => self.mobile,
        }
    }
}

impl Originals {
    fn get(&self, id: Uuid) -> Pair<'_> {
        Pair {
            desktop: &self.desktop[&id],
            mobile: &self.mobile[&id],
        }
    }
}

fn materialize_sources(
    update: &PendingUpdate<'_, '_>,
    desktop: &BinderRecords<'_, '_>,
    mobile: &BinderRecords<'_, '_>,
    desktop_payloads: &payload::DirectorySet<'_>,
    mobile_payloads: &payload::DirectorySet<'_>,
    converted: Option<ScrivenerImport>,
) -> io::Result<(ScrivenerImport, Originals)> {
    let desktop_overrides = desktop_payloads.overrides(desktop.nodes.keys().copied());
    let mobile_overrides = mobile_payloads.overrides(mobile.nodes.keys().copied());
    let load = |tree, binder, overrides| {
        import_binder_from(
            update.root,
            update.manifest,
            tree,
            binder,
            BinderPayloads {
                desktop_data: update.desktop_data,
                overrides: Some(overrides),
                legacy: None,
                allow_empty_rtf: true,
            },
            false,
        )
    };
    let is_legacy = converted.is_some();
    let mut result = match converted {
        Some(import) => import,
        None => load(update.desktop, update.desktop_binder, &desktop_overrides)?,
    };
    let mut incoming = load(update.incoming, update.incoming_binder, &mobile_overrides)?;
    payload::reject_unresolved_warnings(&result.warnings)?;
    payload::reject_unresolved_warnings(&incoming.warnings)?;
    result.warnings.append(&mut incoming.warnings);
    let mut originals = Originals {
        desktop: HashMap::new(),
        mobile: HashMap::new(),
        untracked: HashMap::new(),
    };
    flatten(
        std::mem::take(&mut result.project.items),
        &mut originals.desktop,
    );
    flatten(incoming.project.items, &mut originals.mobile);

    if !is_legacy {
        for (&id, record) in &mut originals.desktop {
            payload::finish(
                record,
                desktop_payloads.directory(id),
                desktop.nodes.get(&id).copied(),
            )?;
        }
    }
    for (&id, record) in &mut originals.mobile {
        payload::finish(
            record,
            mobile_payloads.directory(id),
            mobile.nodes.get(&id).copied(),
        )?;
    }
    let (mut identities, mut images) = binder_identities(update.desktop_binder);
    let (mobile_identities, mobile_images) = binder_identities(update.incoming_binder);
    identities.extend(mobile_identities);
    images.extend(mobile_images);
    for &id in update
        .directories
        .keys()
        .filter(|id| !mobile.nodes.contains_key(id))
    {
        let template = originals.desktop.get(&id);
        let mut item = template
            .cloned()
            .unwrap_or_else(|| Item::new("Conflicted Document", Kind::Text));
        item.children.clear();
        if is_legacy {
            item.text_snapshots.clear();
        }
        item.id = id;
        payload::load_untracked(
            &mut item,
            mobile_payloads.directory(id),
            &identities,
            &images,
            &mut result.warnings,
            desktop.nodes.get(&id).copied(),
        )?;
        originals.untracked.insert(id, item);
    }
    payload::reject_unresolved_warnings(&result.warnings)?;
    Ok((result, originals))
}

fn flatten(items: Vec<Item>, output: &mut HashMap<Uuid, Item>) {
    for mut item in items {
        flatten(std::mem::take(&mut item.children), output);
        output.insert(item.id, item);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn open_matching_legacy(
    root: &Path,
    manifest: &Path,
    desktop: Node<'_, '_>,
    incoming: Node<'_, '_>,
    converted: legacy::ConvertedDesktop,
    staging: &Staging,
    mobile_items: &HashMap<Uuid, StagedItem>,
    snapshot_mobile_updates: bool,
) -> io::Result<ScrivenerImport> {
    let records = BinderRecords::read(incoming.parent().expect("Binder parent"), incoming)?;
    let desktop_payloads = payload::DirectorySet::new(&converted.staging.root, &converted.items);
    let mobile_payloads = payload::DirectorySet::new(&staging.root, mobile_items);
    let overrides = mobile_payloads.overrides(records.nodes.keys().copied());
    let mut import = import_binder_from(
        root,
        manifest,
        desktop,
        incoming,
        BinderPayloads {
            desktop_data: root,
            overrides: Some(&overrides),
            legacy: None,
            allow_empty_rtf: true,
        },
        false,
    )?;
    import.warnings.extend(converted.import.warnings);
    payload::reject_unresolved_warnings(&import.warnings)?;
    let mut prior = HashMap::new();
    flatten(converted.import.project.items, &mut prior);
    let script_format = import.project.script_format.clone().unwrap_or_default();
    let mut items: Vec<_> = import.project.items.iter_mut().collect();
    while let Some(item) = items.pop() {
        let id = item.id;
        let mobile = mobile_payloads.participating(id);
        payload::finish(item, mobile, records.nodes.get(&id).copied())?;
        if let Some(desktop) = prior.remove(&id) {
            let desktop_dir = desktop_payloads.directory(id);
            if let Some(mobile_dir) = mobile {
                let children = std::mem::take(&mut item.children);
                let incoming = item.clone();
                item.children = children;
                let pair = Pair {
                    desktop: &desktop,
                    mobile: &incoming,
                };
                let changed = !payload::same_legacy_body_group(pair, desktop_dir, mobile_dir)?;
                let body = if changed { Side::Mobile } else { Side::Desktop };
                payload::apply_ordinary_with_body(item, pair, desktop_dir, mobile_dir, body)?;
                let snapshot = (snapshot_mobile_updates && changed && !desktop.text.is_empty())
                    .then(|| desktop.snapshot("Mobile Sync"));
                item.text_snapshots = desktop.text_snapshots;
                item.text_snapshots.extend(snapshot);
            } else {
                payload::apply_whole(item, &desktop, desktop_dir);
                item.text_snapshots = desktop.text_snapshots;
            }
            payload::configure_script(item, item.script_mode(), &script_format);
        }
        items.extend(item.children.iter_mut());
    }
    import
        .project
        .validate()
        .map_err(|error| invalid(error.to_string()))?;
    Ok(import)
}
