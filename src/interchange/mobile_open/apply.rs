use super::*;

mod legacy;
mod reconcile;

const BODY_GROUP: [&str; 3] = ["content.rtf", "content.styles", "content.comments"];

#[derive(Debug)]
struct DesktopAvailable(io::Error);

impl std::fmt::Display for DesktopAvailable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl std::error::Error for DesktopAvailable {}

pub fn can_open_desktop_after_mobile_error(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|error| error.is::<DesktopAvailable>())
}

pub(super) fn offer_desktop(error: io::Error) -> io::Error {
    io::Error::new(error.kind(), DesktopAvailable(error))
}

pub(in crate::interchange) fn try_apply_legacy(
    root: &Path,
    manifest: &Path,
    desktop_bytes: &[u8],
    desktop: Node<'_, '_>,
    snapshot_mobile_updates: bool,
) -> io::Result<Option<ScrivenerImport>> {
    let apply = || {
        if !legacy_pending(root).map_err(invalid_binder)? {
            return Ok(None);
        }
        if desktop_bytes.len() as u64 > BINDER_LIMIT {
            return Err(invalid("The desktop Binder exceeds the size limit."));
        }
        let state = legacy::SourceState::read(root, manifest, desktop_bytes)?;
        binder_recovery::validate_version_marker(root)?;
        pending::hierarchy(desktop)?;
        let binder = child(desktop, "Binder").expect("validated legacy Binder");
        let converted = legacy::ConvertedDesktop::read(root, manifest, desktop, binder, &state)?;
        let result = try_apply_from(
            root,
            manifest,
            desktop_bytes,
            desktop,
            binder,
            &root.join("Files/Docs"),
            snapshot_mobile_updates,
            Some((converted, &state)),
        )?;
        #[cfg(test)]
        legacy::before_freshness_check();
        if result.is_none()
            || legacy::SourceState::read(root, manifest, desktop_bytes)
                .as_ref()
                .ok()
                != Some(&state)
        {
            return Err(legacy::changed());
        }
        Ok(result)
    };
    apply().map_err(|error| {
        offer_desktop(invalid(format!(
            "Open cannot merge this legacy project safely. The incoming changes remain in the source project. {error}"
        )))
    })
}

