use std::{io, io::Read, ops::Range, path::Path};

use roxmltree::{Document, Node};

use crate::{
    project::{Item, Kind},
    rich_text::{
        AnnotationKind, CharacterFormat, FormatSpan, RevisionLevel, RevisionSettings, RichText,
        TextColor,
    },
    scriptwriting::{Element, ScriptDocument},
};

use super::{child, file_stem, invalid, plain_text};

#[derive(Clone, Copy)]
pub enum FinalDraftImport {
    Single,
    Split { additional: Option<Element> },
}

pub fn import_final_draft(
    path: &Path,
    mode: FinalDraftImport,
    revisions: RevisionSettings,
) -> io::Result<Vec<Item>> {
    let mut file = std::fs::File::open(path)?;
    let created_at = super::creation_timestamp(&file);
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    let mut items = parse(&data, &file_stem(path), mode, revisions)?;
    for item in &mut items {
        item.created_at = created_at.clone();
    }
    Ok(items)
}

pub(crate) fn decode_sync_fdx(bytes: &[u8]) -> io::Result<Item> {
    let items = parse(
        bytes,
        "",
        FinalDraftImport::Single,
        RevisionSettings::default(),
    )?;
    items
        .into_iter()
        .next()
        .ok_or_else(|| invalid("The script has no content."))
}

pub(super) fn parse(
    data: &[u8],
    name: &str,
    mode: FinalDraftImport,
    revisions: RevisionSettings,
) -> io::Result<Vec<Item>> {
    let xml = plain_text(data)?;
    let document =
        Document::parse(&xml).map_err(|err| invalid(format!("Invalid Final Draft XML. {err}")))?;
    let root = document.root_element();
    if !root.has_tag_name("FinalDraft")
        || root
            .attribute("DocumentType")
            .is_some_and(|kind| kind != "Script")
    {
        return Err(invalid("Expected a Final Draft script."));
    }
    let content = child(root, "Content").ok_or_else(|| invalid("The script has no content."))?;
    let paragraphs: Vec<_> = content
        .children()
        .filter_map(|paragraph| {
            if !paragraph.has_tag_name("Paragraph") {
                return None;
            }
            let kind = match paragraph.attribute("Type")? {
                "General" if paragraph.attribute("Alignment") == Some("Center") => {
                    Element::GeneralTextCentered
                }
                "General" => Element::GeneralText,
                "Shot" => Element::Shot,
                "Scene Heading" => Element::Scene,
                "Action" => Element::Action,
                "Character" => Element::Character,
                "Dialogue" => Element::Dialogue,
                "Parenthetical" => Element::Parenthetical,
                "Transition" => Element::Transition,
                _ => return None,
            };
            Some((paragraph, kind))
        })
        .collect();
    if !paragraphs.iter().any(|(paragraph, _)| {
        runs(*paragraph).any(|run| run_text(run).chars().any(|ch| !ch.is_whitespace()))
    }) {
        return Err(invalid("The script has no usable screenplay text."));
    }

    if let FinalDraftImport::Split { additional } = mode {
        let mut items = Vec::new();
        let mut start = 0;
        for (index, &(_, kind)) in paragraphs.iter().enumerate().skip(1) {
            if kind == Element::Scene || Some(kind) == additional {
                items.push(section(&paragraphs[start..index], name, true, revisions));
                start = index;
            }
        }
        items.push(section(&paragraphs[start..], name, true, revisions));
        Ok(items)
    } else {
        Ok(vec![section(&paragraphs, name, false, revisions)])
    }
}

fn runs<'a, 'input>(paragraph: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    paragraph
        .children()
        .filter(|node| node.has_tag_name("Text"))
}

fn run_text(run: Node<'_, '_>) -> String {
    run.children()
        .filter(Node::is_text)
        .filter_map(|node| node.text())
        .collect()
}

