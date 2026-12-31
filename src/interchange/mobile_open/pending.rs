use super::*;

const MAX_PREVIEW_BYTES: u64 = 4 * 1024 * 1024;
const MAX_REVIEW_BYTES: u64 = 64 * 1024 * 1024;

const LEGACY_REVIEW_UNSUPPORTED: &str = "This legacy project format does not support reviewing pending mobile changes. The incoming changes remain in the source project.";

pub struct MobilePendingReview {
    pub findings: Vec<MobileFinding>,
    pub unattached: Vec<Uuid>,
}

pub struct MobileFinding {
    pub id: Uuid,
    pub title: String,
    pub rows: Vec<(&'static str, MobileValue, MobileValue)>,
}

#[derive(PartialEq, Eq)]
pub enum MobileValue {
    Present(String),
    Missing,
    Unreadable,
}

pub(super) struct Entry<'a> {
    title: &'a str,
    parent: Option<Uuid>,
    position: usize,
}

type Hierarchy<'a> = (HashMap<Uuid, Entry<'a>>, Vec<Uuid>);

/// Inspect co-resident revisions without installing or modifying either copy.
pub fn review_pending_mobile(path: &Path) -> io::Result<Option<MobilePendingReview>> {
    let from_manifest = has_extension(path, "scrivx");
    let root = if from_manifest {
        path.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        path
    }
    .canonicalize()?;
    if !root.is_dir() || !has_extension(&root, "scriv") {
        return Err(invalid("Choose a local desktop Scrivener project package."));
    }
    binder_recovery::validate_version_marker(&root)?;
    let manifest = if from_manifest {
        root.join(
            path.file_name()
                .ok_or_else(|| invalid("Missing manifest name."))?,
        )
    } else {
        manifest_for(&root)?
    };
    let desktop = read_limited(&root, &manifest, BINDER_LIMIT)?
        .ok_or_else(|| invalid("The desktop Binder is missing."))?;
    let desktop = parse_manifest(&desktop)?;
    let desktop = desktop.root_element();
    let legacy = legacy_open::is_manifest(desktop);
    let mobile_data = root.join("Mobile/Data");
    if legacy {
        let has_mobile_data = member_exists(&root, &mobile_data)?;
        if !member_exists(&root, &root.join("Mobile/binder.mob"))? {
            return if has_mobile_data {
                Err(invalid(LEGACY_REVIEW_UNSUPPORTED))
            } else {
                Ok(None)
            };
        }
    } else {
        validate_manifest_version(desktop)?;
    }
    let identity = project_identity(desktop)
        .ok_or_else(|| invalid("The desktop Binder has no valid project identity."))?;
    let (current, current_order) = hierarchy(desktop).map_err(unreadable_desktop)?;
    let legacy_payloads = if legacy {
        let binder = child(desktop, "Binder").expect("validated Binder");
        let payloads = legacy_open::Payloads::read(&root, &root.join("Files/Docs"), binder)
            .map_err(unreadable_desktop)?;
        let nodes = binder
            .descendants()
            .filter(|node| node.has_tag_name("BinderItem"))
            .map(|node| {
                let id = Uuid::parse_str(node.attribute("UUID").expect("validated item identity"))
                    .expect("validated UUID");
                (id, node)
            })
            .collect::<HashMap<_, _>>();
        Some((payloads, nodes))
    } else {
        None
    };

    let incoming_path = root.join("Mobile/binder.mob");
    let Some(incoming) =
        read_limited(&root, &incoming_path, BINDER_LIMIT).map_err(unreadable_mobile)?
    else {
        if member_exists(&root, &root.join("Mobile/Data"))? {
            return Err(unreadable_mobile("The incoming Binder is missing."));
        }
        return Ok(None);
    };
    let incoming = parse_manifest(&incoming).map_err(unreadable_mobile)?;
    let incoming = incoming.root_element();
    if !incoming.has_tag_name("ScrivenerProject")
        || incoming
            .attribute("Version")
            .is_some_and(|version| version != "2.0")
    {
        return Err(if legacy {
            invalid(LEGACY_REVIEW_UNSUPPORTED)
        } else {
            unreadable_mobile("Unsupported mobile project format.")
        });
    }
    let incoming_identity = project_identity(incoming)
        .ok_or_else(|| unreadable_mobile("The project identity is missing or invalid."))?;
    if incoming_identity != identity {
        return Err(invalid(
            "The incoming revision belongs to a different project.",
        ));
    }
    let (mobile, mobile_order) = hierarchy(incoming).map_err(unreadable_mobile)?;
    let inventory = incoming
        .attribute("Checksums")
        .map(|id| {
            let inventory = TransferInventory::read(&root, &mobile_data, id)?;
            inventory.verify(|name| (root.as_path(), mobile_data.join(name)))?;
            Ok::<_, io::Error>(inventory)
        })
        .transpose()
        .map_err(incomplete_mobile)?;
    let declared: HashSet<_> = inventory
        .iter()
        .flat_map(|inventory| {
            inventory
                .members
                .iter()
                .map(|(name, _)| mobile_data.join(name))
        })
        .collect();
    let directories = payload_directories(&root, &mobile_data).map_err(incomplete_mobile)?;
    let desktop_data = root.join("Files/Data");
    let mut findings = Vec::new();
    let mut remaining = MAX_REVIEW_BYTES;

    for id in current_order.into_iter().chain(
        mobile_order
            .into_iter()
            .filter(|id| !current.contains_key(id)),
    ) {
        let desktop = current.get(&id);
        let incoming = mobile.get(&id);
        let mut rows = Vec::new();
        let title = incoming
            .or(desktop)
            .expect("item from one hierarchy")
            .title
            .to_owned();
        let different_title = desktop.map(|entry| entry.title) != incoming.map(|entry| entry.title);
        let different_placement = desktop.map(|entry| (entry.parent, entry.position))
            != incoming.map(|entry| (entry.parent, entry.position));
        let incoming_directory = directories.get(&id).filter(|_| incoming.is_some());
        let participating = different_title || different_placement || incoming_directory.is_some();
        if different_title || legacy && participating {
            rows.push(("Title", entry_title(desktop), entry_title(incoming)));
        }
        if different_placement || legacy && participating {
            rows.push((
                "Placement",
                placement(desktop, &current),
                placement(incoming, &mobile),
            ));
        }
        if legacy && participating || incoming_directory.is_some() {
            let desktop_directory = if legacy {
                None
            } else {
                desktop
                    .map(|_| item_payload_directory(&root, &desktop_data, id))
                    .transpose()?
                    .flatten()
            };
            let legacy_members = legacy_payloads
                .as_ref()
                .and_then(|(payloads, nodes)| {
                    nodes.get(&id).map(|node| payloads.review_members(*node))
                })
                .transpose()?;
            for (index, (label, file)) in [
                ("Body", "content.rtf"),
                ("Notes", "notes.rtf"),
                ("Synopsis", "synopsis.txt"),
            ]
            .into_iter()
            .enumerate()
            {
                let before = if let Some(members) = legacy_members {
                    let (path, unsupported) = members[index];
                    if path.is_none() && unsupported {
                        MobileValue::Unreadable
                    } else {
                        preview(&root, path, index == 2, true, &mut remaining)?
                    }
                } else {
                    let path = desktop_directory.as_ref().map(|dir| dir.join(file));
                    preview(&root, path.as_deref(), false, legacy, &mut remaining)?
                };
                let path = incoming_directory.map(|dir| dir.join(file));
                let after = preview(&root, path.as_deref(), false, legacy, &mut remaining)?;
                if legacy
                    && after == MobileValue::Unreadable
                    && path.as_ref().is_some_and(|path| declared.contains(path))
                {
                    return Err(incomplete_mobile(format!(
                        "A declared item could not be read: {id}/{file}."
                    )));
                }
                rows.push((label, before, after));
            }
        }
        if !rows.is_empty() {
            findings.push(MobileFinding { id, title, rows });
        }
    }
    let mut unattached: Vec<_> = directories
        .keys()
        .filter(|id| !mobile.contains_key(id))
        .copied()
        .collect();
    unattached.sort_unstable();
    Ok(
        (!findings.is_empty() || !unattached.is_empty()).then_some(MobilePendingReview {
            findings,
            unattached,
        }),
    )
}

