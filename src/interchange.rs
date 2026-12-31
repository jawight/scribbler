use base64::{Engine, engine::general_purpose::STANDARD};
use roxmltree::{Document, Node};
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    io::Read,
    path::{Component, Path, PathBuf},
    process::Command,
    time::UNIX_EPOCH,
};
use uuid::Uuid;

#[cfg(target_os = "macos")]
use crate::organization::ReferenceTarget;
use crate::project::{
    Attachment, CompletionEntry, CompletionScope, Item, ItemTimestamp, Kind, LinkedAliasFormat,
    Project,
};
use crate::scriptwriting::ScriptFormat;

mod binder_inline_images;
mod binder_recovery;
pub(crate) mod bounded_plist;
mod corkboard_sizing;
mod corkboards;
mod custom_metadata;
mod document_targets;
mod docx_export;
mod docx_sidecars;
pub(crate) mod export_directory;
mod final_draft;
pub(crate) use final_draft::decode_sync_fdx;
mod flat_recovery;
mod legacy_compile_settings;
mod legacy_open;
mod mobile_open;
pub use mobile_open::apply::can_open_desktop_after_mobile_error;
pub use mobile_open::pending::{
    MobileFinding, MobilePendingReview, MobileValue, review_pending_mobile,
};
mod page_setup;
mod saved_search_collections;
pub mod scrivener_ownership;
#[cfg(target_os = "macos")]
mod scrivener_linked_notes;
mod scrivener_named_styles;
mod scrivener_script_format;
mod snapshot_export;
pub mod web_acquisition;
mod web_import;
mod writing_history;
pub use docx_export::{DocxExportOptions, DocxExportPlan};
pub use final_draft::{
    FinalDraftExportOptions, FinalDraftExportPlan, FinalDraftImport, import_final_draft,
};
pub use flat_recovery::{FlatRecovery, prepare_flat_recovery};
pub use scrivener_script_format::import_script_format_template;
pub(crate) use scrivener_script_format::platform_named_face as legacy_named_face;
pub use snapshot_export::{SnapshotExportFormat, export_snapshots};
pub use web_import::{HtmlImportMode, WebImportOptions, convert_managed_web_archive};

#[cfg(target_os = "macos")]
mod macos_rtf;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub fn import_scrivener(path: &Path) -> io::Result<Project> {
    import_scrivener_with_warnings(path).map(|import| import.project)
}

pub struct ScrivenerImport {
    pub project: Project,
    pub warnings: Vec<String>,
    pub binder_recovered: bool,
}

pub fn import_scrivener_with_warnings(path: &Path) -> io::Result<ScrivenerImport> {
    import_scrivener_package(path, ScrivenerOpenMode::Import)
}

pub fn open_scrivener_with_warnings(path: &Path) -> io::Result<ScrivenerImport> {
    open_scrivener_with_mobile_snapshots(path, false)
}

pub fn open_scrivener_with_mobile_snapshots(
    path: &Path,
    snapshot_mobile_updates: bool,
) -> io::Result<ScrivenerImport> {
    import_scrivener_package(
        path,
        ScrivenerOpenMode::Open {
            snapshot_mobile_updates,
        },
    )
}

pub fn open_scrivener_desktop_with_warnings(path: &Path) -> io::Result<ScrivenerImport> {
    import_scrivener_package(path, ScrivenerOpenMode::DesktopOnly)
}

#[derive(PartialEq, Eq)]
enum ScrivenerOpenMode {
    Import,
    Open { snapshot_mobile_updates: bool },
    DesktopOnly,
}

fn import_scrivener_package(path: &Path, mode: ScrivenerOpenMode) -> io::Result<ScrivenerImport> {
    let allow_recovery = mode != ScrivenerOpenMode::Import;
    let from_manifest = has_extension(path, "scrivx");
    let root = if from_manifest {
        path.parent()
            .ok_or_else(|| invalid("The manifest needs an enclosing project directory."))?
    } else {
        path
    }
    .canonicalize()?;

    if !root.is_dir() {
        return Err(invalid("Choose a Scrivener project directory."));
    }
    let manifest = if from_manifest {
        root.join(
            path.file_name()
                .ok_or_else(|| invalid("Missing manifest name."))?,
        )
    } else {
        find_manifest(&root, allow_recovery)?
    };
    let primary = read_member(&root, &manifest)?;
    let parsed = primary.as_deref().map(parse_manifest).transpose();
    if let Ok(Some(document)) = &parsed
        && legacy_open::is_manifest(document.root_element())
    {
        binder_recovery::validate_version_marker(&root)?;
        let desktop = document.root_element();
        if let ScrivenerOpenMode::Open {
            snapshot_mobile_updates,
        } = mode
            && let Some(import) = mobile_open::apply::try_apply_legacy(
                &root,
                &manifest,
                primary.as_deref().expect("parsed desktop manifest"),
                desktop,
                snapshot_mobile_updates,
            )?
        {
            return Ok(import);
        }
        if mode == ScrivenerOpenMode::DesktopOnly {
            mobile_open::validate_hierarchy(desktop)?;
        }
        return legacy_open::open(&root, &manifest, desktop);
    }
    if allow_recovery
        && !matches!(parsed, Ok(Some(_)))
        && member_exists(&root, &root.join("Files/Docs"))?
    {
        return Err(parsed
            .err()
            .unwrap_or_else(|| invalid("Missing project manifest.")));
    }
    if allow_recovery {
        binder_recovery::validate_version_marker(&root)?;
        if matches!(mode, ScrivenerOpenMode::Open { .. })
            && let Ok(document) = &parsed
            && let Some(import) = mobile_open::try_open(
                &root,
                &manifest,
                document.as_ref().map(Document::root_element),
            )?
        {
            return Ok(import);
        }
    }
    let data_root = root.join("Files").join("Data");
    if !member_exists(&root, &root.join("Files"))? || !root.join("Files").is_dir() {
        return Err(invalid(
            "The project manifest needs its accompanying Files directory.",
        ));
    }
    if member_exists(&root, &data_root)? && !data_root.is_dir() {
        return Err(invalid("The project data location is not a directory."));
    }

    let failure = match parsed {
        Ok(Some(doc)) => {
            let tree = doc.root_element();
            validate_manifest_version(tree)?;
            match child(tree, "Binder") {
                Some(binder) => {
                    let usable = !allow_recovery || binder_tree_is_usable(binder);
                    if let ScrivenerOpenMode::Open {
                        snapshot_mobile_updates,
                    } = mode
                        && usable
                        && let Some(import) = mobile_open::apply::try_apply(
                            &root,
                            &manifest,
                            primary.as_deref().expect("parsed desktop manifest"),
                            tree,
                            binder,
                            &data_root,
                            snapshot_mobile_updates,
                        )?
                    {
                        return Ok(import);
                    }
                    match import_binder(&root, &manifest, &data_root, tree, binder, false) {
                        result if usable || result.is_ok() => return result,
                        Err(failure) => failure,
                        Ok(_) => unreachable!("successful primary import returned above"),
                    }
                }
                None => invalid("The manifest has no document tree."),
            }
        }
        Ok(None) => invalid("Missing project manifest."),
        Err(failure) => failure,
    };
    if allow_recovery {
        binder_recovery::recover(&root, &manifest, primary.as_deref(), failure)
    } else {
        Err(failure)
    }
}

fn parse_manifest(bytes: &[u8]) -> io::Result<Document<'_>> {
    let xml = std::str::from_utf8(bytes).map_err(|_| invalid("The manifest is not UTF-8."))?;
    Document::parse(xml).map_err(|err| invalid(format!("Invalid project XML. {err}")))
}

fn validate_manifest_version(tree: Node<'_, '_>) -> io::Result<()> {
    if !tree.has_tag_name("ScrivenerProject") || tree.attribute("Version") != Some("2.0") {
        return Err(invalid("This project manifest version is unsupported."));
    }
    Ok(())
}

fn import_binder(
    root: &Path,
    manifest: &Path,
    data_root: &Path,
    tree: Node<'_, '_>,
    binder: Node<'_, '_>,
    recovering: bool,
) -> io::Result<ScrivenerImport> {
    import_binder_from(
        root,
        manifest,
        tree,
        binder,
        BinderPayloads {
            desktop_data: data_root,
            overrides: None,
            legacy: None,
            allow_empty_rtf: false,
        },
        recovering,
    )
}

#[derive(Clone, Copy)]
struct BinderPayloads<'a> {
    desktop_data: &'a Path,
    overrides: Option<&'a HashMap<Uuid, ItemPayload<'a>>>,
    legacy: Option<&'a legacy_open::Payloads>,
    allow_empty_rtf: bool,
}

fn import_binder_from(
    root: &Path,
    manifest: &Path,
    tree: Node<'_, '_>,
    binder: Node<'_, '_>,
    payloads: BinderPayloads<'_>,
    recovering: bool,
) -> io::Result<ScrivenerImport> {
    let labels = definitions(tree, "LabelSettings", "Labels", "Label");
    let statuses = definitions(tree, "StatusSettings", "StatusItems", "Status");
    let mut project = Project::new(file_stem(manifest));
    if let Some(identity) = tree
        .attribute("Identifier")
        .and_then(|value| Uuid::parse_str(value).ok())
    {
        project.id = identity;
    }
    project.editor_attribution = tree.attribute("LastEditor").map(str::to_owned);
    project.completions = project_completions(tree);
    let (identities, image_titles) = binder_identities(binder);
    let mut script_format_warnings = Vec::new();
    project.script_format = scrivener_script_format::read(root, &mut script_format_warnings);
    let default_script_format = ScriptFormat::default();
    let custom_fields = custom_metadata::read_definitions(tree);
    let named_styles = scrivener_named_styles::read_definitions(root);
    let source = ImportSource {
        root,
        payloads,
        recovering,
        labels: &labels,
        statuses: &statuses,
        custom_fields: &custom_fields,
        named_styles: &named_styles,
        identities: &identities,
        image_titles: &image_titles,
        script_format: project
            .script_format
            .as_ref()
            .unwrap_or(&default_script_format),
    };
    let mut import_warnings = Vec::new();
    project.items = binder
        .children()
        .filter(|node| node.has_tag_name("BinderItem"))
        .map(|node| {
            import_node(
                node,
                &source,
                &mut project.playback_positions_ms,
                &mut import_warnings,
            )
        })
        .collect::<io::Result<_>>()?;
    project.metadata.fields = custom_fields.into_definitions();
    project.formatting.styles = named_styles.into_styles();
    corkboards::import(tree, binder, &mut project);
    let [main, supporting] = corkboard_sizing::read(root);
    project.group_views.set_card_sizing(false, main);
    project.group_views.set_card_sizing(true, supporting);
    project.validate().map_err(|err| invalid(err.to_string()))?;
    let (mut targets, mut warnings) = writing_history::read(root, tree);
    document_targets::read(binder, &mut targets, &mut warnings);
    project.targets = targets;
    project.direct_page_layout = page_setup::read(root, tree, &mut warnings);
    legacy_compile_settings::import(root, tree, &mut project);
    if payloads.legacy.is_none() {
        saved_search_collections::read(tree, &mut project, &mut warnings);
    }
    warnings.extend(script_format_warnings);
    warnings.extend(import_warnings);
    Ok(ScrivenerImport {
        project,
        warnings,
        binder_recovered: recovering,
    })
}