pub(in crate::interchange) fn try_apply(
    root: &Path,
    manifest: &Path,
    desktop_bytes: &[u8],
    desktop: Node<'_, '_>,
    desktop_binder: Node<'_, '_>,
    desktop_data: &Path,
    snapshot_mobile_updates: bool,
) -> io::Result<Option<ScrivenerImport>> {
    try_apply_from(
        root,
        manifest,
        desktop_bytes,
        desktop,
        desktop_binder,
        desktop_data,
        snapshot_mobile_updates,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn try_apply_from(
    root: &Path,
    manifest: &Path,
    desktop_bytes: &[u8],
    desktop: Node<'_, '_>,
    desktop_binder: Node<'_, '_>,
    desktop_data: &Path,
    snapshot_mobile_updates: bool,
    converted: Option<(legacy::ConvertedDesktop, &legacy::SourceState)>,
) -> io::Result<Option<ScrivenerImport>> {
    let binder_path = root.join("Mobile/binder.mob");
    let mobile_data = root.join("Mobile/Data");
    let Some(binder_bytes) =
        read_limited(root, &binder_path, BINDER_LIMIT).map_err(invalid_binder)?
    else {
        if member_exists(root, &mobile_data).map_err(invalid_binder)? {
            return Err(invalid_binder("The incoming Binder is missing."));
        }
        return Ok(None);
    };
    let (converted, source_state) = match converted {
        Some((converted, state)) => {
            state.verify_bytes(&binder_path, &binder_bytes)?;
            (Some(converted), Some(state))
        }
        None => (None, None),
    };
    let document = parse_manifest(&binder_bytes).map_err(invalid_binder)?;
    let incoming = document.root_element();
    if !incoming.has_tag_name("ScrivenerProject")
        || incoming
            .attribute("Version")
            .is_some_and(|version| version != "2.0")
    {
        return Err(invalid_binder("Unsupported mobile project format."));
    }
    let (incoming_items, _) = pending::hierarchy(incoming).map_err(invalid_binder)?;
    let incoming_binder = child(incoming, "Binder").expect("validated mobile Binder");
    let desktop_identity = project_identity(desktop);
    if desktop_identity.is_none() || desktop_identity != project_identity(incoming) {
        return Err(offer_desktop(invalid(
            "The mobile revision does not identify the same project as the desktop Binder.",
        )));
    }
    let divergent = match (structural_revision(desktop), structural_revision(incoming)) {
        (Some(desktop), Some(mobile)) => desktop != mobile,
        _ => {
            return Err(offer_desktop(invalid(
                "The structural revisions require two nonempty identifiers. Open the desktop version or complete the transfer before retrying.",
            )));
        }
    };
    let inventory_id = incoming.attribute("Checksums").ok_or_else(|| {
        offer_desktop(invalid(
            "The mobile revision has no recorded transfer inventory. Complete the transfer before retrying.",
        ))
    })?;

    let inventory = TransferInventory::read(root, &mobile_data, inventory_id)
        .map_err(|error| offer_desktop(incomplete_transfer(error)))?;
    let directories = pending::payload_directories(root, &mobile_data)
        .map_err(|error| offer_desktop(incomplete_transfer(error)))?;
    let (desktop_binder_ids, desktop_image_titles) = binder_identities(desktop_binder);
    let desktop_items: HashSet<_> = desktop_binder_ids.values().copied().collect();
    if !divergent
        && inventory.members.is_empty()
        && desktop_items
            .iter()
            .any(|id| !incoming_items.contains_key(id))
    {
        return Err(offer_desktop(incomplete_transfer(
            "The transfer inventory declares no payloads and cannot authorize removals or content changes.",
        )));
    }

    let legacy = converted.is_some();
    let declared = declared_payloads(&inventory, divergent)?;
    if legacy
        && !divergent
        && !declared.keys().any(|id| incoming_items.contains_key(id))
        && desktop_items
            .iter()
            .any(|id| !incoming_items.contains_key(id))
    {
        return Err(incomplete_transfer(
            "No supported item payloads authorize removals.",
        ));
    }
    let mut staging = Staging::default();
    let mut mobile_items = HashMap::new();
    for (id, directory) in directories
        .iter()
        .filter(|(id, _)| legacy || divergent || incoming_items.contains_key(id))
    {
        if legacy {
            for entry in fs::read_dir(directory)? {
                staging.inspect_member()?;
                let path = entry?.path();
                if has_extension(&path, "links") {
                    return Err(invalid(
                        "Historical linked-note companions are supported only in desktop data.",
                    ));
                }
                check_divergent_member(&path)?;
                let inspector_companion = path
                    .file_stem()
                    .is_some_and(|name| name == "notes" || name == "synopsis");
                if (inspector_companion && !applicable_payload(&path, true))
                    || (!divergent && reconcile::companion_payload(&path))
                {
                    return Err(invalid(format!(
                        "This reconciliation cannot preserve the incoming companion {}.",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )));
                }
            }
        }
        if let Some(members) = declared.get(id) {
            let staged = staging
                .capture_item(root, directory, Some(members), divergent)
                .map_err(|error| offer_desktop(incomplete_transfer(error)))?;
            if let Some(state) = source_state {
                for entry in fs::read_dir(&staged.path)? {
                    let entry = entry?;
                    state.verify_copy(&directory.join(entry.file_name()), &entry.path())?;
                }
            }
            mobile_items.insert(*id, staged);
        } else {
            staging
                .check_undeclared_item(directory, divergent)
                .map_err(|error| offer_desktop(incomplete_transfer(error)))?;
        }
    }
    inventory
        .verify(|name| {
            if let Some((id, filename)) = item_payload_member(name)
                && let Some(item) = mobile_items.get(&id)
                && applicable_payload(Path::new(filename), divergent)
            {
                return (&staging.root, item.path.join(filename));
            }
            (root, mobile_data.join(name))
        })
        .map_err(|error| offer_desktop(incomplete_transfer(error)))?;

    if let Some(converted) = &converted {
        let (mut identities, _) = binder_identities(incoming_binder);
        identities.extend(desktop_binder_ids.iter().map(|(&key, &value)| (key, value)));
        legacy::prepare_incoming_groups(converted, &mut staging, &mobile_items, &identities)?;
    }

    let import = if divergent {
        reconcile::open(reconcile::PendingUpdate {
            root,
            manifest,
            desktop,
            desktop_binder,
            desktop_data,
            incoming,
            incoming_binder,
            directories: &directories,
            staged: &mobile_items,
            staging_root: &staging.root,
            snapshot_mobile_updates,
            transfer_has_members: if legacy {
                !declared.is_empty()
            } else {
                !inventory.members.is_empty()
            },
            converted,
        })
        .map_err(|error| {
            offer_desktop(invalid(format!(
                "The mobile revisions could not be reconciled safely. {error}"
            )))
        })?
    } else if let Some(converted) = converted {
        reconcile::open_matching_legacy(
            root,
            manifest,
            desktop,
            incoming_binder,
            converted,
            &staging,
            &mobile_items,
            snapshot_mobile_updates,
        )?
    } else {
        apply_matching_revision(
            root,
            manifest,
            desktop,
            desktop_data,
            incoming_binder,
            incoming_items.keys(),
            &desktop_items,
            &desktop_binder_ids,
            &desktop_image_titles,
            &staging,
            &mobile_items,
            snapshot_mobile_updates,
        )?
    };

    if read_limited(root, manifest, BINDER_LIMIT)?.as_deref() != Some(desktop_bytes)
        || read_limited(root, &binder_path, BINDER_LIMIT)?.as_deref() != Some(&binder_bytes)
        || TransferInventory::read(root, &mobile_data, inventory_id)
            .as_ref()
            .ok()
            != Some(&inventory)
        || (divergent && pending::payload_directories(root, &mobile_data)? != directories)
    {
        let error = invalid("The source project changed during Open. Try opening it again.");
        return Err(if divergent {
            offer_desktop(error)
        } else {
            error
        });
    }
    Ok(Some(import))
}

#[allow(clippy::too_many_arguments)]
fn apply_matching_revision<'a>(
    root: &Path,
    manifest: &Path,
    desktop: Node<'_, '_>,
    desktop_data: &Path,
    incoming_binder: Node<'_, '_>,
    incoming_ids: impl Iterator<Item = &'a Uuid>,
    desktop_items: &HashSet<Uuid>,
    desktop_binder_ids: &HashMap<&str, Uuid>,
    desktop_image_titles: &HashMap<Uuid, &str>,
    staging: &Staging,
    mobile_items: &HashMap<Uuid, StagedItem>,
    snapshot_mobile_updates: bool,
) -> io::Result<ScrivenerImport> {
    let mut desktop_directories = HashMap::new();
    for id in mobile_items.keys().filter(|id| desktop_items.contains(id)) {
        if let Some(path) = item_payload_directory(root, desktop_data, *id)? {
            desktop_directories.insert(*id, path);
        }
    }
    let mut overrides = HashMap::new();
    let mut snapshot_sources = Vec::new();
    for id in incoming_ids {
        if let Some(mobile) = mobile_items.get(id) {
            let incoming = PayloadDirectory {
                root: &staging.root,
                path: &mobile.path,
            };
            let prior = desktop_directories
                .get(id)
                .map(|path| PayloadDirectory { root, path });
            let unchanged = same_body_group(prior, incoming)?;
            if snapshot_mobile_updates
                && !unchanged
                && let Some(prior) = prior
            {
                snapshot_sources.push((*id, prior));
            }
            overrides.insert(
                *id,
                ItemPayload {
                    body: if unchanged { prior } else { Some(incoming) },
                    inspector: Some(incoming),
                    media: if mobile.has_media {
                        Some(incoming)
                    } else {
                        prior
                    },
                },
            );
        } else if !desktop_items.contains(id) {
            // A file directory left behind by a removed desktop item is not
            // the former version of a newly introduced incoming item.
            overrides.insert(*id, ItemPayload::default());
        }
    }

    let mut import = import_binder_from(
        root,
        manifest,
        desktop,
        incoming_binder,
        BinderPayloads {
            desktop_data,
            overrides: Some(&overrides),
            legacy: None,
            allow_empty_rtf: false,
        },
        false,
    )?;

    for (id, directory) in snapshot_sources {
        let item = import
            .project
            .get_mut(id)
            .expect("item in verified incoming Binder");
        let content = directory.path.join("content.rtf");
        if !member_exists(directory.root, &content)? {
            continue;
        }
        let mut previous = Item::new(&item.title, item.kind);
        import_body_content(
            &mut previous,
            directory.root,
            &content,
            desktop_binder_ids,
            desktop_image_titles,
            &mut import.warnings,
        )?;
        if !previous.text.is_empty() {
            item.text_snapshots.push(previous.snapshot("Mobile Sync"));
        }
    }

    Ok(import)
}

fn structural_revision<'a>(tree: Node<'a, '_>) -> Option<&'a str> {
    tree.attribute("ModID")
        .or_else(|| tree.attribute("SyncID"))
        .filter(|revision| !revision.trim().is_empty())
}

fn item_payload_member(name: &str) -> Option<(Uuid, &str)> {
    let (id, filename) = name.split_once('/')?;
    if filename.contains('/') {
        return None;
    }
    Some((Uuid::parse_str(id).ok()?, filename))
}

fn declared_payloads(
    inventory: &TransferInventory,
    divergent: bool,
) -> io::Result<HashMap<Uuid, HashSet<&str>>> {
    let mut by_item = HashMap::<_, HashSet<_>>::new();
    for (name, _) in &inventory.members {
        if let Some((id, filename)) = item_payload_member(name)
            && applicable_payload(Path::new(filename), divergent)
            && !by_item.entry(id).or_default().insert(filename)
        {
            return Err(offer_desktop(incomplete_transfer(
                "The transfer declares the same item file more than once.",
            )));
        }
    }
    Ok(by_item)
}

fn undeclared_payload(member: &str) -> io::Error {
    invalid(format!(
        "The transfer does not declare an incoming item file: {member}."
    ))
}

fn supported_payload(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            BODY_GROUP.contains(&name)
                || ["notes.rtf", "synopsis.txt"].contains(&name)
                || supported_media(path)
        })
}