fn unreadable_desktop(error: impl std::fmt::Display) -> io::Error {
    invalid(format!("The desktop Binder cannot be reviewed. {error}"))
}

fn unreadable_mobile(error: impl std::fmt::Display) -> io::Error {
    invalid(format!(
        "The mobile project Binder could not be read. {error} Restore a readable copy before retrying."
    ))
}

fn incomplete_mobile(error: impl std::fmt::Display) -> io::Error {
    invalid(format!(
        "The mobile project transfer is incomplete or inconsistent. {error} Restore the missing or original files before retrying."
    ))
}

pub(super) fn hierarchy<'a>(tree: Node<'a, '_>) -> io::Result<Hierarchy<'a>> {
    let binder = child(tree, "Binder")
        .filter(|&binder| binder_tree_is_usable(binder))
        .ok_or_else(|| invalid("Missing or invalid Binder hierarchy."))?;
    let mut entries = HashMap::new();
    let mut order = Vec::new();
    let mut positions = HashMap::new();
    for item in binder
        .descendants()
        .filter(|node| node.has_tag_name("BinderItem"))
    {
        let id = item
            .attribute("UUID")
            .and_then(|id| Uuid::parse_str(id).ok())
            .ok_or_else(|| invalid("An item has no valid identity."))?;
        let container = item
            .parent()
            .ok_or_else(|| invalid("An item has no container."))?;
        let parent = if container == binder {
            None
        } else {
            let parent = container.parent().filter(|parent| {
                container.has_tag_name("Children")
                    && parent.has_tag_name("BinderItem")
                    && child(*parent, "Children") == Some(container)
            });
            Some(
                parent
                    .and_then(|parent| parent.attribute("UUID"))
                    .and_then(|value| Uuid::parse_str(value).ok())
                    .filter(|id| entries.contains_key(id))
                    .ok_or_else(|| invalid("An item has an invalid location in the Binder."))?,
            )
        };
        let position = positions.entry(parent).or_insert(0);
        entries.insert(
            id,
            Entry {
                title: text(item, "Title").unwrap_or_default(),
                parent,
                position: *position,
            },
        );
        *position += 1;
        order.push(id);
        if entries.len() > MAX_RECORDS {
            return Err(invalid("The hierarchy exceeds the review limit."));
        }
    }
    Ok((entries, order))
}