fn project_completions(project: Node<'_, '_>) -> Vec<CompletionEntry> {
    child(project, "AutoCompleteList")
        .into_iter()
        .flat_map(|list| list.children())
        .filter(|row| row.has_tag_name("Completion"))
        .filter_map(|row| {
            let term = row.text().filter(|term| !term.is_empty())?;
            let scope = row
                .attribute("Scope")
                .map_or(CompletionScope::All, project_completion_scope);
            Some(CompletionEntry::new(term.to_owned(), scope))
        })
        .collect()
}

fn project_completion_scope(value: &str) -> CompletionScope {
    let value = value.trim_start();
    let digits_start = usize::from(value.starts_with(['+', '-']));
    let digits = value[digits_start..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    let scope = if digits == 0 {
        0
    } else {
        value[..digits_start + digits]
            .parse::<i64>()
            .unwrap_or_else(|_| {
                if value.starts_with('-') {
                    i64::MIN
                } else {
                    i64::MAX
                }
            })
    };
    match scope {
        -2 => CompletionScope::All,
        -1 => CompletionScope::GeneralText,
        _ => usize::try_from(scope)
            .map_or(CompletionScope::Unresolved(scope), CompletionScope::Element),
    }
}

pub fn import_file(path: &Path) -> io::Result<Item> {
    import_file_with_options(path, &WebImportOptions::default())
}

pub fn import_file_into_project(
    path: &Path,
    options: &WebImportOptions,
    project: &Project,
) -> io::Result<Item> {
    let mut item = import_file_with_options(path, options)?;
    if has_extension(path, "txt") {
        import_proof_links(&mut item, project);
    }
    Ok(item)
}

fn import_proof_links(item: &mut Item, project: &Project) {
    use std::fmt::Write as _;

    let mut text = String::with_capacity(item.text.len());
    let mut links = Vec::new();
    for line in item.text.split_inclusive('\n') {
        let content = line
            .strip_suffix("\r\n")
            .or_else(|| line.strip_suffix('\n'))
            .unwrap_or(line);
        let target = content
            .strip_prefix("<ID:")
            .and_then(|marker| marker.strip_suffix('>'))
            .filter(|marker| marker.len() == 36)
            .and_then(|marker| {
                let id = Uuid::try_parse(marker).ok()?;
                (marker == format!("{:X}", id.hyphenated())).then_some(id)
            })
            .and_then(|id| project.get(id));
        if let Some(target) = target {
            let start = text.len();
            write!(text, "[Open \"{}\"]", target.title).expect("writing to a String succeeds");
            links.push((start..text.len(), target.id));
            text.push_str(&line[content.len()..]);
        } else {
            text.push_str(line);
        }
    }
    if !links.is_empty() {
        item.text = text;
        let rich = item.rich_text.get_or_insert_with(Default::default);
        for (range, target) in links {
            rich.set_proof_reference(&item.text, range, target);
        }
    }
}

pub fn import_file_with_options(path: &Path, options: &WebImportOptions) -> io::Result<Item> {
    let mut item = Item::new(file_stem(path), Kind::Text);
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "html" | "htm" | "webarchive") {
        return web_import::import(path, &ext, options, item);
    }
    let mut file = fs::File::open(path)?;
    item.created_at = creation_timestamp(&file);
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    if options.import_as_plain_text(&ext) {
        item.text = plain_text(&data)?;
        return Ok(item);
    }
    match ext.as_str() {
        "txt" | "md" | "markdown" | "csv" | "tsv" => item.text = plain_text(&data)?,
        "fdx" => {
            let mut imported = final_draft::parse(
                &data,
                &item.title,
                FinalDraftImport::Single,
                Default::default(),
            )?
            .remove(0);
            imported.created_at = item.created_at;
            return Ok(imported);
        }
        "fountain" => {
            let (script, body, rich) =
                crate::scriptwriting::ScriptDocument::import_fountain(&plain_text(&data)?);
            if !rich.preserved_ranges().is_empty() {
                item.rich_text = Some(rich);
            }
            item.script = Some(script);
            item.text = body;
        }
        "rtf" => {
            import_rtf_body(&mut item, path, &data)?;
            item.attachments.push(attachment(path, &data));
        }
        _ => {
            item.included = false;
            item.attachments.push(attachment(path, &data));
        }
    }
    Ok(item)
}

fn creation_timestamp(file: &fs::File) -> Option<ItemTimestamp> {
    file.metadata()
        .and_then(|metadata| metadata.created())
        .ok()
        .and_then(|created| created.duration_since(UNIX_EPOCH).ok())
        .map(|duration| ItemTimestamp::UnixSeconds(duration.as_secs()))
}

#[derive(Clone, Copy)]
pub enum TextEncoding {
    Utf8,
    Latin1,
}

impl TextEncoding {
    pub const ALL: [Self; 2] = [Self::Utf8, Self::Latin1];

    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Latin1 => "ISO-8859-1 (Latin-1)",
        }
    }
}

/// Exports the current document body without Compile transformations.
pub fn export_text(item: &Item, encoding: TextEncoding, path: &Path) -> io::Result<()> {
    if item.kind != Kind::Text {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Select a text document.",
        ));
    }
    let marker = crate::rich_text::IMAGE_MARKER;
    let text = if item.text.contains(marker) {
        std::borrow::Cow::Owned(item.text.replace(marker, ""))
    } else {
        std::borrow::Cow::Borrowed(item.text.as_str())
    };
    match encoding {
        TextEncoding::Utf8 => crate::writing::write_output(text.as_bytes(), path),
        TextEncoding::Latin1 => {
            let data = text
                .chars()
                .map(|character| {
                    u8::try_from(u32::from(character)).map_err(|_| {
                        invalid(format!(
                            "Character U+{:04X} cannot be represented in {}. Choose UTF-8 to preserve it.",
                            u32::from(character),
                            encoding.name(),
                        ))
                    })
                })
                .collect::<io::Result<Vec<_>>>()?;
            crate::writing::write_output(&data, path)
        }
    }
}

pub fn export_docx(
    item: &Item,
    remove_comments_and_annotations: bool,
    destination: &Path,
) -> io::Result<()> {
    if item.kind != Kind::Text {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Select a text document.",
        ));
    }
    crate::compile::export_individual_docx(None, item, remove_comments_and_annotations, destination)
}

pub fn export_fountain(item: &Item, path: &Path) -> io::Result<()> {
    let script = item
        .script
        .as_ref()
        .ok_or_else(|| invalid("Select a script document."))?;
    let preserved = item
        .rich_text
        .as_ref()
        .map_or(&[][..], crate::rich_text::RichText::preserved_ranges);
    crate::writing::write_output(
        script
            .to_fountain_with_preserved(&item.text, preserved)
            .as_bytes(),
        path,
    )
}

pub fn export_attachment(attachment: &Attachment, path: &Path) -> io::Result<()> {
    let data = STANDARD
        .decode(&attachment.data_base64)
        .map_err(|err| invalid(err.to_string()))?;
    crate::writing::write_output(&data, path)
}

#[derive(Clone, Copy)]
struct PayloadDirectory<'a> {
    root: &'a Path,
    path: &'a Path,
}

#[derive(Clone, Copy, Default)]
struct ItemPayload<'a> {
    body: Option<PayloadDirectory<'a>>,
    inspector: Option<PayloadDirectory<'a>>,
    media: Option<PayloadDirectory<'a>>,
}

struct ImportSource<'a> {
    root: &'a Path,
    payloads: BinderPayloads<'a>,
    recovering: bool,
    labels: &'a HashMap<&'a str, &'a str>,
    statuses: &'a HashMap<&'a str, &'a str>,
    custom_fields: &'a custom_metadata::Definitions,
    named_styles: &'a scrivener_named_styles::Definitions,
    identities: &'a HashMap<&'a str, Uuid>,
    image_titles: &'a HashMap<Uuid, &'a str>,
    script_format: &'a ScriptFormat,
}

