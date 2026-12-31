use super::*;
use quick_xml::{Reader, events::Event};
use std::{collections::HashSet, process::Stdio};

const MAX_ARCHIVE: u64 = 64 * 1024 * 1024;
const MAX_MANIFEST: usize = 128 * 1024 * 1024;

pub(super) fn recover(
    root: &Path,
    manifest: &Path,
    primary: Option<&[u8]>,
    failure: io::Error,
) -> io::Result<ScrivenerImport> {
    let header = primary.and_then(primary_header).unwrap_or_default();
    if header.unsupported {
        return Err(invalid("This project manifest version is unsupported."));
    }
    let mut rejected = Vec::new();
    for (filename, label) in [("binder.autosave", "autosave"), ("binder.backup", "backup")] {
        let path = root.join("Files").join(filename);
        let candidate = (|| {
            if !member_exists(root, &path)? {
                return Ok(None);
            }
            recover_candidate(root, manifest, &path, label, header.identity).map(Some)
        })();
        match candidate {
            Ok(Some(import)) => return Ok(import),
            Ok(None) => {}
            Err(error) => rejected.push(format!("{label}: {error}")),
        }
    }
    if rejected.is_empty() {
        Err(invalid(format!(
            "{failure} No Binder recovery archives are available."
        )))
    } else {
        Err(invalid(format!(
            "{failure} No usable Binder recovery archive was found. {}",
            rejected.join(" ")
        )))
    }
}

fn recover_candidate(
    root: &Path,
    manifest: &Path,
    archive: &Path,
    label: &str,
    expected: Option<Uuid>,
) -> io::Result<ScrivenerImport> {
    let metadata = fs::metadata(archive)?;
    if !metadata.is_file() || metadata.len() > MAX_ARCHIVE {
        return Err(invalid(
            "The Binder archive is not a supported regular file.",
        ));
    }
    let listing = unzip(archive, &["-Z", "-1"], 4096)?;
    let name = std::str::from_utf8(&listing)
        .ok()
        .and_then(|listing| listing.strip_suffix('\n'))
        .filter(|name| !name.contains(['/', '\\', '\r', '\n', '\0']))
        .filter(|name| has_extension(Path::new(name), "scrivx"))
        .ok_or_else(|| invalid("Expected one top-level Binder manifest in the archive."))?;
    let bytes = unzip(archive, &["-p"], MAX_MANIFEST)?;
    let doc = parse_manifest(&bytes)?;
    let tree = doc.root_element();
    validate_manifest_version(tree)?;
    let archived_id = tree
        .attribute("Identifier")
        .and_then(|value| Uuid::parse_str(value).ok())
        .ok_or_else(|| invalid("The archived Binder has no valid project identity."))?;
    let binder = child(tree, "Binder")
        .filter(|binder| binder_tree_is_usable(*binder))
        .ok_or_else(|| invalid("The archive has no usable Binder tree."))?;
    let known: HashSet<_> = binder_identities(binder).0.into_values().collect();

    match expected {
        Some(id) if id != archived_id => {
            return Err(invalid(
                "The archived Binder belongs to a different project.",
            ));
        }
        None if manifest.file_name().and_then(|value| value.to_str()) != Some(name)
            || !has_matching_payload(root, &known)? =>
        {
            return Err(invalid(
                "The archive cannot be associated with this project.",
            ));
        }
        _ => {}
    }

    let mut import = import_binder(root, manifest, &root.join("Files/Data"), tree, binder, true)?;
    import.warnings.insert(
        0,
        format!("Recovered the Binder from the project’s {label}. The original package was left unchanged."),
    );
    match flat_recovery::recover_orphans(root, &root.join("Files/Data"), manifest, &known) {
        Ok(Some(recovered)) => {
            let mut group = recovered.group;
            group.title = "Recovered Files".into();
            let mut unnamed = 0;
            for item in &mut group.children {
                if item.title.trim().is_empty() {
                    unnamed += 1;
                    item.title = format!("Recovered File-{unnamed}");
                }
            }
            import.project.items.push(group);
            import.warnings.extend(recovered.skipped);
        }
        Ok(None) => {}
        Err(error) => import.warnings.push(format!(
            "Some unlisted content could not be recovered. {error}"
        )),
    }
    import
        .project
        .validate()
        .map_err(|err| invalid(err.to_string()))?;
    Ok(import)
}

