use super::*;
use crate::project::Snapshot;
use time::{OffsetDateTime, macros::format_description};

const SNAPSHOT_DATE: &[time::format_description::FormatItem<'static>] = format_description!(
    "[year]-[month]-[day] [hour]:[minute]:[second] [offset_hour sign:mandatory][offset_minute]"
);

pub(super) fn is_manifest(tree: Node<'_, '_>) -> bool {
    tree.has_tag_name("ScrivenerProject") && tree.attribute("Version") == Some("1.5")
}

pub(super) fn open(
    root: &Path,
    manifest: &Path,
    tree: Node<'_, '_>,
) -> io::Result<ScrivenerImport> {
    let binder =
        child(tree, "Binder").ok_or_else(|| invalid("The manifest has no document tree."))?;
    if !binder_tree_is_usable(binder) {
        return Err(invalid("The legacy manifest has an unusable Binder tree."));
    }
    let docs = root.join("Files/Docs");
    let payloads = Payloads::read(root, &docs, binder)?;
    open_with_payloads(root, manifest, tree, binder, &payloads)
}

pub(super) fn open_with_payloads(
    root: &Path,
    manifest: &Path,
    tree: Node<'_, '_>,
    binder: Node<'_, '_>,
    payloads: &Payloads,
) -> io::Result<ScrivenerImport> {
    import_binder_from(
        root,
        manifest,
        tree,
        binder,
        BinderPayloads {
            desktop_data: root,
            overrides: None,
            legacy: Some(payloads),
            allow_empty_rtf: false,
        },
        false,
    )
}