fn import_node(
    node: Node<'_, '_>,
    source: &ImportSource<'_>,
    playback_positions: &mut BTreeMap<Uuid, u64>,
    warnings: &mut Vec<String>,
) -> io::Result<Item> {
    let ImportSource {
        root,
        payloads,
        recovering,
        labels,
        statuses,
        custom_fields,
        named_styles,
        identities,
        image_titles,
        script_format,
    } = *source;
    let id = node
        .attribute("UUID")
        .ok_or_else(|| invalid("An item has no identifier."))?;
    let uuid = Uuid::parse_str(id).map_err(|_| invalid("An item has an invalid identifier."))?;
    let item_type = node
        .attribute("Type")
        .ok_or_else(|| invalid("An item has no type."))?;
    let kind = match item_type {
        "DraftFolder" => Kind::Draft,
        "ResearchFolder" => Kind::Research,
        "TrashFolder" => Kind::Trash,
        "Folder" => Kind::Folder,
        _ => Kind::Text,
    };
    let title = text(node, "Title").unwrap_or(if item_type == "Text" { "" } else { "Untitled" });
    let mut item = Item::new(title, kind);
    item.id = uuid;
    for (timestamp, attribute) in [
        (&mut item.created_at, "Created"),
        (&mut item.modified_at, "Modified"),
    ] {
        *timestamp = node
            .attribute(attribute)
            .filter(|value| !value.trim().is_empty())
            .map(|value| ItemTimestamp::Imported(value.to_owned()));
    }
    let metadata = child(node, "MetaData");
    custom_fields.read_values(node, &mut item.metadata);
    item.included = metadata
        .and_then(|node| text(node, "IncludeInCompile"))
        .map_or(item_type == "Text", |value| value == "Yes");
    item.label = metadata
        .and_then(|node| text(node, "LabelID"))
        .and_then(|key| labels.get(key))
        .map(|value| (*value).to_owned());
    item.status = metadata
        .and_then(|node| text(node, "StatusID"))
        .and_then(|key| statuses.get(key))
        .map(|value| (*value).to_owned());

    if let Some(children) = child(node, "Children") {
        item.children = children
            .children()
            .filter(|node| node.has_tag_name("BinderItem"))
            .map(|node| import_node(node, source, playback_positions, warnings))
            .collect::<io::Result<_>>()?;
    }

    let extension = metadata
        .and_then(|node| text(node, "FileExtension"))
        .map(|ext| ext.trim().to_ascii_lowercase());
    let alias_format = match (item_type, extension.as_deref()) {
        ("PDF", _) => Some(LinkedAliasFormat::Pdf),
        ("Image", Some("png")) => Some(LinkedAliasFormat::Png),
        ("Media", Some("wav")) => Some(LinkedAliasFormat::Wav),
        ("Media", Some("mov")) => Some(LinkedAliasFormat::Mov),
        _ => None,
    };
    let media_settings = child(node, "MediaSettings");
    let linked_alias = media_settings
        .and_then(|settings| child(settings, "IsAlias"))
        .filter(|alias| alias.text().is_some_and(|value| value.trim() == "Yes"))
        .zip(alias_format);
    if let Some((alias, format)) = linked_alias {
        item.external_media_alias_format = Some(format);
        item.external_media = alias
            .attribute("Path")
            .map(Path::new)
            .filter(|path| path.is_absolute())
            .map(Path::to_owned);
        item.external_media_requires_relink = true;
        if format.is_playback()
            && let Some(seconds) = media_settings
                .and_then(|settings| text(settings, "PlaybackPosition"))
                .and_then(|value| value.trim().parse::<f64>().ok())
        {
            let milliseconds = (seconds * 1000.0).round();
            if milliseconds >= 1.0 && milliseconds < u64::MAX as f64 {
                playback_positions.insert(uuid, milliseconds as u64);
            }
        }
    }

    let payload = (|| -> io::Result<bool> {
        if let Some(legacy) = payloads.legacy {
            legacy.import(&mut item, node, source, warnings)?;
            return Ok(true);
        }
        let default_directory;
        let ItemPayload {
            body,
            inspector,
            media,
        } = if let Some(payload) = payloads
            .overrides
            .and_then(|overrides| overrides.get(&uuid))
        {
            *payload
        } else {
            default_directory = item_payload_directory(root, payloads.desktop_data, uuid)?;
            let directory = default_directory
                .as_deref()
                .map(|path| PayloadDirectory { root, path });
            ItemPayload {
                body: directory,
                inspector: directory,
                media: directory,
            }
        };

        let mut body_modified = None;
        if let Some(PayloadDirectory { root, path }) = body {
            let content = path.join("content.rtf");
            if payloads.allow_empty_rtf && empty_file(root, &content)? {
                item.attachments.push(attachment(&content, &[]));
            } else {
                import_body_content(
                    &mut item,
                    root,
                    &content,
                    identities,
                    image_titles,
                    warnings,
                )?;
                named_styles.restore(root, &content, &mut item);
            }
            if payloads.overrides.is_some() {
                let styles = path.join("content.styles");
                if let Some(data) = read_member(root, &styles)? {
                    item.attachments.push(attachment(&styles, &data));
                }
            }
            body_modified = payload_modified_at(&content);
        }
        let mut synopsis_modified = None;
        let mut notes_modified = None;
        if let Some(PayloadDirectory { root, path }) = inspector {
            let notes = path.join("notes.rtf");
            if payloads.allow_empty_rtf && empty_file(root, &notes)? {
                item.notes = Some(String::new());
            } else if member_exists(root, &notes)? {
                import_rtf_note(&mut item, root, &notes, identities)?;
            }
            let synopsis = path.join("synopsis.txt");
            if let Some(data) = read_member(root, &synopsis)? {
                item.synopsis = Some(plain_text(&data)?);
            }
            synopsis_modified = payload_modified_at(&synopsis);
            notes_modified = payload_modified_at(&notes);
        }
        item.import_payload_dates(body_modified, synopsis_modified, notes_modified);

        if let Some(PayloadDirectory { root, path }) = media {
            let mut files = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
            files.sort_by_key(|entry| entry.file_name());
            for file in files {
                let path = file.path();
                if !is_scrivener_media_payload(&path) {
                    continue;
                }
                if let Some((_, format)) = linked_alias
                    && has_extension(&path, format.extension())
                {
                    if !member_exists(root, &path)? || !path.is_file() {
                        return Err(invalid("A project alias is not a regular file."));
                    }
                    #[cfg(target_os = "macos")]
                    if let Some(target) = resolve_media_alias(&path, format) {
                        item.external_media = Some(target);
                        item.external_media_requires_relink = false;
                    }
                    continue;
                }
                if let Some(data) = read_member(root, &path)? {
                    item.attachments.push(attachment(&path, &data));
                }
            }
        }
        Ok(!item.attachments.is_empty()
            || ((body.is_some() || inspector.is_some() || media.is_some())
                && item.external_media_alias_format.is_some()))
    })();
    match payload {
        Ok(false) if recovering && kind == Kind::Text => {
            warnings.push(format!("Content for “{}” is unavailable.", item.title));
        }
        Err(error) if recovering => {
            warnings.push(format!(
                "Some content for “{}” is unavailable. {error}",
                item.title
            ));
        }
        Err(error) => return Err(error),
        _ => {}
    }
    if item_type == "Text"
        && child(node, "TextSettings").and_then(|settings| text(settings, "TextMode"))
            == Some("Script")
    {
        item.set_script_mode(true, script_format);
    }
    Ok(item)
}

fn empty_file(root: &Path, path: &Path) -> io::Result<bool> {
    Ok(member_exists(root, path)? && fs::metadata(path)?.len() == 0)
}

fn import_body_content(
    item: &mut Item,
    root: &Path,
    content: &Path,
    identities: &HashMap<&str, Uuid>,
    image_titles: &HashMap<Uuid, &str>,
    warnings: &mut Vec<String>,
) -> io::Result<()> {
    let data = read_member(root, content)?;
    #[cfg(target_os = "macos")]
    import_scrivener_rtf_body(item, root, content, data.as_deref(), identities, warnings)?;
    #[cfg(not(target_os = "macos"))]
    let _ = (identities, warnings);
    if let Some(data) = data {
        #[cfg(not(target_os = "macos"))]
        import_rtf_body(item, content, &data)?;
        binder_inline_images::restore(item, image_titles);
        item.attachments.push(attachment(content, &data));
    }
    Ok(())
}

fn item_payload_directory(root: &Path, data_root: &Path, id: Uuid) -> io::Result<Option<PathBuf>> {
    for spelling in [id.to_string(), id.to_string().to_ascii_uppercase()] {
        let directory = data_root.join(spelling);
        if member_exists(root, &directory)? {
            if !directory.is_dir() {
                return Err(invalid("An item payload is not a directory."));
            }
            return Ok(Some(directory));
        }
    }
    Ok(None)
}

fn is_scrivener_media_payload(path: &Path) -> bool {
    path.file_stem().and_then(|name| name.to_str()) == Some("content")
        && !["rtf", "styles", "comments"]
            .iter()
            .any(|ext| has_extension(path, ext))
}

fn payload_modified_at(path: &Path) -> Option<ItemTimestamp> {
    let timestamp = path.metadata().ok()?.modified().ok()?;
    let duration = timestamp.duration_since(UNIX_EPOCH).ok()?;
    Some(ItemTimestamp::UnixTime {
        seconds: duration.as_secs(),
        nanoseconds: duration.subsec_nanos(),
    })
}

#[cfg(target_os = "macos")]
fn resolve_media_alias(path: &Path, format: LinkedAliasFormat) -> Option<PathBuf> {
    use objc2_foundation::{NSURL, NSURLBookmarkResolutionOptions as Options};
    use std::os::unix::fs::MetadataExt;

    objc2::rc::autoreleasepool(|_| {
        let alias = NSURL::from_file_path(path)?;
        let target = NSURL::URLByResolvingAliasFileAtURL_options_error(
            &alias,
            Options::WithoutUI | Options::WithoutMounting,
        )
        .ok()?
        .to_file_path()?;
        if !target.is_absolute() {
            return None;
        }
        // Foundation returns the input file for a regular URL that is already resolved.
        let alias_metadata = path.metadata().ok()?;
        let target_metadata = target.metadata().ok()?;
        if (alias_metadata.dev(), alias_metadata.ino())
            == (target_metadata.dev(), target_metadata.ino())
        {
            return None;
        }
        format.validate(&target).ok()?;
        Some(target)
    })
}

fn binder_identities<'a>(binder: Node<'a, '_>) -> (HashMap<&'a str, Uuid>, HashMap<Uuid, &'a str>) {
    let mut identities = HashMap::new();
    let mut image_titles = HashMap::new();
    let mut groups = vec![binder];
    while let Some(group) = groups.pop() {
        for node in group
            .children()
            .filter(|node| node.has_tag_name("BinderItem"))
        {
            if let Some(identity) = node.attribute("UUID")
                && let Ok(uuid) = Uuid::parse_str(identity)
            {
                identities.insert(identity, uuid);
                if matches!(node.attribute("Type"), Some("Image" | "PDF"))
                    && let Some(title) =
                        text(node, "Title").filter(|title| !title.trim().is_empty())
                {
                    image_titles.insert(uuid, title);
                }
            }
            if let Some(children) = child(node, "Children") {
                groups.push(children);
            }
        }
    }
    (identities, image_titles)
}

