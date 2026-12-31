use super::*;

pub struct FlatRecovery {
    pub group: Item,
    pub skipped: Vec<String>,
}

pub fn prepare_flat_recovery(path: &Path) -> io::Result<Option<FlatRecovery>> {
    let from_manifest = has_extension(path, "scrivx");
    if !from_manifest && !has_extension(path, "scriv") {
        return Ok(None);
    }
    let root = if from_manifest {
        path.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        path
    }
    .canonicalize()?;
    let manifest = if from_manifest {
        root.join(
            path.file_name()
                .ok_or_else(|| invalid("Missing manifest name."))?,
        )
    } else {
        manifest_for(&root).unwrap_or_else(|_| root.join(format!("{}.scrivx", file_stem(&root))))
    };
    if usable_binder(&root, &manifest) {
        return Ok(None);
    }

    let data = root.join("Files/Data");
    if !member_exists(&root, &data)? {
        return Ok(None);
    }

    recover_orphans(&root, &data, &manifest, &Default::default())
}

pub(super) fn recover_orphans(
    root: &Path,
    data: &Path,
    manifest: &Path,
    known: &std::collections::HashSet<Uuid>,
) -> io::Result<Option<FlatRecovery>> {
    if !member_exists(root, data)? {
        return Ok(None);
    }
    let mut skipped = Vec::new();
    let titles = match read_titles(root) {
        Ok(titles) => titles,
        Err(err) => {
            skipped.push(format!("Search index: {err}"));
            HashMap::new()
        }
    };
    let mut group = Item::new(format!("{} (Recovered)", file_stem(manifest)), Kind::Folder);
    for directory in sorted_members(data, &mut skipped)? {
        let Some(id) = directory
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| Uuid::parse_str(name).ok())
        else {
            continue;
        };
        if known.contains(&id) {
            continue;
        }
        match recover_directory(
            root,
            &directory,
            titles.get(&id).map(String::as_str),
            &mut skipped,
        ) {
            Ok(Some(item)) => group.children.push(item),
            Ok(None) => {}
            Err(err) => skipped.push(format!("{id}: {err}")),
        }
    }
    if group.children.is_empty() {
        return if skipped.is_empty() {
            Ok(None)
        } else {
            Err(invalid(skipped.join("\n")))
        };
    }
    group
        .children
        .sort_by_cached_key(|item| item.title.to_lowercase());
    Ok(Some(FlatRecovery { group, skipped }))
}

fn usable_binder(root: &Path, manifest: &Path) -> bool {
    let Ok(Some(bytes)) = read_member(root, manifest) else {
        return false;
    };
    let Ok(xml) = std::str::from_utf8(&bytes) else {
        return false;
    };
    let Ok(doc) = Document::parse(xml) else {
        return false;
    };
    let tree = doc.root_element();
    // Leave readable manifests with unsupported formats to the standard import error.
    if !tree.has_tag_name("ScrivenerProject") || tree.attribute("Version") != Some("2.0") {
        return true;
    }
    let Some(binder) = child(tree, "Binder") else {
        return false;
    };
    binder_tree_is_usable(binder)
}

fn sorted_members(path: &Path, skipped: &mut Vec<String>) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(path)? {
        match entry {
            Ok(entry) => paths.push(entry.path()),
            Err(err) => skipped.push(format!("Directory entry: {err}")),
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn recover_directory(
    root: &Path,
    directory: &Path,
    title: Option<&str>,
    skipped: &mut Vec<String>,
) -> io::Result<Option<Item>> {
    if !member_exists(root, directory)? || !directory.is_dir() {
        return Err(invalid("Expected a data directory."));
    }

    let mut item = None;
    let mut companions = Vec::new();
    let mut found_main = false;
    for path in sorted_members(directory, skipped)? {
        let main = path
            .file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("content"))
            && !["styles", "comments"]
                .iter()
                .any(|ext| has_extension(&path, ext));
        found_main |= main;
        let relative = path.strip_prefix(root).unwrap_or(&path);
        let bytes = match read_member(root, &path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                skipped.push(format!("{}: Missing payload.", relative.display()));
                continue;
            }
            Err(error) => {
                skipped.push(format!("{}: {error}", relative.display()));
                continue;
            }
        };

        if main && item.is_none() {
            let mut recovered = Item::new(title.unwrap_or_default(), Kind::Text);
            let editable = if has_extension(&path, "rtf") && !bytes.is_empty() {
                import_rtf_body(&mut recovered, &path, &bytes)
            } else if has_extension(&path, "txt") {
                plain_text(&bytes).map(|text| recovered.text = text)
            } else {
                Ok(())
            };
            if let Err(error) = editable {
                skipped.push(format!(
                    "{}: Could not decode editable text. The original file was copied. {error}",
                    relative.display()
                ));
            }
            recovered.attachments.push(attachment(&path, &bytes));
            item = Some(recovered);
        } else {
            companions.push(attachment(&path, &bytes));
        }
    }
    if let Some(item) = &mut item {
        item.attachments.extend(companions);
    } else if !found_main && !companions.is_empty() {
        let relative = directory.strip_prefix(root).unwrap_or(directory);
        skipped.push(format!("{}: No main payload found.", relative.display()));
    }
    Ok(item)
}

fn read_titles(root: &Path) -> io::Result<HashMap<Uuid, String>> {
    let mut titles = HashMap::new();
    let Some(bytes) = read_member(root, &root.join("Files/search.indexes"))? else {
        return Ok(titles);
    };
    let xml = std::str::from_utf8(&bytes).map_err(invalid_xml)?;
    let doc = Document::parse(xml).map_err(invalid_xml)?;
    for node in doc.descendants().filter(Node::is_element) {
        if let Some(id) = node
            .attribute("UUID")
            .or_else(|| node.attribute("ID"))
            .and_then(|value| Uuid::parse_str(value).ok())
            && let Some(title) = text(node, "Title")
        {
            titles.entry(id).or_insert_with(|| title.to_owned());
        }
    }
    Ok(titles)
}

fn invalid_xml(error: impl std::fmt::Display) -> io::Error {
    invalid(format!("Invalid search index XML. {error}"))
}
