use std::{collections::BTreeMap, fmt::Write, io, path::Path};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    print::MANUSCRIPT_PAGE_BREAK,
    project::{Kind, Project},
    project_search::ancestor_path,
    scriptwriting::{Element, dual_dialogue_cues},
};

use super::{CompileRenderer, CompileSection, RenderedSection, SectionLayout};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct FountainMetadataRow {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct FountainSettings {
    pub include_titles: bool,
    pub use_binder_depth: bool,
    pub include_synopses: bool,
    pub include_footnotes: bool,
    pub include_comments: bool,
    pub remove_struck_text: bool,
    pub metadata: Vec<FountainMetadataRow>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) section_type_layouts: BTreeMap<Uuid, SectionLayout>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) item_layouts: BTreeMap<Uuid, SectionLayout>,
}

impl Default for FountainSettings {
    fn default() -> Self {
        Self {
            include_titles: false,
            use_binder_depth: false,
            include_synopses: false,
            include_footnotes: false,
            include_comments: false,
            remove_struck_text: false,
            metadata: [("Title", "<$projecttitle>"), ("Author", "<$author>")]
                .map(|(key, value)| FountainMetadataRow {
                    key: key.into(),
                    value: value.into(),
                })
                .into(),
            item_layouts: BTreeMap::new(),
            section_type_layouts: BTreeMap::new(),
        }
    }
}

impl FountainSettings {
    pub(super) fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn metadata_block(&self) -> String {
        let mut block = String::new();
        for row in &self.metadata {
            write_metadata_row(&mut block, &row.key, &row.value);
        }
        block
    }

    pub fn set_metadata_block(&mut self, block: &str) -> Result<(), String> {
        let mut rows: Vec<FountainMetadataRow> = Vec::new();
        let mut continuation = false;
        for (index, line) in block.lines().enumerate() {
            if line.is_empty() {
                continue;
            }
            if let Some(value) = line.strip_prefix("   ").or_else(|| line.strip_prefix('\t')) {
                let row = rows
                    .last_mut()
                    .ok_or_else(|| format!("Expected a metadata key before line {}.", index + 1))?;
                if continuation || !row.value.is_empty() {
                    row.value.push('\n');
                }
                row.value.push_str(value.trim());
                continuation = true;
                continue;
            }
            let (key, value) = line
                .split_once(':')
                .filter(|(key, _)| !key.trim().is_empty())
                .ok_or_else(|| format!("Expected a metadata key on line {}.", index + 1))?;
            continuation = false;
            rows.push(FountainMetadataRow {
                key: key.trim().into(),
                value: value.trim().into(),
            });
        }
        self.metadata = rows;
        Ok(())
    }
}

fn write_metadata_row(block: &mut String, key: &str, value: &str) {
    let key = key.trim();
    if key.is_empty() || key.contains([':', '\r', '\n']) {
        return;
    }
    let value = value.replace("\r\n", "\n").replace('\r', "\n");
    if value.contains('\n') {
        writeln!(block, "{key}:").unwrap();
        for line in value.split('\n') {
            writeln!(block, "   {}", line.trim()).unwrap();
        }
    } else if value.trim().is_empty() {
        writeln!(block, "{key}:").unwrap();
    } else {
        writeln!(block, "{key}: {}", value.trim()).unwrap();
    }
}