fn import_rtf_note(
    item: &mut Item,
    root: &Path,
    path: &Path,
    identities: &HashMap<&str, Uuid>,
) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    if let Some(bytes) = read_member(root, path)?
        && let Ok((text, links)) = macos_rtf::read_note(&bytes)
    {
        item.notes = Some(text);
        for link in links {
            if let Some(target) = resolve_rtf_link(link.destination, identities) {
                item.set_note_link(link.range, target);
            }
        }
        return Ok(());
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (root, identities);
    item.notes = Some(read_rtf(path)?);
    Ok(())
}

#[cfg(target_os = "macos")]
fn resolve_rtf_link(
    destination: String,
    identities: &HashMap<&str, Uuid>,
) -> Option<ReferenceTarget> {
    if scrivener_linked_notes::destination_id(&destination).is_some() {
        None
    } else if let Some(identity) = destination.strip_prefix("scrivlnk://") {
        identities.get(identity).copied().map(ReferenceTarget::Item)
    } else {
        Some(ReferenceTarget::External(destination))
    }
}

fn binder_tree_is_usable(binder: Node<'_, '_>) -> bool {
    let mut roots = [0; 3];
    let mut ids = std::collections::HashSet::new();
    for item in binder
        .descendants()
        .filter(|node| node.has_tag_name("BinderItem"))
    {
        let Some(id) = item
            .attribute("UUID")
            .and_then(|value| Uuid::parse_str(value).ok())
        else {
            return false;
        };
        if !ids.insert(id) {
            return false;
        }
        let role = match item.attribute("Type") {
            Some("DraftFolder") => 0,
            Some("ResearchFolder") => 1,
            Some("TrashFolder") => 2,
            Some(_) => continue,
            None => return false,
        };
        if item.parent() != Some(binder) {
            return false;
        }
        roots[role] += 1;
    }
    roots == [1, 1, 1]
}

fn manifest_for(root: &Path) -> io::Result<PathBuf> {
    find_manifest(root, false)
}

fn find_manifest(root: &Path, allow_missing: bool) -> io::Result<PathBuf> {
    let expected = root.join(format!("{}.scrivx", file_stem(root)));
    if member_exists(root, &expected)? {
        return Ok(expected);
    }
    let mut candidates = fs::read_dir(root)?
        .collect::<io::Result<Vec<_>>>()?
        .into_iter()
        .map(|entry| entry.path())
        .filter(|path| has_extension(path, "scrivx"));
    match (candidates.next(), candidates.next()) {
        (Some(file), None) => Ok(file),
        (None, None) if allow_missing => Ok(expected),
        _ => Err(invalid("Choose the project's single manifest.")),
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".into())
}

fn member_exists(root: &Path, path: &Path) -> io::Result<bool> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| invalid("A package member leaves the project directory."))?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(invalid("Invalid package member name."));
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(invalid("A package member is a symbolic link."));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

pub(crate) fn open_regular(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Reject a symlink or FIFO substituted after the package path check.
        #[cfg(target_os = "macos")]
        let (no_follow, non_block) = (0x100, 0x0004);
        #[cfg(target_os = "linux")]
        let (no_follow, non_block) = (0x20000, 0x800);
        options.custom_flags(no_follow | non_block);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("The source is not a regular file."));
    }
    Ok(file)
}

fn read_member(root: &Path, file: &Path) -> io::Result<Option<Vec<u8>>> {
    if !member_exists(root, file)? {
        return Ok(None);
    }
    if !file.is_file() {
        return Err(invalid("A project payload is not a regular file."));
    }
    fs::read(file).map(Some)
}

#[cfg(target_os = "macos")]
pub fn decode_rtf_text(data: &[u8]) -> io::Result<(String, Option<crate::rich_text::RichText>)> {
    macos_rtf::read(data)
}

#[cfg(target_os = "macos")]
pub fn decode_clipboard_rtf(
    data: &[u8],
) -> io::Result<(String, Option<crate::rich_text::RichText>)> {
    macos_rtf::read_body(
        data,
        Some(&|url| {
            let target = crate::organization::ReferenceTarget::External(url);
            target.validate().ok().map(|()| target)
        }),
    )
}

pub(crate) fn decode_sync_rtf(
    bytes: &[u8],
    project: Option<&Project>,
    omit_style_identities: bool,
) -> io::Result<(String, Option<crate::rich_text::RichText>)> {
    #[cfg(target_os = "macos")]
    {
        macos_rtf::read_sync_body(bytes, project, omit_style_identities)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (bytes, project, omit_style_identities);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "RTF sync requires macOS",
        ))
    }
}

#[cfg(target_os = "macos")]
fn import_scrivener_rtf_body(
    item: &mut Item,
    root: &Path,
    path: &Path,
    manuscript: Option<&[u8]>,
    identities: &HashMap<&str, Uuid>,
    warnings: &mut Vec<String>,
) -> io::Result<()> {
    let sidecar = read_member(root, &path.with_extension("comments"));
    let mut notes = scrivener_linked_notes::LinkedNotes::read(
        sidecar.as_ref().ok().and_then(|bytes| bytes.as_deref()),
        manuscript,
    );
    let mut omitted_pdf = false;
    if let Some(data) = manuscript {
        match macos_rtf::read_import_body(
            data,
            &|destination| resolve_rtf_link(destination, identities),
            &mut notes,
            &mut omitted_pdf,
        ) {
            Ok((text, rich)) => {
                item.text = text;
                item.rich_text = rich;
            }
            Err(_) => item.text = read_rtf(path)?,
        }
    }
    if omitted_pdf {
        warnings.push(format!(
            "Some inline PDFs could not be imported in “{}”.",
            item.title
        ));
    }
    if sidecar.is_err() || notes.has_unresolved(item.rich_text.as_ref()) {
        warnings.push(format!(
            "Some linked comments or footnotes could not be imported in “{}”.",
            item.title
        ));
    }
    Ok(())
}

fn import_rtf_body(item: &mut Item, path: &Path, data: &[u8]) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    if let Ok((text, rich)) = decode_rtf_text(data) {
        item.text = text;
        item.rich_text = rich;
        return Ok(());
    }
    #[cfg(not(target_os = "macos"))]
    let _ = data;
    item.text = read_rtf(path)?;
    Ok(())
}

