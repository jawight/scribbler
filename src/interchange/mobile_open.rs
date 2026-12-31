use std::{collections::HashSet, process::Stdio};

use super::*;

const BINDER_LIMIT: u64 = 128 * 1024 * 1024;
const INVENTORY_LIMIT: u64 = 8 * 1024 * 1024;
const MAX_RECORDS: usize = 32_768;
const MAX_VERIFIED_BYTES: u64 = 8 * 1024 * 1024 * 1024;

pub(super) fn legacy_pending(root: &Path) -> io::Result<bool> {
    let binder = read_limited(root, &root.join("Mobile/binder.mob"), BINDER_LIMIT)?;
    let data = root.join("Mobile/Data");
    let has_data = member_exists(root, &data)?;
    if has_data {
        fs::read_dir(&data)?;
    }
    Ok(binder.is_some() || has_data)
}

pub(super) fn validate_hierarchy(tree: Node<'_, '_>) -> io::Result<()> {
    pending::hierarchy(tree).map(drop)
}

pub(super) fn try_open(
    root: &Path,
    manifest: &Path,
    primary: Option<Node<'_, '_>>,
) -> io::Result<Option<ScrivenerImport>> {
    if primary.is_some_and(|tree| !is_mobile_stub(tree)) {
        return Ok(None);
    }

    let mobile = root.join("Mobile");
    if primary.is_none() {
        // Preserve desktop recovery when there are desktop files. An empty
        // Files directory alone does not establish a desktop project.
        let files = root.join("Files");
        let has_desktop_files = member_exists(root, &files)?
            && (!files.is_dir() || fs::read_dir(&files)?.next().transpose()?.is_some());
        if has_desktop_files || !member_exists(root, &mobile)? {
            return Ok(None);
        }
    }
    if !member_exists(root, &mobile)? || !mobile.is_dir() {
        return Err(missing_binder());
    }

    // A selected stub does not supersede a second desktop manifest.
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path != manifest && has_extension(&path, "scrivx") {
            return Ok(None);
        }
    }

    let binder_path = mobile.join("binder.mob");
    let bytes = read_limited(root, &binder_path, BINDER_LIMIT)
        .map_err(invalid_binder)?
        .ok_or_else(missing_binder)?;
    let document = parse_manifest(&bytes).map_err(invalid_binder)?;
    let tree = document.root_element();
    if !tree.has_tag_name("ScrivenerProject") {
        return Err(invalid_binder("Unexpected project type."));
    }
    if tree
        .attribute("Version")
        .is_some_and(|version| version != "2.0")
    {
        return Err(invalid(
            "This mobile project manifest version is unsupported.",
        ));
    }
    let identity = project_identity(tree)
        .ok_or_else(|| invalid_binder("Missing or invalid project identity."))?;
    if primary
        .and_then(project_identity)
        .is_some_and(|id| id != identity)
    {
        return Err(invalid_binder("It belongs to a different project."));
    }
    let binder = child(tree, "Binder")
        .filter(|&binder| binder_tree_is_usable(binder))
        .ok_or_else(|| invalid_binder("Missing, empty, or invalid Binder hierarchy."))?;

    let data = mobile.join("Data");
    if member_exists(root, &data)? && !data.is_dir() {
        return Err(incomplete_transfer(
            "The content location is not a directory.",
        ));
    }
    if let Some(id) = tree.attribute("Checksums") {
        verify_inventory(root, &data, id).map_err(incomplete_transfer)?;
    }

    import_binder(root, manifest, &data, tree, binder, false).map(Some)
}

fn is_mobile_stub(tree: Node<'_, '_>) -> bool {
    tree.has_tag_name("ScrivenerProject")
        && tree
            .attribute("MobileStub")
            .is_some_and(|value| value.eq_ignore_ascii_case("Yes"))
        && tree
            .attribute("Version")
            .is_none_or(|version| version == "2.0")
        && child(tree, "Binder").is_none()
}

fn project_identity(tree: Node<'_, '_>) -> Option<Uuid> {
    tree.attribute("Identifier")
        .and_then(|value| Uuid::parse_str(value).ok())
}

fn missing_binder() -> io::Error {
    invalid(
        "The mobile project Binder is missing. Complete the package transfer and try Open again.",
    )
}