impl CompileRenderer<'_> {
    pub fn export_fountain(
        &mut self,
        sections: &[CompileSection<'_>],
        destination: &Path,
    ) -> io::Result<()> {
        let notes = self.named_footnotes(sections);
        self.prepare_text_sections(sections, &notes);
        let settings = &self.settings.fountain;
        let mut output = String::new();
        // Use project-level values for the title page, independently of the first compiled item.
        let metadata_context = self
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft);
        for row in &settings.metadata {
            let value = metadata_context
                .map(|item| self.render(item, &row.value))
                .unwrap_or_else(|| (&row.value as &str).into());
            write_metadata_row(&mut output, &row.key, &value);
        }
        let mut body: Vec<String> = Vec::new();
        for section in sections {
            let item = section.item;
            let layout = self.settings.layout(self.project, item);
            let mut marks = Vec::new();
            if settings.include_titles {
                let hashes = if settings.use_binder_depth {
                    binder_depth(self.project, item.id)
                } else {
                    1
                };
                let title = self.render(item, &item.title);
                let title = title.lines().map(str::trim).collect::<Vec<_>>().join(" ");
                marks.push(format!("{} {title}", "#".repeat(hashes)));
            }
            if settings.include_synopses
                && let Some(synopsis) = &item.synopsis
            {
                marks.extend(
                    self.render(item, synopsis)
                        .lines()
                        .map(|line| format!("= {}", line.trim())),
                );
            }
            let opening = body.is_empty()
                || layout.break_before()
                || body
                    .iter()
                    .rev()
                    .find(|line| !line.is_empty())
                    .is_some_and(|line| line == "===");
            let rendered = self.render_parts(item, layout, &notes, Some(opening));
            if layout.break_before() {
                page_break(&mut body);
            }
            let preceded_by_text = body.last().is_some_and(|line| !line.is_empty());
            body.extend(screenplay_section(
                &rendered,
                settings,
                marks,
                preceded_by_text,
            ));
            if layout.break_after() {
                page_break(&mut body);
            }
        }
        let body = body.join("\n");
        let body = body.trim_end_matches('\n');
        if !body.is_empty() {
            if !output.is_empty() {
                output.push('\n');
            }
            output.push_str(body);
            output.push('\n');
        }
        crate::writing::write_output(output.as_bytes(), destination)
    }
}

fn binder_depth(project: &Project, item: Uuid) -> usize {
    let path = ancestor_path(project, item).unwrap_or_default();
    let root_is_draft = path
        .first()
        .and_then(|id| project.get(*id))
        .is_some_and(|item| item.kind == Kind::Draft);
    1 + path.len() - usize::from(root_is_draft)
}

fn page_break(body: &mut Vec<String>) {
    if let [.., marker, blank] = body.as_slice()
        && marker == "==="
        && blank.is_empty()
    {
        return;
    }
    if body.last().is_some_and(|line| !line.is_empty()) {
        body.push(String::new());
    }
    body.extend(["===".into(), String::new()]);
}