fn applicable_payload(path: &Path, divergent: bool) -> bool {
    supported_payload(path) || (divergent && reconcile::companion_payload(path))
}

fn check_divergent_member(path: &Path) -> io::Result<()> {
    if !applicable_payload(path, true)
        && (is_scrivener_media_payload(path)
            || path.file_stem().is_some_and(|name| name == "card-image"))
    {
        return Err(invalid(format!(
            "An item contains an unsupported payload: {}.",
            path.file_name().unwrap_or_default().to_string_lossy()
        )));
    }
    Ok(())
}

fn supported_media(path: &Path) -> bool {
    is_scrivener_media_payload(path) && crate::project::ResearchMediaKind::from_path(path).is_some()
}

fn same_body_group(
    desktop: Option<PayloadDirectory<'_>>,
    mobile: PayloadDirectory<'_>,
) -> io::Result<bool> {
    for member in BODY_GROUP {
        let open = |directory: PayloadDirectory<'_>| {
            let path = directory.path.join(member);
            member_exists(directory.root, &path)?
                .then(|| open_regular(&path))
                .transpose()
        };
        let prior = desktop.map(open).transpose()?.flatten();
        match (prior, open(mobile)?) {
            (None, None) => {}
            (Some(left), Some(right)) => {
                if !same_bytes(left, right)? {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

fn same_bytes(mut left: fs::File, mut right: fs::File) -> io::Result<bool> {
    let mut remaining = left.metadata()?.len();
    if remaining != right.metadata()?.len() {
        return Ok(false);
    }
    let mut left_bytes = [0u8; 8192];
    let mut right_bytes = [0u8; 8192];
    while remaining != 0 {
        let size = remaining.min(left_bytes.len() as u64) as usize;
        left.read_exact(&mut left_bytes[..size])?;
        right.read_exact(&mut right_bytes[..size])?;
        if left_bytes[..size] != right_bytes[..size] {
            return Ok(false);
        }
        remaining -= size as u64;
    }
    Ok(left.read(&mut left_bytes[..1])? == 0 && right.read(&mut right_bytes[..1])? == 0)
}

struct StagedItem {
    path: PathBuf,
    has_media: bool,
    has_payload: bool,
}

#[derive(Default)]
struct Staging {
    root: PathBuf,
    copied_bytes: u64,
    inspected_members: usize,
}

impl Staging {
    fn inspect_member(&mut self) -> io::Result<()> {
        self.inspected_members += 1;
        if self.inspected_members > MAX_RECORDS {
            return Err(invalid("The incoming payload exceeds the member limit."));
        }
        Ok(())
    }

    fn check_undeclared_item(&mut self, directory: &Path, divergent: bool) -> io::Result<()> {
        for entry in fs::read_dir(directory)? {
            self.inspect_member()?;
            let entry = entry?;
            if divergent {
                check_divergent_member(&entry.path())?;
            }
            if applicable_payload(&entry.path(), divergent) {
                return Err(undeclared_payload(&entry.file_name().to_string_lossy()));
            }
        }
        Ok(())
    }

    fn create_item(&mut self, name: &std::ffi::OsStr) -> io::Result<PathBuf> {
        if self.root.as_os_str().is_empty() {
            let path = std::env::temp_dir()
                .canonicalize()?
                .join(format!("scribbler-mobile-{}", Uuid::new_v4()));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(&path)?;
            self.root = path;
        }
        let path = self.root.join(name);
        fs::create_dir(&path)?;
        Ok(path)
    }

    fn copy_member(&mut self, root: &Path, source: &Path, destination: &Path) -> io::Result<()> {
        let member = source.file_name().unwrap_or_default().to_string_lossy();
        if !member_exists(root, source)? {
            return Err(invalid(format!("A declared item is missing: {member}.")));
        }
        let file = open_regular(source)?;
        let metadata = file.metadata()?;
        let size = metadata.len();
        self.copied_bytes = self.copied_bytes.saturating_add(size);
        if self.copied_bytes > MAX_VERIFIED_BYTES {
            return Err(invalid("The payload exceeds the verification limit."));
        }
        let mut destination = fs::File::create_new(destination)?;
        if io::copy(&mut file.take(size + 1), &mut destination)? != size {
            return Err(invalid(format!(
                "A declared item changed during Open: {member}."
            )));
        }
        destination.set_modified(metadata.modified()?)?;
        Ok(())
    }

    fn capture_item(
        &mut self,
        root: &Path,
        directory: &Path,
        declared: Option<&HashSet<&str>>,
        divergent: bool,
    ) -> io::Result<StagedItem> {
        let path = self.create_item(directory.file_name().expect("item directory name"))?;
        let mut has_media = false;
        let mut has_payload = false;
        for entry in fs::read_dir(directory)? {
            self.inspect_member()?;
            let entry = entry?;
            let source = entry.path();
            if divergent {
                check_divergent_member(&source)?;
            }
            if !applicable_payload(&source, divergent) {
                continue;
            }
            let filename = entry.file_name();
            let member = filename.to_str().expect("supported UTF-8 member name");
            if declared.is_some_and(|declared| !declared.contains(member)) {
                return Err(undeclared_payload(member));
            }
            self.copy_member(root, &source, &path.join(filename))?;
            has_media |= supported_media(&source);
            has_payload = true;
        }
        Ok(StagedItem {
            path,
            has_media,
            has_payload,
        })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.root.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests;

#[cfg(all(test, target_os = "macos"))]
mod divergent_tests;