fn text_content(node: Node<'_, '_>) -> String {
    let paragraphs = node
        .descendants()
        .filter(|node| node.has_tag_name("Paragraph"))
        .map(|paragraph| runs(paragraph).map(run_text).collect::<String>())
        .collect::<Vec<_>>();
    if paragraphs.is_empty() {
        node.descendants()
            .filter(Node::is_text)
            .filter_map(|node| node.text())
            .collect::<String>()
            .trim()
            .to_owned()
    } else {
        paragraphs.join("\n")
    }
}

fn metadata(paragraph: Node<'_, '_>, key: &str, alternate: &str) -> Option<String> {
    let properties = child(paragraph, "SceneProperties");
    properties
        .and_then(|node| node.attribute(key).or_else(|| node.attribute(alternate)))
        .or_else(|| {
            paragraph
                .attribute(key)
                .or_else(|| paragraph.attribute(alternate))
        })
        .map(str::to_owned)
        .or_else(|| {
            [properties, Some(paragraph)]
                .into_iter()
                .flatten()
                .find_map(|node| {
                    child(node, key)
                        .or_else(|| child(node, alternate))
                        .map(text_content)
                })
        })
        .filter(|text| !text.trim().is_empty())
}

fn section(
    paragraphs: &[(Node<'_, '_>, Element)],
    name: &str,
    split: bool,
    revisions: RevisionSettings,
) -> Item {
    let mut item = Item::new(name, Kind::Text);
    let mut spans = Vec::new();
    let mut notes = Vec::new();
    let mut kinds = Vec::new();
    for (index, &(paragraph, kind)) in paragraphs.iter().enumerate() {
        if index != 0 {
            item.text.push('\n');
        }
        kinds.push(kind);
        let start = item.text.len();
        for run in runs(paragraph) {
            let offset = item.text.len();
            let value = run_text(run);
            kinds.extend(value.bytes().filter(|&byte| byte == b'\n').map(|_| kind));
            item.text.push_str(&value);
            let format = run_format(run, revisions);
            if format != CharacterFormat::default() && offset < item.text.len() {
                spans.push(FormatSpan {
                    range: offset..item.text.len(),
                    format,
                });
            }
        }
        let paragraph_body = &item.text[start..];
        if split && index == 0 {
            if kind == Element::Scene {
                item.synopsis = metadata(paragraph, "Summary", "Synopsis");
            }
            item.title = metadata(paragraph, "Title", "SceneTitle")
                .or_else(|| {
                    (!paragraph_body.trim().is_empty()).then(|| paragraph_body.trim().to_owned())
                })
                .unwrap_or_else(|| name.to_owned());
        }
        if !paragraph_body.is_empty() {
            for note in paragraph
                .descendants()
                .filter(|node| node.has_tag_name("ScriptNote"))
            {
                let body = text_content(note);
                let range = note
                    .attribute("Range")
                    .and_then(|range| note_range(paragraph_body, range))
                    .unwrap_or(0..paragraph_body.len());
                notes.push((start + range.start..start + range.end, body));
            }
        }
    }
    item.script = Some(ScriptDocument::from_elements(kinds));
    if !spans.is_empty() || !notes.is_empty() {
        let mut rich = RichText::from_spans(&item.text, spans);
        for (range, body) in notes {
            rich.add_annotation(&item.text, range, AnnotationKind::Comment, body);
        }
        item.rich_text = Some(rich);
    }
    item
}

fn note_range(text: &str, value: &str) -> Option<Range<usize>> {
    let (from, to) = value.split_once(',')?;
    let offset = |target: usize| {
        let mut units = 0;
        for (byte, character) in text.char_indices() {
            if units == target {
                return Some(byte);
            }
            units += character.len_utf16();
        }
        (units == target).then_some(text.len())
    };
    let start = offset(from.parse().ok()?)?;
    let end = offset(to.parse().ok()?)?;
    (start < end).then_some(start..end)
}