fn read_rtf(path: &Path) -> io::Result<String> {
    if !path.is_file() {
        return Err(invalid("A rich-text payload is not a regular file."));
    }
    let path = path.canonicalize()?;
    let output = Command::new("/usr/bin/textutil")
        .args([
            "-convert",
            "txt",
            "-encoding",
            "UTF-8",
            "-stdout",
            "-format",
            "rtf",
        ])
        .arg(path)
        .output()?;
    if !output.status.success() {
        return Err(invalid(format!(
            "Could not read RTF. {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    plain_text(&output.stdout)
}

fn plain_text(data: &[u8]) -> io::Result<String> {
    if let Some((little_endian, payload)) = data
        .strip_prefix(&[0xff, 0xfe])
        .map(|data| (true, data))
        .or_else(|| data.strip_prefix(&[0xfe, 0xff]).map(|data| (false, data)))
    {
        if payload.len() % 2 != 0 {
            return Err(invalid("The UTF-16 file is truncated."));
        }
        let units = payload
            .chunks_exact(2)
            .map(|pair| {
                let bytes = [pair[0], pair[1]];
                if little_endian {
                    u16::from_le_bytes(bytes)
                } else {
                    u16::from_be_bytes(bytes)
                }
            })
            .collect::<Vec<_>>();
        return String::from_utf16(&units)
            .map_err(|_| invalid("The UTF-16 file contains invalid text."));
    }
    std::str::from_utf8(data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(data))
        .map(str::to_owned)
        .map_err(|_| invalid("The text is neither UTF-8 nor UTF-16 with a byte-order mark."))
}

fn attachment(path: &Path, bytes: &[u8]) -> Attachment {
    Attachment {
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        data_base64: STANDARD.encode(bytes),
    }
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|candidate| candidate.has_tag_name(name))
}

fn text<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<&'a str> {
    child(node, name)?.text()
}

fn definitions<'a, 'input>(
    node: Node<'a, 'input>,
    settings: &str,
    group: &str,
    entry: &str,
) -> HashMap<&'a str, &'a str> {
    child(node, settings)
        .and_then(|node| child(node, group))
        .into_iter()
        .flat_map(|node| node.children())
        .filter(|node| node.has_tag_name(entry))
        .filter_map(|node| Some((node.attribute("ID")?, node.text()?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    fn write_finder_alias(target: &Path, alias: &Path) {
        use objc2_foundation::{NSURL, NSURLBookmarkCreationOptions};
        objc2::rc::autoreleasepool(|_| {
            let target = NSURL::from_file_path(target).unwrap();
            let bookmark = target
                .bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
                    NSURLBookmarkCreationOptions::SuitableForBookmarkFile,
                    None,
                    None,
                )
                .unwrap();
            let alias_url = NSURL::from_file_path(alias).unwrap();
            NSURL::writeBookmarkData_toURL_options_error(&bookmark, &alias_url, Default::default())
                .unwrap();
        });
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn research_media_a02_imports_finder_aliases_without_embedding_their_bytes() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-linked-pdf-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let id = Uuid::new_v4();
        let managed_id = Uuid::new_v4();
        let [draft, research, trash] = std::array::from_fn::<_, 3, _>(|_| Uuid::new_v4());
        let missing = directory.join("Missing original.pdf");
        let moved = directory.join("Moved original.pdf");
        let replacement = directory.join("Replacement café.pdf");
        let make_package = |name, historical: &Path| {
            let root = directory.join(name);
            let data = root.join("Files/Data");
            let alias_folder = data.join(id.to_string());
            let managed_folder = data.join(managed_id.to_string());
            fs::create_dir_all(&alias_folder).unwrap();
            fs::create_dir_all(&managed_folder).unwrap();
            let manifest = format!(
                r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{draft}" Type="DraftFolder"/>
<BinderItem UUID="{research}" Type="ResearchFolder"><Children>
<BinderItem UUID="{id}" Type="PDF"><Title>Linked</Title><MediaSettings><CurrentPDFPage>0</CurrentPDFPage><IsAlias Path="{}">Yes</IsAlias></MediaSettings></BinderItem>
<BinderItem UUID="{managed_id}" Type="PDF"><Title>Managed</Title></BinderItem>
</Children></BinderItem>
<BinderItem UUID="{trash}" Type="TrashFolder"/>
</Binder></ScrivenerProject>"#,
                historical.display(),
            );
            fs::write(root.join("Fixture.scrivx"), manifest).unwrap();
            crate::print::write_pdf(&["Managed content"], &managed_folder.join("content.pdf"))
                .unwrap();
            crate::print::write_pdf(&["Target content"], historical).unwrap();
            let alias = alias_folder.join("content.pdf");
            write_finder_alias(historical, &alias);
            (root, alias)
        };
        let (unavailable_package, unavailable_alias) = make_package("Unavailable.scriv", &missing);
        let (moved_package, moved_alias) = make_package("Moved.scriv", &moved);
        fs::remove_file(&missing).unwrap();
        fs::rename(&moved, &replacement).unwrap();

        let mut unavailable = import_scrivener(&unavailable_package).unwrap();
        let resolved = import_scrivener(&moved_package).unwrap();
        for project in [&unavailable, &resolved] {
            let item = project.get(id).unwrap();
            assert_eq!(item.id, id);
            assert_eq!(item.title, "Linked");
            assert!(item.has_linked_media());
            assert!(item.attachments.is_empty());
            assert!(item.replaceable_media_kind().is_none());
            let managed = project.get(managed_id).unwrap();
            assert!(!managed.has_linked_media());
            assert_eq!(managed.attachments[0].name, "content.pdf");
        }
        let item = unavailable.get(id).unwrap();
        assert_eq!(item.external_media.as_deref(), Some(missing.as_path()));
        assert_eq!(item.linked_media(), None);
        let resolved_target = resolved.get(id).unwrap().linked_media().unwrap();
        assert_eq!(
            fs::read(resolved_target).unwrap(),
            fs::read(&replacement).unwrap()
        );

        // A02 projects written before typed alias metadata still relink as PDFs.
        unavailable.get_mut(id).unwrap().external_media_alias_format = None;
        let unavailable_save = directory.join("Unavailable.scbr");
        unavailable.write(&unavailable_save).unwrap();
        crate::print::write_pdf(&["Different document at stale address"], &missing).unwrap();
        unavailable = Project::read(&unavailable_save).unwrap();
        let item = unavailable.get_mut(id).unwrap();
        assert_eq!(item.external_media.as_deref(), Some(missing.as_path()));
        assert_eq!(item.linked_media(), None);
        assert!(
            item.relink_research_media(directory.join("Invalid.pdf"))
                .is_err()
        );
        assert_eq!(item.external_media.as_deref(), Some(missing.as_path()));
        assert!(item.relink_research_media(replacement.clone()).unwrap());
        assert!(!item.external_media_requires_relink);
        for (project, name) in [
            (&unavailable, "Relinked.scbr"),
            (&resolved, "Resolved.scbr"),
        ] {
            let saved = directory.join(name);
            project.write(&saved).unwrap();
            let reopened = Project::read(&saved).unwrap();
            let item = reopened.get(id).unwrap();
            assert_eq!(item.linked_media(), project.get(id).unwrap().linked_media());
            assert_eq!(
                fs::read(item.linked_media().unwrap()).unwrap(),
                fs::read(&replacement).unwrap()
            );
            assert!(item.attachments.is_empty());
        }
        fs::remove_file(unavailable_alias).unwrap();
        fs::copy(&replacement, &moved_alias).unwrap();
        let ordinary_pdf_at_alias_location = import_scrivener(&moved_package).unwrap();
        let item = ordinary_pdf_at_alias_location.get(id).unwrap();
        assert_eq!(item.external_media.as_deref(), Some(moved.as_path()));
        assert_eq!(item.linked_media(), None);
        assert!(item.attachments.is_empty());
        fs::remove_file(&moved_alias).unwrap();
        std::os::unix::fs::symlink(&replacement, &moved_alias).unwrap();
        assert_eq!(
            import_scrivener(&moved_package).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn research_media_a03_keeps_png_aliases_linked_through_resolution_and_relink() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-linked-png-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let id = Uuid::new_v4();
        let [draft, research, trash, managed] = std::array::from_fn::<_, 4, _>(|_| Uuid::new_v4());
        let original = directory.join("Original.png");
        let replacement = directory.join("Replacement.png");
        let write_png = |path: &Path, width, height| {
            image::RgbImage::new(width, height).save(path).unwrap();
        };
        let make_package = |name| {
            let root = directory.join(name);
            let data = root.join("Files/Data");
            let alias_folder = data.join(id.to_string());
            let managed_folder = data.join(managed.to_string());
            fs::create_dir_all(&alias_folder).unwrap();
            fs::create_dir_all(&managed_folder).unwrap();
            let xml = format!(
                r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{draft}" Type="DraftFolder"/>
<BinderItem UUID="{research}" Type="ResearchFolder"><Children>
<BinderItem UUID="{id}" Type="Image"><Title>Linked image</Title>
<MetaData><FileExtension>png</FileExtension></MetaData>
<MediaSettings><IsAlias Path="{}">Yes</IsAlias></MediaSettings></BinderItem>
<BinderItem UUID="{managed}" Type="Image"><Title>Managed image</Title>
<MetaData><FileExtension>png</FileExtension></MetaData></BinderItem>
</Children></BinderItem>
<BinderItem UUID="{trash}" Type="TrashFolder"/>
</Binder></ScrivenerProject>"#,
                original.display(),
            );
            fs::write(root.join("Fixture.scrivx"), xml).unwrap();
            write_finder_alias(&original, &alias_folder.join("content.png"));
            write_png(&managed_folder.join("content.png"), 20, 10);
            root
        };
        let dimensions = |project: &Project| {
            let item = project.get(id).unwrap();
            assert_eq!(item.title, "Linked image");
            assert!(item.has_linked_media());
            assert!(item.attachments.is_empty());
            assert!(item.replaceable_media_kind().is_none());
            let managed_item = project.get(managed).unwrap();
            assert!(!managed_item.has_linked_media());
            assert_eq!(managed_item.attachments[0].name, "content.png");
            item.linked_media()
                .map(|path| image::image_dimensions(path).unwrap())
        };

        write_png(&original, 96, 64);
        let package = make_package("Original.scriv");
        let control = import_scrivener(&package).unwrap();
        assert_eq!(dimensions(&control), Some((96, 64)));
        fs::remove_file(&original).unwrap();
        let missing = import_scrivener(&package).unwrap();
        assert_eq!(dimensions(&missing), None);
        assert_eq!(
            missing.get(id).unwrap().external_media.as_deref(),
            Some(original.as_path())
        );
        let native = directory.join("Saved.scbr");
        missing.write(&native).unwrap();
        let mut missing = Project::read(&native).unwrap();

        write_png(&original, 200, 120);
        let moved_package = make_package("Moved.scriv");
        fs::rename(&original, &replacement).unwrap();
        let resolved = import_scrivener(&moved_package).unwrap();
        assert!(!original.exists());
        assert_eq!(dimensions(&resolved), Some((200, 120)));

        let wrong_format = directory.join("Wrong format.pdf");
        crate::print::write_pdf(&["PDF"], &wrong_format).unwrap();
        let corrupt = directory.join("Corrupt.png");
        fs::write(&corrupt, b"\x89PNG\r\n\x1a\n").unwrap();
        let item = missing.get_mut(id).unwrap();
        assert!(item.relink_research_media(wrong_format).is_err());
        assert!(item.relink_research_media(corrupt).is_err());
        assert_eq!(item.external_media.as_deref(), Some(original.as_path()));
        assert_eq!(item.linked_media(), None);
        assert!(item.relink_research_media(replacement.clone()).unwrap());
        missing.write(&native).unwrap();
        assert_eq!(
            dimensions(&Project::read(&native).unwrap()),
            Some((200, 120))
        );
        let resolved_native = directory.join("Resolved.scbr");
        resolved.write(&resolved_native).unwrap();
        assert_eq!(
            dimensions(&Project::read(&resolved_native).unwrap()),
            Some((200, 120))
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn research_media_a04_imports_audiovisual_aliases_and_relinks_at_zero() {
        let directory = std::env::temp_dir().join(format!("scribbler-linked-av-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        // Small container headers exercise import and relink without launching a decoder.
        let wav = b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\0\0\0".as_slice();
        let mov =
            b"\0\0\0\x14ftypqt  \0\0\0\0qt  \0\0\0\x08wide\0\0\0\x10moov\0\0\0\x08free".as_slice();
        for (extension, bytes, wrong_kind, seconds, milliseconds) in [
            ("wav", wav, mov, "0.834", 834),
            ("mov", mov, wav, "1.0124", 1012),
        ] {
            let [id, draft, research, trash] = std::array::from_fn::<_, 4, _>(|_| Uuid::new_v4());
            let original = directory.join(format!("Original.{extension}"));
            let replacement = directory.join(format!("Replacement.{extension}"));
            let wrong = directory.join(format!("Mislabeled.{extension}"));
            let make_package = |name: &str, position| {
                let root = directory.join(format!("{name}-{extension}.scriv"));
                let payload = root.join("Files/Data").join(id.to_string());
                fs::create_dir_all(&payload).unwrap();
                let xml = format!(
                    r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{draft}" Type="DraftFolder"/>
<BinderItem UUID="{research}" Type="ResearchFolder"><Children>
<BinderItem UUID="{id}" Type="Media"><Title>Linked media</Title>
<MetaData><FileExtension>{extension}</FileExtension></MetaData>
<MediaSettings><PlaybackPosition>{position}</PlaybackPosition><IsAlias Path="{}">Yes</IsAlias></MediaSettings>
</BinderItem></Children></BinderItem>
<BinderItem UUID="{trash}" Type="TrashFolder"/>
</Binder></ScrivenerProject>"#,
                    original.display(),
                );
                fs::write(root.join("Fixture.scrivx"), xml).unwrap();
                write_finder_alias(&original, &payload.join(format!("content.{extension}")));
                root
            };
            fs::write(&original, bytes).unwrap();
            let package = make_package("Original", seconds);
            let control = import_scrivener(&package).unwrap();
            assert_eq!(
                control.get(id).unwrap().linked_media(),
                Some(original.as_path())
            );
            assert_eq!(control.playback_positions_ms[&id], milliseconds);

            fs::remove_file(&original).unwrap();
            let mut missing = import_scrivener(&package).unwrap();
            let item = missing.get(id).unwrap();
            assert!(item.has_linked_media());
            assert_eq!(item.external_media.as_deref(), Some(original.as_path()));
            assert_eq!(item.linked_media(), None);
            assert!(item.attachments.is_empty());
            assert_eq!(missing.playback_positions_ms[&id], milliseconds);

            fs::write(&original, bytes).unwrap();
            let moved_package = make_package("Moved", "0");
            fs::rename(&original, &replacement).unwrap();
            let resolved = import_scrivener(&moved_package).unwrap();
            assert_eq!(
                resolved.get(id).unwrap().linked_media(),
                Some(replacement.as_path())
            );
            assert!(!resolved.playback_positions_ms.contains_key(&id));

            fs::write(&wrong, wrong_kind).unwrap();
            assert!(missing.relink_research_media(id, wrong).is_err());
            assert_eq!(missing.playback_positions_ms[&id], milliseconds);
            assert!(
                missing
                    .relink_research_media(id, replacement.clone())
                    .unwrap()
            );
            for (name, project) in [("Relinked", missing), ("Resolved", resolved)] {
                let native = directory.join(format!("{name}-{extension}.scbr"));
                project.write(&native).unwrap();
                let reopened = Project::read(&native).unwrap();
                let item = reopened.get(id).unwrap();
                assert_eq!(item.title, "Linked media");
                assert_eq!(item.linked_media(), Some(replacement.as_path()));
                assert!(item.attachments.is_empty());
                assert!(!reopened.playback_positions_ms.contains_key(&id));
            }
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn individual_docx_keeps_literal_body_breaks_and_optional_comments() {
        use crate::rich_text::{AnnotationKind, FormatChange, RichText};

        let mut item = Item::new("Binder Title", Kind::Text);
        item.included = false;
        item.text = "Café <$projecttitle>\u{2028}Still here.\n\nEnd.".into();
        item.notes = Some("Inspector notes".into());
        item.children.push(Item::new("Child Title", Kind::Text));
        let mut rich = RichText::default();
        let end = "Café".len();
        assert!(rich.apply(&item.text, 0..end, FormatChange::Bold(true)));
        rich.add_annotation(&item.text, 0..end, AnnotationKind::Comment, "Margin note")
            .unwrap();
        let start = item.text.find("End.").unwrap();
        rich.add_annotation(
            &item.text,
            start..start + 3,
            AnnotationKind::Footnote,
            "Footnote",
        )
        .unwrap();
        item.rich_text = Some(rich);

        let dest =
            std::env::temp_dir().join(format!("scribbler-individual-{}.docx", Uuid::new_v4()));
        let read_part = |part: &str| {
            let output = Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&dest)
                .arg(part)
                .output()
                .unwrap();
            output
                .status
                .success()
                .then(|| String::from_utf8(output.stdout).unwrap())
        };
        export_docx(&item, false, &dest).unwrap();
        let xml = read_part("word/document.xml").unwrap();
        let document = Document::parse(&xml).unwrap();
        assert_eq!(
            document
                .descendants()
                .filter(|node| node.has_tag_name("p"))
                .count(),
            3
        );
        for name in ["b", "br", "commentReference", "footnoteReference"] {
            assert!(document.descendants().any(|node| node.has_tag_name(name)));
        }
        let text: String = document
            .descendants()
            .filter(|node| node.has_tag_name("t"))
            .filter_map(|node| node.text())
            .collect();
        assert_eq!(text, "Café <$projecttitle>Still here.End.");
        assert!(
            read_part("word/comments.xml")
                .unwrap()
                .contains("Margin note")
        );

        export_docx(&item, true, &dest).unwrap();
        assert!(read_part("word/comments.xml").is_none());
        assert!(
            read_part("word/footnotes.xml")
                .unwrap()
                .contains("Footnote")
        );
        fs::remove_file(dest).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn scrivener_note_links_import_exact_identities_and_unicode_ranges() {
        use crate::organization::ReferenceTarget;

        let temp = std::env::temp_dir().join(format!("scribbler-note-import-{}", Uuid::new_v4()));
        let source = temp.join("Fixture.scriv");
        let data = source.join("Files/Data");
        let a = "AB123456-1234-1234-1234-123456789012";
        let b = "AB123456-1234-1234-1234-123456789013";
        let c = "AB123456-1234-1234-1234-123456789014";
        let absent = "AB123456-1234-1234-1234-123456789015";
        let ids = [a, b, c].map(|id| Uuid::parse_str(id).unwrap());
        for id in [a, b] {
            fs::create_dir_all(data.join(id)).unwrap();
        }
        let manifest = format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{}" Type="DraftFolder"><Children>
<BinderItem UUID="{a}" Type="Text"><Title>A</Title></BinderItem>
<BinderItem UUID="{b}" Type="Text"><Title>Same Title</Title></BinderItem>
</Children></BinderItem>
<BinderItem UUID="{}" Type="ResearchFolder"><Children>
<BinderItem UUID="{c}" Type="Text"><Title>Same Title</Title></BinderItem>
</Children></BinderItem>
<BinderItem UUID="{}" Type="TrashFolder"/>
</Binder></ScrivenerProject>"#,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        );
        let manifest_path = source.join("Fixture.scrivx");
        fs::write(&manifest_path, &manifest).unwrap();
        let field = |destination: &str, label: &str| {
            format!(r#"{{\field{{\*\fldinst HYPERLINK "{destination}"}}{{\fldrslt {label}}}}}"#)
        };
        let local = |id: &str, label: &str| field(&format!("scrivlnk://{id}"), label);
        let http = "http://example.com/a%20b?q=1#anchor";
        let https = "https://example.com/x%2Fy?name=one%20two#z";
        let note = format!(
            r"{{\rtf1\ansi\uc1 Caf\u233? \u-10179?\u-8704?\par {} / {} / {} / {} / {} / {} / {} / {} / {} / {} / {} / {{\field{{\*\fldinst HYPERLINK}}{{\fldrslt Recovered}}}}.}}",
            local(a, r"\u233?\u-10179?\u-8704?e\u769?"),
            local(b, r"{\b Bold} and {\i Italic}"),
            local(c, "Outside"),
            field(http, "HTTP"),
            field(https, "HTTPS"),
            local(absent, "Missing"),
            local("invalid-identifier", "Invalid"),
            local(&b.to_ascii_lowercase(), "Wrong case"),
            field("https://", "Invalid web"),
            field("file:///tmp/somewhere", "File"),
            field("scrivcmt://comment", "Comment"),
        );
        let first_note = data.join(a).join("notes.rtf");
        let second_note = data.join(b).join("notes.rtf");
        let other_text = format!(r"{{\rtf1\ansi {}}}", local(a, "Self"),);
        fs::write(&first_note, &note).unwrap();
        fs::write(&second_note, &other_text).unwrap();

        let project = import_scrivener(&source).unwrap();
        let output = temp.join("Converted.scbr");
        project.write(&output).unwrap();
        let reopened = Project::read(&output).unwrap();
        let first = reopened.get(ids[0]).unwrap();
        let note_text = first.notes.as_deref().unwrap();
        assert_eq!(
            note_text,
            "Café 😀\né😀é / Bold and Italic / Outside / HTTP / HTTPS / Missing / Invalid / Wrong case / Invalid web / File / Comment / Recovered."
        );
        let targets = first
            .note_links()
            .iter()
            .map(|link| (&note_text[link.range.clone()], link.target.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            targets,
            [
                ("é😀é", ReferenceTarget::Item(ids[0])),
                ("Bold and Italic", ReferenceTarget::Item(ids[1])),
                ("Outside", ReferenceTarget::Item(ids[2])),
                ("HTTP", ReferenceTarget::External(http.into())),
                ("HTTPS", ReferenceTarget::External(https.into())),
            ]
        );
        let second = reopened.get(ids[1]).unwrap();
        assert_eq!(second.notes.as_deref(), Some("Self"));
        assert_eq!(second.note_links()[0].target, ReferenceTarget::Item(ids[0]));
        assert_eq!(fs::read_to_string(first_note).unwrap(), note);
        assert_eq!(fs::read_to_string(second_note).unwrap(), other_text);
        assert_eq!(fs::read_to_string(manifest_path).unwrap(), manifest);
        fs::remove_dir_all(temp).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn scrivener_body_links_preserve_unicode_formatting_and_include_identity() {
        use crate::compile::{CompileSection, CompileSectionRole, CompileSettings};

        let temp = std::env::temp_dir().join(format!("scribbler-body-import-{}", Uuid::new_v4()));
        let package = temp.join("Fixture.scriv");
        let data = package.join("Files/Data");
        let receiver = Uuid::new_v4();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let missing = Uuid::new_v4();
        let manifest = format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{}" Type="DraftFolder"><Children>
<BinderItem UUID="{receiver}" Type="Text"><Title>Receiver</Title></BinderItem>
<BinderItem UUID="{first}" Type="Text"><Title>Same Title</Title></BinderItem>
<BinderItem UUID="{second}" Type="Text"><Title>Same Title</Title></BinderItem>
</Children></BinderItem>
<BinderItem UUID="{}" Type="ResearchFolder"/>
<BinderItem UUID="{}" Type="TrashFolder"/>
</Binder></ScrivenerProject>"#,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4()
        );
        let web = "https://example.com/a%20b";
        let body = format!(
            r#"{{\rtf1\ansi\uc1 Caf\u233? \u-10179?\u-8704? {{\field{{\*\fldinst HYPERLINK "scrivlnk://{second}"}}{{\fldrslt {{\b <$inc}}lude>}}}} / {{\field{{\*\fldinst HYPERLINK "{web}"}}{{\fldrslt \u233?\u-10179?\u-8704?e\u769?}}}} / {{\field{{\*\fldinst HYPERLINK "scrivlnk://{missing}"}}{{\fldrslt {{\i Missing}}}}}}.}}"#
        );
        for (id, source) in [
            (receiver, body.as_bytes()),
            (first, br"{\rtf1\ansi FIRST}"),
            (second, br"{\rtf1\ansi SECOND}"),
        ] {
            let directory = data.join(id.to_string());
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("content.rtf"), source).unwrap();
        }
        fs::write(package.join("Fixture.scrivx"), manifest).unwrap();

        let project = import_scrivener(&package).unwrap();
        let output = temp.join("Converted.scbr");
        project.write(&output).unwrap();
        let reopened = Project::read(&output).unwrap();
        let item = reopened.get(receiver).unwrap();
        assert_eq!(item.text, "Café 😀 <$include> / é😀é / Missing.");
        let rich = item.rich_text.as_ref().unwrap();
        let links = rich
            .links()
            .iter()
            .map(|link| (&item.text[link.range.clone()], &link.target))
            .collect::<Vec<_>>();
        assert_eq!(
            links,
            [
                ("<$include>", &ReferenceTarget::Item(second)),
                ("é😀é", &ReferenceTarget::External(web.into())),
            ]
        );
        assert!(rich.format_at(item.text.find("<$include>").unwrap()).bold);
        assert!(rich.format_at(item.text.find("Missing").unwrap()).italic);

        let settings = CompileSettings::default();
        let compiled = settings
            .renderer(&reopened, "Fixture")
            .render_sections(&[CompileSection {
                item,
                role: CompileSectionRole::MainText,
            }]);
        assert!(compiled.iter().any(|text| text.contains("SECOND")));
        assert!(!compiled.iter().any(|text| text.contains("FIRST")));

        let content = data.join(receiver.to_string()).join("content.rtf");
        let standalone = import_file(&content).unwrap();
        assert_eq!(standalone.text, item.text);
        assert!(standalone.rich_text.unwrap().links().is_empty());
        assert_eq!(fs::read_to_string(content).unwrap(), body);
        fs::remove_dir_all(temp).unwrap();
    }

    fn fixture() -> (PathBuf, Uuid) {
        let root = std::env::temp_dir().join(format!("scribbler-import-{}.scriv", Uuid::new_v4()));
        let item_id = Uuid::new_v4();
        let folder = root.join("Files/Data").join(item_id.to_string());
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("content.rtf"),
            br"{\rtf1\ansi{\fonttbl{\f0 Times New Roman;}}\f0 {\b Alpha} beta.}",
        )
        .unwrap();
        fs::write(folder.join("synopsis.txt"), b"Synopsis").unwrap();
        fs::write(folder.join("content.png"), b"media fixture").unwrap();
        let xml = format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{}" Type="Text"><Title>Start Here</Title></BinderItem>
<BinderItem UUID="{}" Type="DraftFolder" Created="" Modified="  "><Title>Writing</Title><Children>
<BinderItem UUID="{item_id}" Type="Text" Created="2023-04-05 01:02:03 -0700" Modified="2023-07-08 04:05:06 -0600"><Title>Scene &amp; Context</Title>
<MetaData><IncludeInCompile>No</IncludeInCompile><LabelID>7</LabelID></MetaData></BinderItem>
</Children></BinderItem><BinderItem UUID="{}" Type="ResearchFolder"><Children>
<BinderItem UUID="{}" Type="Text"/>
</Children></BinderItem><BinderItem UUID="{}" Type="TrashFolder"/>
</Binder><LabelSettings><Labels><Label ID="7">Blue</Label></Labels></LabelSettings></ScrivenerProject>"#,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4()
        );
        fs::write(root.join("Fixture.scrivx"), xml).unwrap();
        (root, item_id)
    }

    #[cfg(target_os = "macos")]
    fn fixture_inline_pdf(piece_info: &str, markup: &str, stream_options: &str) -> Vec<u8> {
        use std::fmt::Write as _;

        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 36] /Resources << >> {piece_info} >>"
        );
        let stream = format!(
            "<< /Length {} {stream_options} >>\nstream\n{markup}\nendstream",
            markup.len()
        );
        for (index, object) in [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            &page,
            &stream,
        ]
        .into_iter()
        .enumerate()
        {
            offsets.push(pdf.len());
            writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 5\n0000000000 65535 f \n");
        for offset in offsets {
            writeln!(pdf, "{offset:010} 00000 n ").unwrap();
        }
        write!(
            pdf,
            "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .unwrap();
        pdf.into_bytes()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn imports_inline_pdf_anchors_and_recovers_after_bad_attachments() {
        use crate::rich_text::IMAGE_MARKER;
        use std::fmt::Write as _;

        let (root, id) = fixture();
        let piece_info = "/PieceInfo << /DesignScience << /Private << /MathML 4 0 R >> >> /EGO << /Private << /ID (Fixture) >> >> >>";
        let markup = "<math><mi>x</mi><mo>+</mo><mn>7</mn></math>";
        let plain = fixture_inline_pdf("", "", "");
        let typed = fixture_inline_pdf(piece_info, markup, "");
        let filtered = fixture_inline_pdf(piece_info, markup, "/Filter /FlateDecode");
        let unsafe_markup = fixture_inline_pdf(piece_info, "<math><script>x</script></math>", "");
        let mut body =
            String::from(r"{\rtf1\ansi Start{\*\scrivenerpdf {zz}}Middle{\pict\pngblip 00}Next");
        let sources = [&plain, &typed, &typed, &filtered, &unsafe_markup];
        for (source, trailing) in
            sources
                .into_iter()
                .zip(["Left", r"Right\par ", r"\par Tail", "Filtered", "End}"])
        {
            body.push_str(r"{\*\scrivenerpdf {{\*\pdffilename MathTypeEdEq-fixture}");
            for byte in source {
                write!(body, "{byte:02x}").unwrap();
            }
            body.push_str("}}");
            body.push_str(trailing);
        }
        let content = root
            .join("Files/Data")
            .join(id.to_string())
            .join("content.rtf");
        fs::write(&content, &body).unwrap();
        let imported = import_scrivener_with_warnings(&root.join("Fixture.scrivx")).unwrap();
        assert_eq!(imported.warnings.len(), 1);
        assert!(imported.warnings[0].contains("inline PDFs"));
        let native = root.join("Converted.scbr");
        imported.project.write_new(&native).unwrap();
        let reopened = Project::read(&native).unwrap();
        let item = reopened.get(id).unwrap();
        assert_eq!(
            item.text,
            format!(
                "StartMiddleNext{IMAGE_MARKER}Left{IMAGE_MARKER}Right\n{IMAGE_MARKER}\nTail{IMAGE_MARKER}Filtered{IMAGE_MARKER}End"
            )
        );
        let images = item.rich_text.as_ref().unwrap().images();
        assert_eq!(images.len(), sources.len());
        assert_eq!(
            images.iter().map(|image| image.anchor).collect::<Vec<_>>(),
            item.text
                .match_indices(IMAGE_MARKER)
                .map(|(offset, _)| offset)
                .collect::<Vec<_>>()
        );
        for (image, source) in images.iter().zip(sources) {
            assert_eq!(&image.read_bytes().unwrap(), source);
            assert!(image.read_display_bytes().unwrap().starts_with(b"\x89PNG"));
        }
        assert!(images[0].equation.is_none());
        for (image, display) in images[1..=2].iter().zip([false, true]) {
            let equation = image.equation.as_ref().unwrap();
            assert_eq!(equation.mathml.as_deref(), Some(markup));
            assert_eq!(equation.display, display);
            assert!(!equation.has_editable_source());
        }
        assert_ne!(images[1].id, images[2].id);
        for image in &images[3..] {
            assert!(image.equation.as_ref().unwrap().mathml.is_none());
        }
        assert_eq!(fs::read_to_string(content).unwrap(), body);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn import_export_a04_preserves_an_inline_manuscript_png() {
        use crate::{
            compile::{CompileFormat, CompileSection, CompileSectionRole, CompileSettings},
            rich_text::{IMAGE_MARKER, ImageSource, RichText},
        };
        use std::{fmt::Write as _, io::Cursor};

        let (root, id) = fixture();
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(2, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut rtf = String::from(
            r"{\rtf1\ansi{\fonttbl{\f0 Helvetica;}}\f0\fs22 {\b Before}{\pict\pngblip\picw2\pich1 ",
        );
        for byte in png.get_ref() {
            write!(rtf, "{byte:02x}").unwrap();
        }
        rtf.push_str(r"}{\i After}}");
        fs::write(
            root.join("Files/Data")
                .join(id.to_string())
                .join("content.rtf"),
            rtf,
        )
        .unwrap();

        let assert_image = |text: &str, rich: &RichText| {
            assert_eq!(text, format!("Before{IMAGE_MARKER}After"));
            assert!(rich.format_at(0).bold);
            assert!(
                rich.format_at("Before".len() + IMAGE_MARKER.len_utf8())
                    .italic
            );
            let [image] = rich.images() else {
                panic!("Expected one inline image")
            };
            assert_eq!(image.anchor, "Before".len());
            let ImageSource::Embedded(data) = &image.source else {
                panic!("Expected embedded PNG")
            };
            assert_eq!(&STANDARD.decode(data.as_bytes()).unwrap(), png.get_ref());
            image.id
        };

        let project = import_scrivener(&root).unwrap();
        let original = project.get(id).unwrap();
        let image_id = assert_image(&original.text, original.rich_text.as_ref().unwrap());
        let native = root.join("Converted.scbr");
        project.write(&native).unwrap();
        let reopened = Project::read(&native).unwrap();
        let item = reopened.get(id).unwrap();
        assert_eq!(
            assert_image(&item.text, item.rich_text.as_ref().unwrap()),
            image_id
        );

        let mut settings = CompileSettings::default();
        settings.format = CompileFormat::Rtf;
        let compiled = root.join("Compiled.rtf");
        settings
            .export_rtf_with_author_defaults(
                &reopened,
                std::iter::once(CompileSection {
                    item,
                    role: CompileSectionRole::MainText,
                }),
                "Fixture",
                None,
                &compiled,
            )
            .unwrap();
        let (text, rich) = decode_sync_rtf(&fs::read(compiled).unwrap(), None, false).unwrap();
        assert_image(&text, &rich.unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn import_export_a01_writes_selected_text_in_supported_encodings() {
        let path = std::env::temp_dir().join(format!("scribbler-export-{}.txt", Uuid::new_v4()));
        let mut item = Item::new("Selected", Kind::Text);
        item.text = "Café <$title>\nEnd.".into();
        export_text(&item, TextEncoding::Utf8, &path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), item.text.as_bytes());
        export_text(&item, TextEncoding::Latin1, &path).unwrap();
        let data = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(data, b"Caf\xe9 <$title>\nEnd.");
    }

    #[test]
    fn import_export_a02_reports_unrepresentable_text_without_replacing_output() {
        let path = std::env::temp_dir().join(format!("scribbler-export-{}.txt", Uuid::new_v4()));
        fs::write(&path, "existing").unwrap();
        let mut item = Item::new("Selected", Kind::Text);
        item.text = "Cannot fit 🌊.".into();
        let error = export_text(&item, TextEncoding::Latin1, &path).unwrap_err();
        let previous = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("U+1F30A"));
        assert_eq!(previous, b"existing");
    }

    #[test]
    fn imports_rtf_emphasis_and_colors_after_non_bmp_character() {
        let directory = std::env::temp_dir().join(format!("scribbler-rtf-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let file = directory.join("Emphasis.rtf");
        let source = br"{\rtf1\ansi\uc1{\fonttbl{\f0 Times New Roman;}}{\colortbl;\red255\green0\blue0;\red255\green255\blue0;}\f0 \u-10179?\u-8704? {\b\i\ul\strike\cf1\cb2 Word} plain}";
        fs::write(&file, source).unwrap();
        let item = import_file(&file).unwrap();
        let created_at = fs::metadata(&file).unwrap().created().ok().map(|created| {
            ItemTimestamp::UnixSeconds(created.duration_since(UNIX_EPOCH).unwrap().as_secs())
        });
        assert_eq!(item.created_at, created_at);
        assert_eq!(item.text, "😀 Word plain");
        let rich = item.rich_text.as_ref().expect("preserved RTF formatting");
        let format = rich.format_at("😀 ".len());
        assert!(format.bold && format.italic && format.underline && format.strikethrough);
        let red = format.foreground.expect("foreground");
        let yellow = format.highlight.expect("highlight");
        // AppKit converts RTF's calibrated RGB to sRGB.
        assert!(red.red > 235 && red.green < 50 && red.blue < 50 && red.alpha == 255);
        assert!(yellow.red > 235 && yellow.green > 235 && yellow.blue < 65 && yellow.alpha == 255);
        assert!(!rich.format_at("😀 Word ".len()).bold);
        assert_eq!(
            STANDARD.decode(&item.attachments[0].data_base64).unwrap(),
            source
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reads_project_and_round_trips_copy_without_changing_source() {
        let (root, id) = fixture();
        let manifest = root.join("Fixture.scrivx");
        let original = fs::read(&manifest).unwrap();
        let project = import_scrivener(&root).unwrap();
        assert_eq!(project.items[0].title, "Start Here");
        assert_eq!(project.items[0].created_at, None);
        assert_eq!(project.items[0].modified_at, None);
        assert_eq!(project.items[1].created_at, None);
        assert_eq!(project.items[1].modified_at, None);
        let research = &project.items[2];
        assert_eq!(research.title, "Untitled");
        assert_eq!(research.children[0].title, "");
        assert_eq!(research.children[0].text, "");
        let item = project.get(id).unwrap();
        assert_eq!(item.title, "Scene & Context");
        assert_eq!(
            item.created_at,
            Some(ItemTimestamp::Imported("2023-04-05 01:02:03 -0700".into()))
        );
        assert_eq!(
            item.modified_at,
            Some(ItemTimestamp::Imported("2023-07-08 04:05:06 -0600".into()))
        );
        assert_eq!(item.text, "Alpha beta.");
        let rich = item
            .rich_text
            .as_ref()
            .expect("preserved package formatting");
        assert!(rich.format_at(0).bold);
        assert!(!rich.format_at("Alpha ".len()).bold);
        assert_eq!(item.synopsis.as_deref(), Some("Synopsis"));
        assert_eq!(item.label.as_deref(), Some("Blue"));
        assert!(!item.included);
        assert_eq!(item.attachments.len(), 2);
        let converted = root.join("converted.scbr");
        project.write(&converted).unwrap();
        assert_eq!(Project::read(&converted).unwrap(), project);
        assert_eq!(import_scrivener(&manifest).unwrap().items, project.items);
        assert_eq!(fs::read(manifest).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ssfi_t01_imports_document_modes_and_preserves_source_and_rtf_geometry() {
        use sha2::{Digest, Sha256};

        let directory =
            std::env::temp_dir().join(format!("scribbler-script-import-{}", Uuid::new_v4()));
        let root = directory.join("Fixture.scriv");
        let data = root.join("Files/Data");
        let [
            draft,
            research,
            trash,
            script,
            prose,
            unset,
            padded,
            lowercase,
            pdf,
        ] = std::array::from_fn::<_, 9, _>(|_| Uuid::new_v4());
        for id in [script, prose, unset, padded, lowercase, pdf] {
            fs::create_dir_all(data.join(id.to_string())).unwrap();
        }
        let manifest = root.join("Fixture.scrivx");
        fs::write(&manifest, format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{draft}" Type="DraftFolder"><Children>
<BinderItem UUID="{script}" Type="Text"><Title>Script</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
<BinderItem UUID="{prose}" Type="Text"><Title>Prose</Title><TextSettings><TextMode>Normal</TextMode></TextSettings></BinderItem>
<BinderItem UUID="{unset}" Type="Text"><Title>Unset</Title><MetaData><TextSettings><TextMode>Script</TextMode></TextSettings></MetaData></BinderItem>
<BinderItem UUID="{padded}" Type="Text"><Title>Padded</Title><TextSettings><TextMode> Script </TextMode></TextSettings></BinderItem>
<BinderItem UUID="{lowercase}" Type="Text"><Title>Lowercase</Title><TextSettings><TextMode>script</TextMode></TextSettings></BinderItem>
</Children></BinderItem>
<BinderItem UUID="{research}" Type="ResearchFolder"><Children>
<BinderItem UUID="{pdf}" Type="PDF"><Title>Research PDF</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
</Children></BinderItem>
<BinderItem UUID="{trash}" Type="TrashFolder"/>
</Binder></ScrivenerProject>"#,
        )).unwrap();
        let body = br"{\rtf1\ansi\deff0{\fonttbl{\f0 Times New Roman;}}\pard\li360\fi120\sb240\sa60 \b Opening\b0  line.\par
\pard\li720\fi-120\sb120\sa180 Second paragraph.}";
        let mut source = vec![manifest.clone()];
        for id in [script, prose, unset, padded, lowercase] {
            let path = data.join(id.to_string()).join("content.rtf");
            fs::write(&path, body).unwrap();
            source.push(path);
        }
        let pdf_path = data.join(pdf.to_string()).join("content.pdf");
        crate::print::write_pdf(&["Research note"], &pdf_path).unwrap();
        source.push(pdf_path.clone());
        let hashes = || {
            source
                .iter()
                .map(|path| Sha256::digest(fs::read(path).unwrap()))
                .collect::<Vec<_>>()
        };
        let initial_hashes = hashes();

        let check = |project: &Project| {
            assert!(project.script_format.is_none());
            assert!(
                crate::scriptwriting::ScriptFormat::default()
                    .ordered_elements()
                    .contains(&crate::scriptwriting::Element::Shot)
            );
            let imported = project.get(script).unwrap();
            let prose = project.get(prose).unwrap();
            let unset = project.get(unset).unwrap();
            assert!(imported.script_mode());
            assert!(prose.script.is_none());
            assert!(unset.script.is_none());
            assert_eq!(
                imported.text,
                "Opening line.
Second paragraph."
            );
            assert_eq!(imported.text, prose.text);
            assert_eq!(imported.rich_text, prose.rich_text);
            let rich = imported.rich_text.as_ref().unwrap();
            assert!(rich.format_at(0).bold);
            let first = rich.paragraph_style_at(0).unwrap();
            let second = rich
                .paragraph_style_at(
                    "Opening line.
"
                    .len(),
                )
                .unwrap();
            assert_eq!(
                (
                    first.left_inset_twips,
                    first.first_line_offset_twips,
                    first.space_before_twips,
                    first.space_after_twips
                ),
                (360, 120, 240, 60)
            );
            assert_eq!(
                (
                    second.left_inset_twips,
                    second.first_line_offset_twips,
                    second.space_before_twips,
                    second.space_after_twips
                ),
                (720, -120, 120, 180)
            );
            let media = project.get(pdf).unwrap();
            assert!(media.script.is_none());
            assert!(media.text.is_empty());
            assert_eq!(media.attachments.len(), 1);
            assert_eq!(media.attachments[0].name, "content.pdf");
            assert_eq!(
                STANDARD.decode(&media.attachments[0].data_base64).unwrap(),
                fs::read(&pdf_path).unwrap()
            );
        };

        for (input, output) in [
            (&root, directory.join("Package.scbr")),
            (&manifest, directory.join("Manifest.scbr")),
        ] {
            let project = import_scrivener(input).unwrap();
            check(&project);
            project.write_new(&output).unwrap();
            let reopened = Project::read(&output).unwrap();
            check(&reopened);
            assert_eq!(reopened.items, project.items);
            assert_eq!(hashes(), initial_hashes);
        }
        assert_eq!(
            Project::read(directory.join("Package.scbr"))
                .unwrap()
                .items,
            Project::read(directory.join("Manifest.scbr"))
                .unwrap()
                .items,
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_payload() {
        let (root, id) = fixture();
        let folder = root.join("Files/Data").join(id.to_string());
        fs::remove_dir_all(&folder).unwrap();
        std::os::unix::fs::symlink(&root, &folder).unwrap();
        let error = import_scrivener(&root).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("symbolic link"));
        fs::remove_dir_all(root).unwrap();
    }
}
