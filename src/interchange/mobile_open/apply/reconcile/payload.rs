use super::*;

const FIELD_LIMIT: u64 = 32 * 1024 * 1024;

pub(in crate::interchange::mobile_open::apply) fn companion_payload(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("notes.styles" | "notes.comments")
    ) || is_card_image(path)
}

fn is_card_image(path: &Path) -> bool {
    path.file_stem().and_then(|stem| stem.to_str()) == Some("card-image")
        && ResearchMediaKind::from_path(path) == Some(ResearchMediaKind::Image)
}

pub(super) struct DirectorySet<'a> {
    root: &'a Path,
    staged: &'a HashMap<Uuid, StagedItem>,
}

impl<'a> DirectorySet<'a> {
    pub(super) fn new(root: &'a Path, staged: &'a HashMap<Uuid, StagedItem>) -> Self {
        Self { root, staged }
    }

    pub(super) fn directory(&self, id: Uuid) -> Option<PayloadDirectory<'a>> {
        self.staged.get(&id).map(|item| PayloadDirectory {
            root: self.root,
            path: &item.path,
        })
    }

    pub(super) fn participating(&self, id: Uuid) -> Option<PayloadDirectory<'a>> {
        self.staged.get(&id).filter(|item| item.has_payload)?;
        self.directory(id)
    }

    pub(super) fn overrides(
        &self,
        ids: impl Iterator<Item = Uuid>,
    ) -> HashMap<Uuid, ItemPayload<'a>> {
        ids.map(|id| {
            let dir = self.directory(id);
            (
                id,
                ItemPayload {
                    body: dir,
                    inspector: dir,
                    media: dir,
                },
            )
        })
        .collect()
    }
}

pub(super) fn reject_unresolved_warnings(warnings: &[String]) -> io::Result<()> {
    if let Some(warning) = warnings.iter().find(|warning| {
        warning.starts_with("Some linked comments or footnotes")
            || warning.starts_with("Some inline PDFs")
    }) {
        return Err(invalid(warning));
    }
    Ok(())
}

pub(super) fn finish(
    item: &mut Item,
    dir: Option<PayloadDirectory<'_>>,
    record: Option<Node<'_, '_>>,
) -> io::Result<()> {
    let metadata = record.and_then(|node| child(node, "MetaData"));
    let visibility = metadata.and_then(|meta| text(meta, "ShowSynopsisImage"));
    let extension = metadata.and_then(|meta| text(meta, "IndexCardImageFileExtension"));
    item.show_card_image = visibility.is_some_and(|value| value.eq_ignore_ascii_case("Yes"));
    let Some(dir) = dir else { return Ok(()) };
    if let Some(bytes) = read(Some(dir), "notes.rtf")? {
        let (_, rich) = decode(&bytes)?;
        let path = dir.path.join("notes.rtf");
        item.attachments.push(attachment(&path, &bytes));
        if let Some(rich) = rich {
            let mut note = item.note_snapshot();
            note.set_formatting(rich);
            item.restore_note(note);
        }
    }
    if let Some(bytes) = read(Some(dir), "content.rtf")? {
        decode(&bytes)?;
    }
    if let Some(bytes) = read(Some(dir), "synopsis.txt")? {
        let text = std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .map_err(|_| invalid("The synopsis is not UTF-8."))?;
        item.synopsis = Some(text.to_owned());
    }
    let mut entries = fs::read_dir(dir.path)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if is_card_image(&path) {
            if item.card_image.is_some()
                || extension.is_some_and(|expected| !has_extension(&path, expected))
            {
                return Err(invalid(
                    "The item's card image does not match its Binder record.",
                ));
            }
            let data = read_member(dir.root, &path)?
                .ok_or_else(|| invalid("The item's card image is missing."))?;
            item.card_image = Some(attachment(&path, &data));
        } else if (companion_payload(&path)
            || path
                .file_name()
                .is_some_and(|name| name == "content.comments"))
            && let Some(bytes) = read_member(dir.root, &path)?
        {
            item.attachments.push(attachment(&path, &bytes));
        }
    }
    if record.is_none() && item.card_image.is_some() {
        item.show_card_image = true;
    }
    Ok(())
}