fn screenplay_section(
    section: &RenderedSection<'_>,
    settings: &FountainSettings,
    marks: Vec<String>,
    preceded_by_text: bool,
) -> Vec<String> {
    let text = section.text.as_deref().unwrap_or_default();
    let mut paragraphs: Vec<String> = Vec::new();
    let mut offset = 0;
    let mut previous = None;
    let mut first_scene = None;
    let mut last_nonempty_was_transition = false;
    let mut markers = dual_dialogue_cues(
        text,
        section.script_paragraphs.iter().copied(),
        &section.preserved,
    )
    .into_iter()
    .peekable();
    let mut roles = section.script_paragraphs.iter().peekable();
    let mut formats = section.formats.iter().peekable();
    let mut notes = section.annotations.iter().peekable();
    for line in text.split('\n') {
        let start = offset;
        let end = start + line.len();
        offset = end + 1;
        let mut role = None;
        while let Some(&(point, element)) = roles.next_if(|(point, _)| *point <= start) {
            if point == start {
                role = Some(element);
            }
        }
        let dual = markers.next_if_eq(&start).is_some();
        let mut cursor = start;
        let mut paragraph = String::new();
        let mut line_notes = Vec::new();
        while let Some(note) = notes.next_if(|note| note.end <= end) {
            line_notes.push(note);
        }
        let mut line_notes = line_notes.into_iter().peekable();
        while cursor < end {
            while formats.peek().is_some_and(|span| span.range.end <= cursor) {
                formats.next();
            }
            let span = formats.peek().filter(|span| span.range.start < end);
            let (boundary, struck) = match span {
                Some(span) if span.range.start <= cursor => {
                    (end.min(span.range.end), span.format.strikethrough)
                }
                Some(span) => (span.range.start, false),
                None => (end, false),
            };
            let next = line_notes
                .peek()
                .map_or(boundary, |note| boundary.min(note.end.max(cursor)));
            if let Some(fragment) = text.get(cursor..next) {
                if !struck {
                    paragraph.push_str(fragment);
                } else if !settings.remove_struck_text && !fragment.is_empty() {
                    write!(paragraph, "/* {} */", fragment.replace("*/", "* /")).unwrap();
                }
            }
            cursor = next;
            if let Some(note) = line_notes.next_if(|note| note.end <= cursor) {
                append_note(&mut paragraph, note.body);
            }
        }
        for note in line_notes {
            append_note(&mut paragraph, note.body);
        }
        if paragraph.trim() == MANUSCRIPT_PAGE_BREAK.trim()
            && paragraph.contains(MANUSCRIPT_PAGE_BREAK)
        {
            paragraphs.extend([String::new(), "===".into(), String::new()]);
            last_nonempty_was_transition = false;
        } else if paragraph.trim().is_empty() {
            paragraphs.push(String::new());
        } else {
            let needs_blank_line = matches!(
                role,
                Some(Element::Scene | Element::Character | Element::Transition)
            ) || last_nonempty_was_transition
                || (role == Some(Element::Action)
                    && previous.is_some_and(|previous| previous != Element::Action));
            if needs_blank_line
                && paragraphs.last().map_or(
                    preceded_by_text && role == Some(Element::Transition),
                    |line| !line.is_empty(),
                )
            {
                paragraphs.push(String::new());
            }
            if role == Some(Element::Scene) || (role.is_none() && looks_like_scene(line)) {
                first_scene.get_or_insert(paragraphs.len());
            }
            let formatted = match role {
                Some(Element::Scene) => format!(".{paragraph}"),
                Some(Element::Character) if dual => format!("@{paragraph} ^"),
                Some(Element::Character) => format!("@{paragraph}"),
                Some(Element::Action | Element::Shot) => format!("!{paragraph}"),
                Some(Element::Transition) if !is_natural_transition(&paragraph) => {
                    format!(">{paragraph}")
                }
                Some(Element::Parenthetical)
                    if !(paragraph.starts_with('(') && paragraph.ends_with(')')) =>
                {
                    format!("({paragraph})")
                }
                _ => paragraph,
            };
            paragraphs.push(formatted.replace(MANUSCRIPT_PAGE_BREAK, "\n\n===\n\n"));
            last_nonempty_was_transition = role == Some(Element::Transition);
        }
        previous = role;
    }
    while paragraphs.last().is_some_and(String::is_empty) {
        paragraphs.pop();
    }
    if last_nonempty_was_transition {
        paragraphs.push(String::new());
    }
    if marks.is_empty() {
        return paragraphs;
    }
    let index = first_scene.map_or(0, |index| index + usize::from(!settings.include_titles));
    // Readers can treat adjacent directive and script lines as one block.
    let mut framed = Vec::new();
    let needs_blank_before = paragraphs[..index]
        .last()
        .map_or(preceded_by_text, |line| !line.is_empty());
    if needs_blank_before {
        framed.push(String::new());
    }
    for mark in marks {
        framed.push(mark);
        framed.push(String::new());
    }
    if paragraphs.get(index).is_some_and(String::is_empty) {
        framed.pop();
    }
    paragraphs.splice(index..index, framed);
    paragraphs
}

fn is_natural_transition(paragraph: &str) -> bool {
    let text = paragraph.trim();
    text.strip_suffix(" TO:")
        .is_some_and(|prefix| !prefix.is_empty())
        && text.chars().any(char::is_uppercase)
        && text.to_uppercase() == text
        && !text.starts_with(['!', '@', '>'])
        && !looks_like_scene(text)
}

fn append_note(paragraph: &mut String, body: &str) {
    let body = body.replace("[[", "[ [").replace("]]", "] ]");
    let padding = if body.ends_with(']') { " " } else { "" };
    write!(paragraph, "[[{body}{padding}]]").unwrap();
}

fn looks_like_scene(line: &str) -> bool {
    let line = line.trim_start();
    let uppercase = line.to_uppercase();
    (line.starts_with('.') && !line.starts_with(".."))
        || ["INT.", "EXT.", "INT./EXT.", "I/E.", "EST."]
            .iter()
            .any(|prefix| uppercase.starts_with(prefix))
}