fn run_format(run: Node<'_, '_>, revisions: RevisionSettings) -> CharacterFormat {
    let mut format = CharacterFormat {
        foreground: run.attribute("Color").and_then(color),
        highlight: run
            .attribute("Background")
            .or_else(|| run.attribute("Highlight"))
            .and_then(color),
        ..CharacterFormat::default()
    };
    if run
        .attribute("RevisionID")
        .and_then(|id| id.parse::<u32>().ok())
        .is_some_and(|id| id > 0)
    {
        format.foreground = Some(revisions.color(RevisionLevel::First));
    }
    for style in run.attribute("Style").unwrap_or_default().split('+') {
        match style {
            "Bold" => format.bold = true,
            "Italic" => format.italic = true,
            "Underline" => format.underline = true,
            "Strikeout" => format.strikethrough = true,
            _ => {}
        }
    }
    format
}

fn color(value: &str) -> Option<TextColor> {
    let value = value.strip_prefix('#')?;
    if !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let width = match value.len() {
        6 => 2,
        12 => 4,
        _ => return None,
    };
    let channel = |index: usize| {
        let start = index * width;
        u8::from_str_radix(&value[start..start + 2], 16).ok()
    };
    Some(TextColor::rgb(channel(0)?, channel(1)?, channel(2)?))
}

#[derive(Clone, Copy)]
pub struct FinalDraftExportOptions {
    pub include_subdocuments: bool,
    pub recreate_hierarchy: bool,
}

impl Default for FinalDraftExportOptions {
    fn default() -> Self {
        Self {
            include_subdocuments: true,
            recreate_hierarchy: false,
        }
    }
}

pub struct FinalDraftExportPlan<'a> {
    nodes: Vec<ExportNode<'a>>,
    options: FinalDraftExportOptions,
}

struct ExportNode<'a> {
    item: &'a Item,
    export: bool,
    children: Vec<ExportNode<'a>>,
}

impl<'a> FinalDraftExportPlan<'a> {
    pub fn new(
        project: &'a crate::project::Project,
        selection: &[uuid::Uuid],
        options: FinalDraftExportOptions,
    ) -> io::Result<Self> {
        let selected = selection.iter().copied().collect();
        let nodes: Vec<_> = project
            .items
            .iter()
            .filter_map(|item| {
                ExportNode::new(item, &selected, false, options.include_subdocuments)
            })
            .collect();
        if nodes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select at least one scripting document.",
            ));
        }
        Ok(Self { nodes, options })
    }

    pub fn write(&self, destination: &Path, revisions: RevisionSettings) -> io::Result<()> {
        super::export_directory::publish(destination, |staging| {
            self.write_level(&self.nodes, staging, &mut Default::default(), revisions)
        })
    }

    fn write_level(
        &self,
        nodes: &[ExportNode<'_>],
        directory: &Path,
        names: &mut std::collections::HashSet<String>,
        revisions: RevisionSettings,
    ) -> io::Result<()> {
        use super::export_directory::{available_path, safe_name, with_suffix};

        for node in nodes {
            let name = safe_name(&node.item.title);
            if node.export {
                let file = available_path(directory, &with_suffix(&name, "fdx"), names, true)?;
                crate::compile::final_draft::export_individual(node.item, revisions, &file)?;
            }
            if node.children.is_empty() {
                continue;
            }
            match (self.options.recreate_hierarchy, node.item.kind) {
                (true, Kind::Text | Kind::Folder) => {
                    let folder = available_path(directory, &name, names, false)?;
                    std::fs::create_dir(&folder)?;
                    self.write_level(&node.children, &folder, &mut Default::default(), revisions)?;
                }
                _ => self.write_level(&node.children, directory, names, revisions)?,
            }
        }
        Ok(())
    }
}

impl<'a> ExportNode<'a> {
    fn new(
        item: &'a Item,
        selected: &std::collections::HashSet<uuid::Uuid>,
        inherited: bool,
        include_subdocuments: bool,
    ) -> Option<Self> {
        let in_scope = inherited || selected.contains(&item.id);
        let export =
            in_scope && item.kind == Kind::Text && !item.binder_separator && item.script_mode();
        let children: Vec<_> = item
            .children
            .iter()
            .filter_map(|child| {
                Self::new(
                    child,
                    selected,
                    in_scope && include_subdocuments,
                    include_subdocuments,
                )
            })
            .collect();
        (export || !children.is_empty()).then_some(Self {
            item,
            export,
            children,
        })
    }
}