fn decimal_id(value: &str) -> Option<u64> {
    (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

#[derive(Default)]
struct Members {
    body: Option<PathBuf>,
    archive: Option<PathBuf>,
    notes: Option<PathBuf>,
    comments: Vec<PathBuf>,
    links: Vec<PathBuf>,
    synopsis: Option<PathBuf>,
    unsupported: Vec<String>,
}

pub(super) const HISTORICAL_COMPANION: &str = "legacy-body.links";

pub(super) struct Payloads {
    by_id: HashMap<u64, Members>,
    normalized_root: Option<PathBuf>,
}

impl Payloads {
    pub(super) fn read(root: &Path, docs: &Path, binder: Node<'_, '_>) -> io::Result<Self> {
        let mut by_id = HashMap::new();
        for node in binder
            .descendants()
            .filter(|node| node.has_tag_name("BinderItem"))
        {
            let id = item_decimal_id(node)?;
            if by_id.insert(id, Members::default()).is_some() {
                return Err(invalid(format!("Duplicate legacy item identifier {id}.")));
            }
        }
        if !member_exists(root, docs)? || !docs.is_dir() {
            return Err(invalid(
                "The legacy project needs its Files/Docs directory.",
            ));
        }
        let mut files = fs::read_dir(docs)?.collect::<io::Result<Vec<_>>>()?;
        files.sort_by_key(|entry| entry.file_name());
        for file in files {
            let name = file.file_name();
            let name = name.to_string_lossy();
            let decimal_len = name.bytes().take_while(u8::is_ascii_digit).count();
            let Some(members) = decimal_id(&name[..decimal_len]).and_then(|id| by_id.get_mut(&id))
            else {
                continue;
            };
            let suffix = &name[decimal_len..];
            let slot = if suffix.eq_ignore_ascii_case(".rtf") {
                &mut members.body
            } else if suffix.eq_ignore_ascii_case(".webarchive") {
                &mut members.archive
            } else if suffix.eq_ignore_ascii_case("_notes.rtf") {
                &mut members.notes
            } else if suffix.eq_ignore_ascii_case("_synopsis.txt") {
                &mut members.synopsis
            } else if suffix.eq_ignore_ascii_case(".comments") {
                members.comments.push(file.path());
                continue;
            } else if suffix.eq_ignore_ascii_case(".links") {
                members.links.push(file.path());
                continue;
            } else if suffix.starts_with(['.', '-', '_']) {
                members.unsupported.push(name.into_owned());
                continue;
            } else {
                continue;
            };
            if slot.replace(file.path()).is_some() {
                return Err(invalid(format!(
                    "Ambiguous legacy payload for item {name}."
                )));
            }
        }
        Ok(Self {
            by_id,
            normalized_root: None,
        })
    }

    pub(super) fn comparison_members(
        &self,
        node: Node<'_, '_>,
    ) -> io::Result<impl Iterator<Item = (&Path, &'static str)>> {
        let members = &self.by_id[&item_decimal_id(node)?];
        if !members.unsupported.is_empty() {
            return Err(invalid(format!(
                "Unsupported legacy payloads: {}.",
                members.unsupported.join(", ")
            )));
        }
        if members.comments.len() > 1 || members.links.len() > 1 {
            return Err(invalid("Ambiguous legacy linked-note companions."));
        }
        if members.body.is_none() && (!members.comments.is_empty() || !members.links.is_empty()) {
            return Err(invalid("A legacy linked-note companion has no manuscript."));
        }
        Ok([
            (members.body.as_deref(), "content.rtf"),
            (
                members.comments.first().map(PathBuf::as_path),
                "content.comments",
            ),
            (
                members.links.first().map(PathBuf::as_path),
                HISTORICAL_COMPANION,
            ),
            (members.archive.as_deref(), "content.webarchive"),
            (members.notes.as_deref(), "notes.rtf"),
            (members.synopsis.as_deref(), "synopsis.txt"),
        ]
        .into_iter()
        .filter_map(|(path, member)| path.map(|path| (path, member))))
    }

    pub(super) fn review_members(
        &self,
        node: Node<'_, '_>,
    ) -> io::Result<[(Option<&Path>, bool); 3]> {
        let members = &self.by_id[&item_decimal_id(node)?];
        let unsupported = |field: &str, label: &str| {
            members.unsupported.iter().any(|name| {
                name.trim_start_matches(|ch: char| ch.is_ascii_digit())
                    .trim_start_matches(['.', '-', '_'])
                    .to_ascii_lowercase()
                    .starts_with(field)
            }) || node
                .children()
                .chain(
                    child(node, "MetaData")
                        .into_iter()
                        .flat_map(|metadata| metadata.children()),
                )
                .any(|node| node.has_tag_name(label))
        };
        Ok([
            (
                members.body.as_deref(),
                members.archive.is_some()
                    || unsupported("body", "Body")
                    || members.unsupported.iter().any(|name| {
                        let suffix = name.trim_start_matches(|ch: char| ch.is_ascii_digit());
                        suffix.starts_with('.')
                            && !suffix.to_ascii_lowercase().starts_with(".notes")
                            && !suffix.to_ascii_lowercase().starts_with(".synopsis")
                    }),
            ),
            (members.notes.as_deref(), unsupported("notes", "Notes")),
            (
                members.synopsis.as_deref(),
                unsupported("synopsis", "Synopsis"),
            ),
        ])
    }

    pub(super) fn use_normalized_files(&mut self, root: &Path) {
        self.normalized_root = Some(root.to_owned());
    }

    pub(super) fn import(
        &self,
        item: &mut Item,
        node: Node<'_, '_>,
        source: &ImportSource<'_>,
        warnings: &mut Vec<String>,
    ) -> io::Result<()> {
        let id = item_decimal_id(node)?;
        let members = &self.by_id[&id];
        let normalized_dir = self
            .normalized_root
            .as_ref()
            .map(|root| root.join(item.id.to_string()));
        let payload_root = self.normalized_root.as_deref().unwrap_or(source.root);
        let locate = |original: &Path, member| {
            normalized_dir
                .as_ref()
                .map_or_else(|| original.to_owned(), |dir| dir.join(member))
        };
        let import = (|| {
            let mut body_modified = None;
            let mut notes_modified = None;
            let mut synopsis_modified = None;
            if let Some(original) = &members.body {
                let path = locate(original, "content.rtf");
                let data = required_member(payload_root, &path)?;
                let mut companion = |members: &[PathBuf], name| {
                    if normalized_dir.is_some() {
                        members
                            .first()
                            .map(|original| required_member(payload_root, &locate(original, name)))
                            .transpose()
                    } else {
                        Ok(read_companion(payload_root, members, warnings))
                    }
                };
                let comments = companion(&members.comments, "content.comments")?;
                let links = companion(&members.links, HISTORICAL_COMPANION)?;
                (item.text, item.rich_text) = decode_rtf(
                    &data,
                    &path,
                    source.identities,
                    comments.as_deref(),
                    links.as_deref(),
                    warnings,
                )?;
                body_modified = payload_modified_at(&path);
                binder_inline_images::restore(item, source.image_titles);
                item.attachments.push(attachment(original, &data));
            } else if !members.comments.is_empty() || !members.links.is_empty() {
                warnings.push(format!(
                    "Incomplete import for “{}” (item {id}). A linked-note companion has no manuscript.",
                    item.title
                ));
            }
            if let Some(original) = &members.archive {
                let path = locate(original, "content.webarchive");
                let data = required_member(payload_root, &path)?;
                crate::web_archive::Archive::parse(&data)?;
                item.attachments.push(attachment(original, &data));
            }
            if let Some(original) = &members.notes {
                let path = locate(original, "notes.rtf");
                import_notes(item, payload_root, source.identities, &path)
                    .map_err(|error| invalid(format!("Could not read legacy Notes. {error}")))?;
                notes_modified = payload_modified_at(&path);
            }
            if let Some(original) = &members.synopsis {
                let path = locate(original, "synopsis.txt");
                let data = required_member(payload_root, &path)
                    .map_err(|error| invalid(format!("Could not read legacy Synopsis. {error}")))?;
                let text =
                    std::str::from_utf8(data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data))
                        .map_err(|_| invalid("The legacy Synopsis is not valid UTF-8."))?;
                item.synopsis = Some(text.to_owned());
                synopsis_modified = payload_modified_at(&path);
            }
            item.import_payload_dates(body_modified, synopsis_modified, notes_modified);
            import_snapshots(item, source, id, warnings)
        })();
        import.map_err(|error| {
            invalid(format!(
                "Could not import legacy content for “{}” (item {id}). {error}",
                item.title
            ))
        })?;
        if !members.unsupported.is_empty() {
            warnings.push(format!(
                "Incomplete import for “{}”. Unsupported legacy payloads: {}.",
                item.title,
                members.unsupported.join(", ")
            ));
        }
        if node
            .children()
            .chain(
                child(node, "MetaData")
                    .into_iter()
                    .flat_map(|metadata| metadata.children()),
            )
            .any(|field| {
                (field.has_tag_name("Notes") || field.has_tag_name("Synopsis"))
                    && field.descendants().any(|part| {
                        part.is_text() && part.text().is_some_and(|text| !text.trim().is_empty())
                    })
            })
        {
            warnings.push(format!(
                "Incomplete import for “{}”. The legacy notes or synopsis representation is unsupported.",
                item.title
            ));
        }
        Ok(())
    }
}

fn item_decimal_id(node: Node<'_, '_>) -> io::Result<u64> {
    node.attribute("ID")
        .and_then(decimal_id)
        .ok_or_else(|| invalid("A legacy Binder item has no usable decimal identifier."))
}

fn required_member(root: &Path, path: &Path) -> io::Result<Vec<u8>> {
    read_member(root, path)?.ok_or_else(|| {
        invalid(format!(
            "Missing legacy payload {}.",
            path.file_name().unwrap_or_default().to_string_lossy()
        ))
    })
}

fn import_notes(
    item: &mut Item,
    root: &Path,
    identities: &HashMap<&str, Uuid>,
    path: &Path,
) -> io::Result<()> {
    let bytes = required_member(root, path)?;
    #[cfg(target_os = "macos")]
    {
        use crate::rich_text::RichText;

        macos_rtf::rtf_groups(&bytes)?;
        let (text, rich) = macos_rtf::read_body(
            &bytes,
            Some(&|destination| resolve_rtf_link(destination, identities)),
        )?;
        item.notes = Some(text);
        if let Some(rich) = rich {
            for link in rich.links() {
                item.set_note_link(link.range.clone(), link.target.clone());
            }
            let mut note = item.note_snapshot();
            note.set_formatting(RichText::from_spans(
                item.notes.as_deref().unwrap_or_default(),
                rich.spans().to_vec(),
            ));
            item.restore_note(note);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (bytes, identities);
        item.notes = Some(read_rtf(path)?);
    }
    Ok(())
}

fn read_companion(root: &Path, members: &[PathBuf], warnings: &mut Vec<String>) -> Option<Vec<u8>> {
    let [path] = members else {
        if let Some(path) = members.first() {
            warnings.push(format!(
                "Incomplete import for {}. Multiple copies of the linked-note companion exist.",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        return None;
    };
    match required_member(root, path) {
        Ok(bytes) => Some(bytes),
        Err(error) => {
            warnings.push(format!(
                "Incomplete import for {}. Could not read the linked-note companion. {error}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
            None
        }
    }
}

pub(super) fn decode_rtf(
    bytes: &[u8],
    path: &Path,
    identities: &HashMap<&str, Uuid>,
    comments: Option<&[u8]>,
    links: Option<&[u8]>,
    warnings: &mut Vec<String>,
) -> io::Result<(String, Option<crate::rich_text::RichText>)> {
    #[cfg(target_os = "macos")]
    {
        macos_rtf::rtf_groups(bytes)?;
        let mut notes =
            scrivener_linked_notes::LinkedNotes::read_legacy(comments, links, Some(bytes));
        let mut omitted_pdf = false;
        let result = macos_rtf::read_import_body(
            bytes,
            &|destination| resolve_rtf_link(destination, identities),
            &mut notes,
            &mut omitted_pdf,
        )?;
        if omitted_pdf || notes.has_unresolved(result.1.as_ref()) {
            warnings.push(format!(
                "Incomplete import for {}. Some embedded PDFs or linked notes could not be imported.",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        Ok(result)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = identities;
        if comments.is_some()
            || links.is_some()
            || bytes
                .windows(b"scrivcmt://".len())
                .any(|field| field.eq_ignore_ascii_case(b"scrivcmt://"))
        {
            warnings.push(format!(
                "Incomplete import for {}. Linked notes require macOS.",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        read_rtf(path).map(|text| (text, None))
    }
}

fn import_snapshots(
    item: &mut Item,
    source: &ImportSource<'_>,
    id: u64,
    warnings: &mut Vec<String>,
) -> io::Result<()> {
    let folder = source
        .root
        .join("Snapshots")
        .join(format!("{id}.snapshots"));
    if !member_exists(source.root, &folder)? {
        return Ok(());
    }
    let data = required_member(source.root, &folder.join("index.xml"))?;
    let document = parse_manifest(&data)?;
    let snapshots = document.root_element();
    if !snapshots.has_tag_name("Snapshots") {
        return Err(invalid("Invalid legacy snapshot index."));
    }
    for record in snapshots
        .children()
        .filter(|node| node.has_tag_name("Snapshot"))
    {
        let title =
            child(record, "Title").ok_or_else(|| invalid("A legacy snapshot has no title."))?;
        let date = text(record, "Date")
            .map(str::trim)
            .ok_or_else(|| invalid("A legacy snapshot has no date."))?;
        let captured_at = OffsetDateTime::parse(date, SNAPSHOT_DATE)
            .ok()
            .and_then(|date| u64::try_from(date.unix_timestamp()).ok())
            .ok_or_else(|| invalid("A legacy snapshot has an invalid date."))?;
        let stem = date
            .replace(" -", "-")
            .replace(" +", "-")
            .replace([' ', ':'], "-");
        let path = folder.join(format!("{stem}.rtf"));
        let data = required_member(source.root, &path)?;
        let (text, rich_text) = decode_rtf(&data, &path, source.identities, None, None, warnings)?;
        let mut snapshot = Snapshot::new(title.text().unwrap_or_default(), text);
        snapshot.captured_at_unix = Some(captured_at);
        snapshot.rich_text = rich_text;
        item.text_snapshots.push(snapshot);
    }
    Ok(())
}