fn has_matching_payload(root: &Path, ids: &HashSet<Uuid>) -> io::Result<bool> {
    let data = root.join("Files/Data");
    if !member_exists(root, &data)? {
        return Ok(false);
    }
    for entry in fs::read_dir(data)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && entry
                .file_name()
                .to_str()
                .and_then(|name| Uuid::parse_str(name).ok())
                .is_some_and(|id| ids.contains(&id))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Default)]
struct Header {
    identity: Option<Uuid>,
    unsupported: bool,
}

pub(super) fn validate_version_marker(root: &Path) -> io::Result<()> {
    let path = root.join("Files/version.txt");
    if member_exists(root, &path)?
        && path.is_file()
        && let Ok(file) = fs::File::open(&path)
    {
        let mut marker = String::new();
        if file.take(64).read_to_string(&mut marker).is_ok()
            && marker
                .trim()
                .parse::<u32>()
                .is_ok_and(|version| version >= 24)
        {
            return Err(invalid("This project manifest version is unsupported."));
        }
    }
    Ok(())
}

fn primary_header(bytes: &[u8]) -> Option<Header> {
    fn from_attributes(root: &quick_xml::events::BytesStart<'_>) -> Header {
        let mut header = Header::default();
        for attribute in root.attributes().flatten() {
            match attribute.key.as_ref() {
                b"Identifier" => header.identity = Uuid::try_parse_ascii(&attribute.value).ok(),
                b"Version" => header.unsupported = attribute.value.as_ref() != b"2.0",
                _ => {}
            }
        }
        header
    }

    fn read_root(bytes: &[u8]) -> Option<Header> {
        let mut reader = Reader::from_reader(bytes);
        loop {
            match reader.read_event().ok()? {
                Event::Start(root) | Event::Empty(root) => {
                    return (root.name().as_ref() == b"ScrivenerProject")
                        .then(|| from_attributes(&root));
                }
                Event::Eof => return None,
                _ => {}
            }
        }
    }

    let bytes = &bytes[..bytes.len().min(64 * 1024)];
    read_root(bytes).or_else(|| {
        // A truncated opening tag may still contain complete project attributes.
        const ROOT: &str = "ScrivenerProject";
        let xml = std::str::from_utf8(bytes)
            .ok()?
            .trim_start_matches('﻿')
            .trim_start();
        let tag = if xml.starts_with("<?xml ") {
            xml.split_once("?>")?.1.trim_start()
        } else {
            xml
        };
        let contents = tag.strip_prefix('<')?;
        let rest = contents.strip_prefix(ROOT)?;
        if !rest.starts_with(char::is_whitespace) || rest.contains(['<', '>']) {
            return None;
        }
        Some(from_attributes(
            &quick_xml::events::BytesStart::from_content(contents, ROOT.len()),
        ))
    })
}

fn unzip(path: &Path, options: &[&str], limit: usize) -> io::Result<Vec<u8>> {
    let mut child = Command::new("/usr/bin/unzip")
        .args(options)
        .arg(path)
        .env_remove("UNZIP")
        .env_remove("UNZIPOPT")
        .env_remove("ZIPINFO")
        .env_remove("ZIPINFOOPT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut output = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped stdout")
        .take((limit + 1) as u64)
        .read_to_end(&mut output);
    if read.is_err() || output.len() > limit {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    if !status.success() || output.len() > limit {
        return Err(invalid(
            "The Binder archive is damaged or exceeds the recovery limit.",
        ));
    }
    Ok(output)
}

#[cfg(test)]
mod tests;
