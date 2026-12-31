use super::{Node, Path, Project, child, member_exists, open_regular, parse_manifest};
use crate::compile::{CompileFormat, CompileSettings, LegacyCompileArchive};
use std::io::{self, Read};

const MAX_COMPILE_XML_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn import(root: &Path, tree: Node<'_, '_>, project: &mut Project) {
    let archive = match tree.attribute("Version") {
        Some("1.5") => "Settings/compile.plist",
        Some("2.0") => "Settings/LegacyCompile/2/compile.plist",
        _ => return,
    };
    let path = root.join(archive);
    project.legacy_compile_archive = match member_exists(root, &path).and_then(|exists| {
        exists
            .then(|| LegacyCompileArchive::read(&path))
            .transpose()
    }) {
        Ok(archive) => archive,
        Err(error) => Some(LegacyCompileArchive::Unavailable(format!(
            "Could not read Last Settings Used. {error}"
        ))),
    };

    if let Ok(Some(settings)) = current_settings(root) {
        project.compile_settings = Some(settings);
    }
}

fn current_settings(root: &Path) -> io::Result<Option<CompileSettings>> {
    let path = root.join("Settings/compile.xml");
    if !member_exists(root, &path)? || !path.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    open_regular(&path)?
        .take(MAX_COMPILE_XML_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_COMPILE_XML_BYTES {
        return Ok(None);
    }
    let document = parse_manifest(&bytes)?;
    let tree = document.root_element();
    if !tree.has_tag_name("CompileSettings")
        || !matches!(tree.attribute("Version"), None | Some("1.0"))
    {
        return Ok(None);
    }
    let output = child(tree, "CurrentFileType")
        .and_then(|value| value.text())
        .map(str::trim);
    let links = child(tree, "ProjectSettings")
        .and_then(|settings| child(settings, "Options"))
        .and_then(|options| child(options, "Links"));
    let references = links.and_then(|links| xml_flag(links, "InsertBackLinks"));
    let identifiers_only = links.and_then(|links| xml_flag(links, "PlainTextBackLinks"));
    if output == Some("txt") || references.is_some() || identifiers_only.is_some() {
        let mut settings = CompileSettings::default();
        if output == Some("txt") {
            settings.switch_output(CompileFormat::PlainText);
        }
        settings.plain_text_section_references = references.unwrap_or_default();
        settings.plain_text_identifiers_only = identifiers_only.unwrap_or_default();
        return Ok(Some(settings));
    }
    Ok(None)
}

fn xml_flag(node: Node<'_, '_>, name: &str) -> Option<bool> {
    match child(node, name)?.text()?.trim() {
        "Yes" => Some(true),
        "No" => Some(false),
        _ => None,
    }
}