pub(super) fn load_untracked(
    item: &mut Item,
    dir: Option<PayloadDirectory<'_>>,
    identities: &HashMap<&str, Uuid>,
    images: &HashMap<Uuid, &str>,
    warnings: &mut Vec<String>,
    record: Option<Node<'_, '_>>,
) -> io::Result<()> {
    item.text.clear();
    item.rich_text = None;
    item.restore_note(Default::default());
    item.synopsis = None;
    item.attachments.clear();
    item.card_image = None;
    item.import_payload_dates(None, None, None);
    let Some(dir) = dir else { return Ok(()) };
    let content = dir.path.join("content.rtf");
    let notes = dir.path.join("notes.rtf");
    let synopsis = dir.path.join("synopsis.txt");
    if empty_file(dir.root, &content)? {
        item.attachments.push(attachment(&content, &[]));
    } else {
        import_body_content(item, dir.root, &content, identities, images, warnings)?;
    }
    if empty_file(dir.root, &notes)? {
        item.notes = Some(String::new());
    } else if member_exists(dir.root, &notes)? {
        import_rtf_note(item, dir.root, &notes, identities)?;
    }
    for entry in fs::read_dir(dir.path)? {
        let path = entry?.path();
        if (supported_media(&path)
            || path
                .file_name()
                .is_some_and(|name| name == "content.styles"))
            && let Some(bytes) = read_member(dir.root, &path)?
        {
            item.attachments.push(attachment(&path, &bytes));
        }
    }
    item.import_payload_dates(
        payload_modified_at(&content),
        payload_modified_at(&synopsis),
        payload_modified_at(&notes),
    );
    finish(item, Some(dir), record)
}

pub(super) fn apply_record(item: &mut Item, record: &Item) -> bool {
    let changed = item.title != record.title
        || item.kind != record.kind
        || item.included != record.included
        || item.label != record.label
        || item.status != record.status
        || item.show_card_image != record.show_card_image
        || item.script_mode() != record.script_mode();
    if changed {
        item.title.clone_from(&record.title);
        item.kind = record.kind;
        item.included = record.included;
        item.label.clone_from(&record.label);
        item.status.clone_from(&record.status);
        item.show_card_image = record.show_card_image;
    }
    changed
}

pub(super) fn configure_script(item: &mut Item, enabled: bool, format: &ScriptFormat) {
    item.script = None;
    if enabled {
        item.set_script_mode(true, format);
    }
}

pub(super) fn apply_whole(item: &mut Item, source: &Item, dir: Option<PayloadDirectory<'_>>) {
    item.text.clone_from(&source.text);
    item.rich_text.clone_from(&source.rich_text);
    item.restore_note(source.note_snapshot());
    item.synopsis.clone_from(&source.synopsis);
    item.attachments.clone_from(&source.attachments);
    item.card_image.clone_from(&source.card_image);
    item.external_media.clone_from(&source.external_media);
    item.external_media_alias_format = source.external_media_alias_format;
    item.external_media_requires_relink = source.external_media_requires_relink;
    set_dates(item, dir, dir, dir);
}

pub(super) fn apply_fields(
    item: &mut Item,
    pair: Pair<'_>,
    desktop: Option<PayloadDirectory<'_>>,
    mobile: PayloadDirectory<'_>,
    fields: FieldSources,
) -> io::Result<()> {
    let media = ordinary_media(desktop, mobile)?;
    let body = fields.body.map(|side| pair.side(side));
    let notes = fields.notes.map(|side| pair.side(side));
    let synopsis = fields.synopsis.map(|side| pair.side(side));
    item.text = body.map_or_else(String::new, |item| item.text.clone());
    item.rich_text = body.and_then(|item| item.rich_text.clone());
    item.restore_note(notes.map_or_else(Default::default, Item::note_snapshot));
    item.synopsis = synopsis.and_then(|item| item.synopsis.clone());
    item.card_image = pair
        .mobile
        .card_image
        .clone()
        .or_else(|| pair.desktop.card_image.clone());
    item.attachments.clear();
    for (source, group) in [
        (body, AttachmentGroup::Body),
        (notes, AttachmentGroup::Notes),
        (Some(pair.side(media)), AttachmentGroup::Media),
    ] {
        if let Some(source) = source {
            item.attachments.extend(
                source
                    .attachments
                    .iter()
                    .filter(|attachment| AttachmentGroup::for_name(&attachment.name) == group)
                    .cloned(),
            );
        }
    }
    let media = pair.side(media);
    item.external_media.clone_from(&media.external_media);
    item.external_media_alias_format = media.external_media_alias_format;
    item.external_media_requires_relink = media.external_media_requires_relink;
    let directory = |side| match side {
        Some(Side::Desktop) => desktop,
        Some(Side::Mobile) => Some(mobile),
        None => None,
    };
    set_dates(
        item,
        directory(fields.body),
        directory(fields.synopsis),
        directory(fields.notes),
    );
    Ok(())
}