fn entry_title(entry: Option<&Entry<'_>>) -> MobileValue {
    entry.map_or(MobileValue::Missing, |entry| {
        MobileValue::Present(entry.title.to_owned())
    })
}

fn placement(entry: Option<&Entry<'_>>, entries: &HashMap<Uuid, Entry<'_>>) -> MobileValue {
    let Some(entry) = entry else {
        return MobileValue::Missing;
    };
    let container = entry
        .parent
        .and_then(|id| {
            entries
                .get(&id)
                .map(|parent| format!("{} ({id})", parent.title))
        })
        .unwrap_or_else(|| "Binder root".to_owned());
    MobileValue::Present(format!("{container}, position {}", entry.position + 1))
}

pub(super) fn payload_directories(root: &Path, data: &Path) -> io::Result<HashMap<Uuid, PathBuf>> {
    let mut directories = HashMap::new();
    if !member_exists(root, data)? {
        return Ok(directories);
    }
    for (index, entry) in fs::read_dir(data)?.enumerate() {
        if index >= MAX_RECORDS {
            return Err(invalid("The data directory exceeds the review limit."));
        }
        let entry = entry?;
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| Uuid::parse_str(name).ok())
        else {
            continue;
        };
        let path = entry.path();
        if !member_exists(root, &path)?
            || !entry.file_type()?.is_dir()
            || directories.insert(id, path).is_some()
        {
            return Err(invalid(
                "An incoming item has an invalid or ambiguous content location.",
            ));
        }
    }
    Ok(directories)
}

fn preview(
    root: &Path,
    path: Option<&Path>,
    strict_utf8: bool,
    permit_unreadable: bool,
    remaining: &mut u64,
) -> io::Result<MobileValue> {
    let Some(path) = path else {
        return Ok(MobileValue::Missing);
    };
    // Boundary violations must stop review even when an individual value is optional.
    if !member_exists(root, path)? {
        return Ok(MobileValue::Missing);
    }
    let bytes = match read_limited(root, path, MAX_PREVIEW_BYTES.min(*remaining)) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(MobileValue::Missing),
        Err(_) if permit_unreadable => return Ok(MobileValue::Unreadable),
        Err(error) => return Err(error),
    };
    *remaining -= bytes.len() as u64;
    let value = if bytes.is_empty() {
        Ok(String::new())
    } else if has_extension(path, "rtf") {
        #[cfg(target_os = "macos")]
        {
            let validated = if permit_unreadable {
                macos_rtf::rtf_groups(&bytes).map(|_| ())
            } else {
                Ok(())
            };
            validated.and_then(|()| decode_rtf_text(&bytes).map(|(text, _)| text))
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err(invalid("Rich text preview is unavailable."))
        }
    } else if strict_utf8 {
        std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .map(str::to_owned)
            .map_err(|_| invalid("The legacy Synopsis is not valid UTF-8."))
    } else {
        plain_text(&bytes)
    };
    Ok(value.map_or(MobileValue::Unreadable, MobileValue::Present))
}

#[cfg(test)]
mod tests;