fn invalid_binder(error: impl std::fmt::Display) -> io::Error {
    invalid(format!(
        "The mobile project Binder could not be read. {error} Restore a valid copy and try Open again."
    ))
}

fn incomplete_transfer(error: impl std::fmt::Display) -> io::Error {
    invalid(format!(
        "The mobile project transfer is incomplete or inconsistent. {error} Restore the missing or original files and try Open again."
    ))
}

fn read_limited(root: &Path, path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    if !member_exists(root, path)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    open_regular(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("A mobile project member exceeds the size limit."));
    }
    Ok(Some(bytes))
}

fn verify_inventory(root: &Path, data: &Path, id: &str) -> io::Result<()> {
    TransferInventory::read(root, data, id)?.verify(|name| (root, data.join(name)))
}

#[derive(PartialEq, Eq)]
struct TransferInventory {
    members: Vec<(String, Option<[u8; 20]>)>,
}

impl TransferInventory {
    fn read(root: &Path, data: &Path, id: &str) -> io::Result<Self> {
        Uuid::parse_str(id)
            .map_err(|_| invalid("The transfer inventory identifier is invalid."))?;
        let path = data.join(format!("{id}.checksums"));
        let bytes = read_limited(root, &path, INVENTORY_LIMIT)?
            .ok_or_else(|| invalid("The declared transfer inventory is missing."))?;
        let contents = std::str::from_utf8(&bytes)
            .map_err(|_| invalid("The declared transfer inventory is not valid UTF-8."))?;
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        for record in contents.lines().filter(|line| !line.is_empty()) {
            let (name, expected) = record.split_once('=').unwrap_or((record, ""));
            if !valid_member_name(name) || !seen.insert(name) || seen.len() > MAX_RECORDS {
                return Err(invalid(
                    "The transfer inventory contains an invalid member list.",
                ));
            }
            let expected = expected.trim();
            let digest = if expected.is_empty() {
                None
            } else {
                if expected.len() != 40 || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err(invalid(format!(
                        "The declared checksum is invalid: {name}."
                    )));
                }
                let mut digest = [0; 20];
                for (index, byte) in digest.iter_mut().enumerate() {
                    *byte = u8::from_str_radix(&expected[index * 2..][..2], 16)
                        .expect("ASCII hex pairs have been validated");
                }
                Some(digest)
            };
            members.push((name.to_owned(), digest));
        }
        Ok(Self { members })
    }

    fn verify<'a>(&self, locate: impl Fn(&str) -> (&'a Path, PathBuf)) -> io::Result<()> {
        let mut verified_bytes = 0u64;
        for (name, expected) in &self.members {
            let (root, path) = locate(name);
            if !member_exists(root, &path)? || !path.is_file() {
                return Err(invalid(format!("A declared item is missing: {name}.")));
            }
            let file = open_regular(&path)?;
            let Some(expected) = expected else {
                continue;
            };
            let size = file.metadata()?.len();
            verified_bytes = verified_bytes.saturating_add(size);
            if verified_bytes > MAX_VERIFIED_BYTES {
                return Err(invalid(
                    "The declared transfer exceeds the verification limit.",
                ));
            }
            if sha1(file, size)? != *expected {
                return Err(invalid(format!(
                    "A declared item failed verification: {name}."
                )));
            }
        }
        Ok(())
    }
}

fn valid_member_name(name: &str) -> bool {
    !name.contains(['\\', ':', '\0'])
        && !name.split('/').any(|part| matches!(part, "" | "." | ".."))
        && Path::new(name)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn sha1(file: fs::File, size: u64) -> io::Result<[u8; 20]> {
    // SHA-1 is used only to verify an existing transfer's checksum.
    let mut process = Command::new("/usr/bin/openssl")
        .args(["dgst", "-sha1", "-binary"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let copied = io::copy(
        &mut file.take(size + 1),
        &mut process.stdin.take().expect("piped stdin"),
    );
    let output = process.wait_with_output()?;
    if copied? != size || !output.status.success() {
        return Err(invalid("A declared item could not be verified."));
    }
    output
        .stdout
        .try_into()
        .map_err(|_| invalid("A declared item could not be verified."))
}

#[cfg(test)]
mod tests;

pub(super) mod apply;
mod content_precedence;
pub(super) mod pending;
mod structure;
mod unique_items;