pub(super) fn apply_ordinary(
    item: &mut Item,
    pair: Pair<'_>,
    desktop: Option<PayloadDirectory<'_>>,
    mobile: PayloadDirectory<'_>,
) -> io::Result<()> {
    let body = if same_body_group(desktop, mobile)? {
        Side::Desktop
    } else {
        Side::Mobile
    };
    apply_ordinary_with_body(item, pair, desktop, mobile, body)
}

pub(super) fn apply_ordinary_with_body(
    item: &mut Item,
    pair: Pair<'_>,
    desktop: Option<PayloadDirectory<'_>>,
    mobile: PayloadDirectory<'_>,
    body: Side,
) -> io::Result<()> {
    apply_fields(
        item,
        pair,
        desktop,
        mobile,
        FieldSources {
            body: Some(body),
            notes: Some(Side::Mobile),
            synopsis: Some(Side::Mobile),
        },
    )
}

pub(super) fn same_legacy_body_group(
    pair: Pair<'_>,
    desktop: Option<PayloadDirectory<'_>>,
    mobile: PayloadDirectory<'_>,
) -> io::Result<bool> {
    let prior_annotated = legacy::has_linked_notes(pair.desktop);
    if prior_annotated && !member_exists(mobile.root, &mobile.path.join("content.rtf"))? {
        return Ok(true);
    }
    if prior_annotated || legacy::has_linked_notes(pair.mobile) {
        return Ok(pair.desktop.text == pair.mobile.text
            && crate::rich_text::RichText::same_imported_formatting(
                pair.desktop.rich_text.as_ref(),
                pair.mobile.rich_text.as_ref(),
            )
            && read(desktop, "content.styles")? == read(Some(mobile), "content.styles")?);
    }
    same_body_group(desktop, mobile)
}

fn set_dates(
    item: &mut Item,
    body: Option<PayloadDirectory<'_>>,
    synopsis: Option<PayloadDirectory<'_>>,
    notes: Option<PayloadDirectory<'_>>,
) {
    let date = |dir: Option<PayloadDirectory<'_>>, name| {
        dir.and_then(|dir| payload_modified_at(&dir.path.join(name)))
    };
    item.import_payload_dates(
        date(body, "content.rtf"),
        date(synopsis, "synopsis.txt"),
        date(notes, "notes.rtf"),
    );
}

#[derive(PartialEq, Eq)]
enum AttachmentGroup {
    Body,
    Notes,
    Media,
}

impl AttachmentGroup {
    fn for_name(name: &str) -> Self {
        let path = Path::new(name);
        let legacy_body = has_extension(path, "rtf")
            && path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| {
                    !stem.is_empty() && stem.bytes().all(|byte| byte.is_ascii_digit())
                });
        if BODY_GROUP.contains(&name) || legacy_body {
            Self::Body
        } else if matches!(name, "notes.rtf" | "notes.styles" | "notes.comments") {
            Self::Notes
        } else {
            Self::Media
        }
    }
}

fn ordinary_media(
    desktop: Option<PayloadDirectory<'_>>,
    mobile: PayloadDirectory<'_>,
) -> io::Result<Side> {
    if media_file(Some(mobile))?.is_some() || desktop.is_none() {
        Ok(Side::Mobile)
    } else {
        Ok(Side::Desktop)
    }
}

fn media_file(dir: Option<PayloadDirectory<'_>>) -> io::Result<Option<PathBuf>> {
    let Some(dir) = dir else { return Ok(None) };
    let mut files = fs::read_dir(dir.path)?.collect::<io::Result<Vec<_>>>()?;
    files.sort_by_key(|entry| entry.file_name());
    let mut recognized = files
        .into_iter()
        .map(|file| file.path())
        .filter(|path| supported_media(path));
    let first = recognized.next();
    if recognized.next().is_some() {
        return Err(invalid("An item contains multiple primary media payloads."));
    }
    Ok(first)
}

fn read(dir: Option<PayloadDirectory<'_>>, member: &str) -> io::Result<Option<Vec<u8>>> {
    dir.map(|dir| read_limited(dir.root, &dir.path.join(member), FIELD_LIMIT))
        .transpose()
        .map(Option::flatten)
}

fn decode(bytes: &[u8]) -> io::Result<(String, Option<crate::rich_text::RichText>)> {
    if bytes.is_empty() {
        return Ok((String::new(), None));
    }
    #[cfg(target_os = "macos")]
    {
        macos_rtf::rtf_groups(bytes)?;
        decode_rtf_text(bytes)
            .map_err(|_| invalid("An item contains invalid or unsupported rich text."))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err(invalid("Rich text import is unavailable on this platform."))
    }
}

struct RichValue {
    bytes: Vec<u8>,
    text: String,
    linked: Option<String>,
}

impl RichValue {
    fn read(
        dir: Option<PayloadDirectory<'_>>,
        filename: &str,
        companion: &str,
    ) -> io::Result<Option<Self>> {
        let Some(bytes) = read(dir, filename)? else {
            return Ok(None);
        };
        let (text, _) = decode(&bytes)?;
        let linked = read(dir, companion)?
            .map(|bytes| linked_text(&bytes))
            .transpose()?;
        Ok(Some(Self {
            bytes,
            text,
            linked,
        }))
    }

    fn view(&self) -> RichText<'_> {
        RichText {
            bytes: &self.bytes,
            text: &self.text,
            linked_note_text: self.linked.as_deref(),
            annotated_body: None,
        }
    }
}

#[cfg(target_os = "macos")]
fn linked_text(bytes: &[u8]) -> io::Result<String> {
    scrivener_linked_notes::comparison_text(bytes)
}

#[cfg(not(target_os = "macos"))]
fn linked_text(_: &[u8]) -> io::Result<String> {
    Err(invalid("Linked-note reconciliation requires macOS."))
}

pub(super) struct Comparison {
    body: Option<RichValue>,
    notes: Option<RichValue>,
    synopsis: Option<String>,
    main_date: Option<SystemTime>,
    notes_date: Option<SystemTime>,
    synopsis_date: Option<SystemTime>,
}

impl Comparison {
    pub(super) fn read(dir: Option<PayloadDirectory<'_>>, node: Node<'_, '_>) -> io::Result<Self> {
        let body = if node.attribute("Type") == Some("Text") {
            RichValue::read(dir, "content.rtf", "content.comments")?
        } else {
            None
        };
        let date =
            |name| dir.and_then(|dir| fs::metadata(dir.path.join(name)).ok()?.modified().ok());
        let main_date = if node.attribute("Type") == Some("Text") {
            date("content.rtf")
        } else {
            media_file(dir)?.and_then(|path| fs::metadata(path).ok()?.modified().ok())
        };
        let synopsis = read(dir, "synopsis.txt")?
            .map(|bytes| {
                String::from_utf8(
                    bytes
                        .strip_prefix(&[0xef, 0xbb, 0xbf])
                        .unwrap_or(&bytes)
                        .to_vec(),
                )
                .map_err(|_| invalid("The synopsis is not UTF-8."))
            })
            .transpose()?;
        Ok(Self {
            body,
            notes: RichValue::read(dir, "notes.rtf", "notes.comments")?,
            synopsis,
            main_date,
            notes_date: date("notes.rtf"),
            synopsis_date: date("synopsis.txt"),
        })
    }

    pub(super) fn content<'a>(
        &'a self,
        binder_date: SystemTime,
        legacy_item: Option<&'a Item>,
    ) -> ItemContent<'a> {
        ItemContent {
            body: self.body.as_ref().map(|body| {
                let mut view = body.view();
                if let Some(item) = legacy_item {
                    view.text = &item.text;
                    view.annotated_body = item
                        .rich_text
                        .as_ref()
                        .filter(|rich| rich.has_linked_notes());
                }
                view
            }),
            notes: self.notes.as_ref().map(RichValue::view),
            synopsis: self.synopsis.as_deref(),
            binder_date,
            main_file_date: self.main_date,
            notes_date: self.notes_date,
            synopsis_date: self.synopsis_date,
        }
    }
}
