use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    ops::Range,
};

use roxmltree::{Document, Node};
use uuid::Uuid;

use crate::{
    organization::ReferenceTarget,
    rich_text::{AnnotationKind, LinkedNote, RichText, TextColor},
};

use super::macos_rtf::{self, AttributedLink};

#[derive(Default)]
pub(super) struct LinkedNotes {
    records: HashMap<Uuid, Option<LinkedNote>>,
    fields: HashMap<String, usize>,
    historical: Vec<HistoricalRecord>,
    field_count: usize,
    attached: HashSet<Uuid>,
    damaged: bool,
}

impl LinkedNotes {
    pub(super) fn read(sidecar: Option<&[u8]>, manuscript: Option<&[u8]>) -> Self {
        Self::read_with_kind(sidecar, manuscript, false)
    }

    fn read_with_kind(sidecar: Option<&[u8]>, manuscript: Option<&[u8]>, legacy: bool) -> Self {
        let mut notes = Self::default();
        if let Some(sidecar) = sidecar {
            match std::str::from_utf8(sidecar)
                .ok()
                .and_then(|xml| Document::parse(xml).ok())
            {
                Some(xml) if xml.root_element().has_tag_name("Comments") => {
                    notes.read_records(xml.root_element(), legacy);
                }
                _ => notes.damaged = true,
            }
        }

        if let Some(bytes) = manuscript {
            match macos_rtf::rtf_groups(bytes) {
                Ok(groups) => notes.read_fields(bytes, groups),
                Err(_) => notes.damaged |= sidecar.is_some(),
            }
        }
        notes
    }

    pub(super) fn read_legacy(
        comments: Option<&[u8]>,
        links: Option<&[u8]>,
        manuscript: Option<&[u8]>,
    ) -> Self {
        let mut notes = Self::read_with_kind(comments, manuscript, true);
        if let Some(links) = links {
            match std::str::from_utf8(links)
                .ok()
                .and_then(|xml| Document::parse(xml).ok())
            {
                Some(xml) => notes.read_historical(xml.root_element()),
                None => notes.damaged = true,
            }
        }
        notes
    }

    fn read_historical(&mut self, root: Node<'_, '_>) {
        if !root.has_tag_name("Links")
            || root.attribute("Version") != Some("1.0")
            || root.attribute("Anchor") != Some("RTF")
        {
            self.damaged = true;
            return;
        }
        for group in root.children().filter(Node::is_element) {
            if !group.has_tag_name("CommentsAndFootnotes") {
                self.damaged |= !group.has_tag_name("ScrivenerLinks")
                    || group.children().any(|node| node.is_element());
                continue;
            }
            for node in group.children().filter(Node::is_element) {
                if !node.has_tag_name("Comment") {
                    self.damaged = true;
                    continue;
                }
                let id = node
                    .attribute("ID")
                    .filter(|id| !id.is_empty())
                    .map(anchor_key);
                let range = historical_child(node, "Range")
                    .as_deref()
                    .and_then(parse_utf16_range);
                self.damaged |= range.is_none();
                let note = read_historical_note(node, &mut self.damaged);
                self.historical.push(HistoricalRecord { id, range, note });
            }
        }
    }

    fn read_records(&mut self, root: Node<'_, '_>, legacy: bool) {
        for record in root.children().filter(Node::is_element) {
            let Some(id) = record
                .attribute("ID")
                .filter(|_| record.has_tag_name("Comment"))
                .and_then(|id| Uuid::parse_str(id).ok())
            else {
                self.damaged = true;
                continue;
            };
            match self.records.entry(id) {
                Entry::Vacant(entry) => {
                    let note = read_record(record);
                    if legacy && note.is_some() {
                        self.damaged |= body_has_unsupported_links(&record_body(record));
                    }
                    entry.insert(note);
                }
                Entry::Occupied(mut entry) => {
                    entry.insert(None);
                    self.damaged = true;
                }
            }
        }
    }

    fn read_fields(&mut self, bytes: &[u8], groups: Vec<Range<usize>>) {
        // AppKit can coalesce adjacent fields with identical destinations.
        // Count serialized occurrences, including fields with empty results.
        for range in groups {
            let Some(instruction) = field_instruction(&bytes[range]) else {
                continue;
            };
            let mut words = instruction.split_ascii_whitespace();
            let (Some(command), Some(address)) = (words.next(), words.next()) else {
                continue;
            };
            if !command.eq_ignore_ascii_case("HYPERLINK") {
                continue;
            }
            let address = address.trim_matches('"');
            let Some(id) = destination_id(address) else {
                continue;
            };
            self.field_count += 1;
            *self.fields.entry(anchor_key(id)).or_default() += 1;
        }
    }

    pub(super) fn attach(
        &mut self,
        text: &str,
        rich: &mut RichText,
        anchors: Vec<AttributedLink>,
        allow_saved_range: bool,
    ) {
        self.attached.clear();
        let mut ranges = HashMap::new();
        let mut occupied = Vec::new();
        for anchor in anchors {
            let Some(id) = destination_id(&anchor.destination).map(anchor_key) else {
                continue;
            };
            occupied.push(anchor.range.clone());
            if self.fields.get(&id) == Some(&1) {
                ranges
                    .entry(id)
                    .and_modify(|range| *range = None)
                    .or_insert(Some(anchor.range));
            }
        }

        let mut candidates = HashMap::new();
        let mut recognized_fields = HashSet::new();
        for (&id, record) in &self.records {
            let key = id.to_string();
            let candidate = record.as_ref().and_then(|record| {
                let range = ranges.get(&key)?.clone()?;
                let mut note = record.clone();
                note.range = range;
                Some(note)
            });
            self.damaged |= candidate.is_none();
            if candidate.is_some() {
                recognized_fields.insert(key.clone());
            }
            candidates.insert(key, candidate);
        }

        let mut historical_ids = HashSet::new();
        let mut anonymous = HashMap::<_, Vec<_>>::new();
        for record in &self.historical {
            let anchor = record.id.as_ref().and_then(|id| ranges.get(id));
            let has_field = record
                .id
                .as_ref()
                .is_some_and(|id| self.fields.contains_key(id));
            let candidate = record.note.as_ref().and_then(|note| {
                let range = if has_field {
                    anchor?.clone()?
                } else {
                    let range = record.range.clone().filter(|_| allow_saved_range)?;
                    let range = utf16_to_byte_range(text, range)?;
                    if occupied
                        .iter()
                        .any(|other| range.start < other.end && other.start < range.end)
                    {
                        return None;
                    }
                    range
                };
                let mut note = note.clone();
                note.range = range;
                Some(note)
            });
            self.damaged |= candidate.is_none();
            if let Some(id) = &record.id {
                if has_field && candidate.is_some() {
                    recognized_fields.insert(id.clone());
                }
                let repeated = !historical_ids.insert(id);
                match candidates.entry(id.clone()) {
                    Entry::Vacant(entry) => {
                        entry.insert(candidate);
                    }
                    Entry::Occupied(mut entry) => {
                        if repeated || *entry.get() != candidate {
                            entry.insert(None);
                            self.damaged = true;
                        }
                    }
                }
            } else if let Some(note) = candidate {
                anonymous.entry(note.range.clone()).or_default().push(note);
            }
        }
        self.damaged |= recognized_fields.len() != self.field_count;
        // Multiple anonymous records with identical payloads cannot be
        // distinguished; keep other records available and report the loss.
        let mut matched: Vec<_> = candidates
            .into_iter()
            .filter_map(|(id, note)| note.map(|note| (id, note)))
            .collect();
        for notes in anonymous.into_values() {
            for note in &notes {
                if notes.iter().filter(|other| *other == note).count() != 1
                    || matched.iter().any(|(_, other)| other == note)
                {
                    self.damaged = true;
                    continue;
                }
                matched.push((String::new(), note.clone()));
            }
        }
        matched.sort_by(|(a, note_a), (b, note_b)| {
            (note_a.range.start, note_a.range.end, a).cmp(&(
                note_b.range.start,
                note_b.range.end,
                b,
            ))
        });
        // Range-only records can overlap without a usable serialized anchor.
        // Such a group has no unambiguous click target.
        let mut previous_end = 0;
        for (index, (_, note)) in matched.iter().enumerate() {
            let overlaps = note.range.start < previous_end
                || matched
                    .get(index + 1)
                    .is_some_and(|(_, next)| next.range.start < note.range.end);
            previous_end = previous_end.max(note.range.end);
            if overlaps && !self.historical.is_empty() {
                self.damaged = true;
                continue;
            }
            if let Some(id) = rich.attach_linked_note(text, note.clone()) {
                self.attached.insert(id);
            } else {
                self.damaged = true;
            }
        }
    }

    pub(super) fn has_unresolved(&self, rich: Option<&RichText>) -> bool {
        if self.damaged
            || (self.attached.is_empty()
                && (!self.records.is_empty()
                    || !self.historical.is_empty()
                    || self.field_count != 0))
        {
            return true;
        }
        if self.attached.is_empty() {
            return false;
        }
        // Table extraction moves annotations into their cell's rich text.
        // Check the IDs assigned during attachment in the final document.
        let mut retained = HashSet::new();
        rich.is_some_and(|rich| !collect_attached(rich, &self.attached, &mut retained))
            || retained.len() != self.attached.len()
    }
}

struct HistoricalRecord {
    id: Option<String>,
    range: Option<Range<usize>>,
    note: Option<LinkedNote>,
}

fn anchor_key(id: &str) -> String {
    Uuid::parse_str(id).map_or_else(|_| id.to_owned(), |id| id.to_string())
}

fn historical_child(record: Node<'_, '_>, name: &str) -> Option<String> {
    let mut children = record.children().filter(|child| child.has_tag_name(name));
    let node = children.next()?;
    if children.next().is_some() || node.children().any(|node| node.is_element()) {
        return None;
    }
    Some(record_body(node))
}

fn parse_utf16_range(value: &str) -> Option<Range<usize>> {
    let (location, length) = value.trim().split_once(',')?;
    let parse = |part: &str| {
        let part = part.trim();
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| part.parse::<usize>().ok())
            .flatten()
    };
    let start = parse(location)?;
    let length = parse(length)?;
    (length != 0).then_some(start..start.checked_add(length)?)
}

fn utf16_to_byte_range(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let mut start = None;
    let mut offset = 0;
    for (byte, character) in text
        .char_indices()
        .map(|(byte, character)| (byte, character.len_utf16()))
        .chain(std::iter::once((text.len(), 0)))
    {
        if offset == range.start {
            start = Some(byte);
        }
        if offset >= range.end {
            return (offset == range.end).then_some(start?..byte);
        }
        offset += character;
    }
    None
}

fn read_historical_note(record: Node<'_, '_>, damaged: &mut bool) -> Option<LinkedNote> {
    let kind = match record.attribute("IsFootnote") {
        None | Some("No") => AnnotationKind::Comment,
        Some("Yes") => AnnotationKind::Footnote,
        _ => return None,
    };
    let encoded = historical_child(record, "RTF")?;
    let mut encoded = encoded.trim();
    if let Some(styles) = encoded.strip_prefix("[STYLES]") {
        *damaged = true;
        encoded = styles.split_once("[/STYLES]")?.1.trim_start();
    }
    let mut note = decode_note(kind, encoded)?;
    *damaged |= body_has_unsupported_links(encoded);
    note.color = historical_child(record, "Color")
        .as_deref()
        .and_then(read_color);
    *damaged |= record.children().any(|child| child.has_tag_name("Color")) && note.color.is_none();
    note.author = record.attribute("Author").map(str::to_owned);
    note.footnote_number = record
        .attribute("FootnoteNumber")
        .filter(|_| kind == AnnotationKind::Footnote)
        .and_then(|number| number.parse().ok());
    Some(note)
}

fn body_has_unsupported_links(encoded: &str) -> bool {
    macos_rtf::read_note(encoded.as_bytes()).is_ok_and(|(_, links)| {
        links
            .into_iter()
            .any(|link| external_target(link.destination).is_none())
    })
}

fn collect_attached(
    rich: &RichText,
    attached: &HashSet<Uuid>,
    retained: &mut HashSet<Uuid>,
) -> bool {
    rich.annotations()
        .iter()
        .filter(|note| attached.contains(&note.id))
        .all(|note| retained.insert(note.id))
        && rich.tables().iter().all(|table| {
            table
                .formatted_cells()
                .all(|(_, _, _, cell)| collect_attached(cell, attached, retained))
        })
}

fn field_instruction(group: &[u8]) -> Option<&str> {
    let group = group.strip_prefix(b"{")?.strip_suffix(b"}")?.trim_ascii();
    let instruction = group.strip_prefix(br"\*").unwrap_or(group).trim_ascii();
    let text = instruction.strip_prefix(br"\fldinst")?;
    // The control word must end before the instruction text begins. A
    // braced instruction can delimit the word without intervening space.
    let text = match text.first()? {
        b'{' => text.strip_prefix(b"{")?.strip_suffix(b"}")?,
        byte if byte.is_ascii_whitespace() => {
            let text = text.trim_ascii();
            if let Some(group) = text.strip_prefix(b"{") {
                group.strip_suffix(b"}")?
            } else {
                text
            }
        }
        _ => return None,
    };
    std::str::from_utf8(text).ok()
}

pub(super) fn destination_id(address: &str) -> Option<&str> {
    let (scheme, id) = address.split_once("://")?;
    scheme.eq_ignore_ascii_case("scrivcmt").then_some(id)
}

pub(super) fn comparison_text(bytes: &[u8]) -> std::io::Result<String> {
    let invalid = || super::invalid("The linked-note companion is malformed.");
    let xml = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let document = Document::parse(xml).map_err(|_| invalid())?;
    let root = document.root_element();
    if !root.has_tag_name("Comments") {
        return Err(invalid());
    }
    let mut seen = HashSet::new();
    let mut text = Vec::new();
    for record in root.children().filter(Node::is_element) {
        let id = record
            .attribute("ID")
            .and_then(|id| Uuid::parse_str(id).ok());
        if !record.has_tag_name("Comment") || !id.is_some_and(|id| seen.insert(id)) {
            return Err(invalid());
        }
        text.push(read_record(record).ok_or_else(invalid)?.body);
    }
    Ok(text.join("\n"))
}

fn read_record(record: Node<'_, '_>) -> Option<LinkedNote> {
    let kind = match record.attribute("Footnote") {
        None | Some("No") => AnnotationKind::Comment,
        Some("Yes") => AnnotationKind::Footnote,
        _ => return None,
    };
    if record.children().any(|child| child.is_element()) {
        return None;
    }
    let mut note = decode_note(kind, &record_body(record))?;
    note.color = record.attribute("Color").and_then(read_color);
    note.author = record.attribute("Author").map(str::to_owned);
    note.footnote_number = record
        .attribute("Number")
        .filter(|_| kind == AnnotationKind::Footnote)
        .and_then(|number| number.parse().ok());
    Some(note)
}

fn record_body(record: Node<'_, '_>) -> String {
    record
        .children()
        .filter(Node::is_text)
        .filter_map(|child| child.text())
        .collect()
}

fn external_target(destination: String) -> Option<ReferenceTarget> {
    let target = ReferenceTarget::External(destination);
    target.validate().ok().map(|()| target)
}

fn decode_note(kind: AnnotationKind, encoded: &str) -> Option<LinkedNote> {
    macos_rtf::rtf_groups(encoded.as_bytes()).ok()?;
    let (mut body, rich) = macos_rtf::read_body(encoded.as_bytes(), Some(&external_target)).ok()?;
    let mut rich = rich.unwrap_or_default();
    // AppKit uses U+2028 for RTF soft breaks. Keep emphasis aligned when
    // translating them to the line breaks used by native Inspector notes.
    let mut start = 0;
    while let Some(offset) = body[start..].find('\u{2028}') {
        let offset = start + offset;
        let range = offset..offset + '\u{2028}'.len_utf8();
        rich.reconcile_edit(&body, range.clone(), "\n");
        body.replace_range(range, "\n");
        start = offset + 1;
    }
    Some(LinkedNote {
        range: 0..0,
        kind,
        body,
        color: None,
        author: None,
        emphasis: rich.spans().to_vec(),
        body_links: rich.links().to_vec(),
        footnote_number: None,
    })
}

fn read_color(value: &str) -> Option<TextColor> {
    let mut components = value.split_ascii_whitespace();
    let mut channel = || {
        let value = components.next()?.parse::<f64>().ok()?;
        (0.0..=1.0)
            .contains(&value)
            .then(|| (value * 255.0).round() as u8)
    };
    let color = TextColor::rgb(channel()?, channel()?, channel()?);
    components.next().is_none().then_some(color)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use crate::{
        interchange::import_scrivener_with_warnings, organization::ReferenceTarget,
        project::Project,
    };

    use super::*;

    struct Fixture {
        root: PathBuf,
        package: PathBuf,
        manifest: PathBuf,
        first: Uuid,
        second: Uuid,
    }

    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("scribbler-linked-notes-{}", Uuid::new_v4()));
            let package = root.join("Linked Notes.scriv");
            let manifest = package.join("Linked Notes.scrivx");
            let first = Uuid::new_v4();
            let second = Uuid::new_v4();
            let draft = Uuid::new_v4();
            let research = Uuid::new_v4();
            let trash = Uuid::new_v4();
            fs::create_dir_all(package.join("Files/Data")).unwrap();
            fs::write(
                &manifest,
                format!(
                    r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{draft}" Type="DraftFolder"><Children>
<BinderItem UUID="{first}" Type="Text"><Title>First Scene</Title></BinderItem>
<BinderItem UUID="{second}" Type="Text"><Title>Second Scene</Title></BinderItem>
</Children></BinderItem>
<BinderItem UUID="{research}" Type="ResearchFolder"/>
<BinderItem UUID="{trash}" Type="TrashFolder"/>
</Binder></ScrivenerProject>"#
                ),
            )
            .unwrap();
            Self {
                root,
                package,
                manifest,
                first,
                second,
            }
        }

        fn document(&self, id: Uuid, body: &str, notes: &str) -> PathBuf {
            let directory = self.package.join("Files/Data").join(id.to_string());
            fs::create_dir_all(&directory).unwrap();
            fs::write(
                directory.join("content.rtf"),
                format!(r"{{\rtf1\ansi\uc1 {body}}}"),
            )
            .unwrap();
            fs::write(directory.join("content.comments"), notes).unwrap();
            directory
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn link(destination: &str, visible: &str) -> String {
        format!(r#"{{\field{{\*\fldinst HYPERLINK "{destination}"}}{{\fldrslt {visible}}}}}"#)
    }

    fn anchor(id: Uuid, visible: &str) -> String {
        link(&format!("scrivcmt://{id}"), visible)
    }

    fn record(id: Uuid, attributes: &str, rtf: &str) -> String {
        format!(
            r#"<Comment ID="{}" {attributes}><![CDATA[{rtf}]]></Comment>"#,
            id.to_string().to_uppercase()
        )
    }

    #[test]
    fn tni_t01_imported_cell_links_and_note_anchors_survive_native_reopen() {
        let fixture = Fixture::new();
        let note = Uuid::new_v4();
        let unmatched = Uuid::new_v4();
        let web = "https://example.test/cell";
        let binder = link(
            &format!("scrivlnk://{}", fixture.second),
            r"{\b Linked label}",
        );
        let external = link(web, "Web label");
        let comment = anchor(note, "Note label");
        let missing_note = anchor(unmatched, "Unmatched note");
        let body = format!(
            r"\pard Prose {binder} / {external}\par\trowd\cellx1000\cellx2000\cellx3000\cellx4000\cellx5000
\pard\intbl {binder} and text\cell\pard\intbl {external}\cell\pard\intbl Linked label\cell
\pard\intbl {comment}\cell\pard\intbl {missing_note}\cell\lastrow\row\pard After"
        );
        fixture.document(
            fixture.first,
            &body,
            &format!(
                "<Comments>{}</Comments>",
                record(note, "", r"{\rtf1\ansi Unique restored note.}")
            ),
        );
        fixture.document(fixture.second, "Destination.", "<Comments/>");
        let imported = import_scrivener_with_warnings(&fixture.package).unwrap();
        assert!(
            imported
                .warnings
                .iter()
                .any(|warning| warning.contains("linked comments"))
        );

        let item = imported.project.get(fixture.first).unwrap();
        let rich = item.rich_text.as_ref().unwrap();
        let table = &rich.tables()[0];
        assert_eq!(
            table.rows()[0],
            [
                "Linked label and text",
                "Web label",
                "Linked label",
                "Note label",
                "Unmatched note",
            ]
        );
        let bound = table.cell_formatting(0, 0).unwrap();
        assert_eq!(
            bound.links()[0].target,
            ReferenceTarget::Item(fixture.second)
        );
        assert_eq!(bound.links()[0].range, 0.."Linked label".len());
        assert!(bound.format_at(0).bold);
        let external = table.cell_formatting(0, 1).unwrap();
        assert_eq!(
            external.links()[0].target,
            ReferenceTarget::External(web.into())
        );
        assert!(
            table
                .cell_formatting(0, 2)
                .is_none_or(|rich| rich.annotations().is_empty() && rich.links().is_empty())
        );
        let comment = &table.cell_formatting(0, 3).unwrap().annotations()[0];
        assert_eq!(comment.range, 0.."Note label".len());
        assert_eq!(comment.body, "Unique restored note.");
        assert!(
            table
                .cell_formatting(0, 4)
                .is_none_or(|rich| rich.annotations().is_empty() && rich.links().is_empty())
        );
        assert_eq!(rich.links().len(), 2);
        let path = fixture.root.join("Native.scribbler");
        imported.project.write_new(&path).unwrap();
        let reopened = Project::read(&path).unwrap();
        assert_eq!(
            reopened.get(fixture.first).unwrap().rich_text.as_ref(),
            Some(rich)
        );
    }

    #[test]
    fn tni_t01_valid_body_and_cell_comments_import_without_omission_warning() {
        let fixture = Fixture::new();
        let body_id = Uuid::new_v4();
        let cell_id = Uuid::new_v4();
        let body_anchor = anchor(body_id, "Body anchor");
        let cell_anchor = anchor(cell_id, "Cell anchor");
        let body = format!(
            r"\pard {body_anchor}\par\trowd\cellx1000\pard\intbl \u-10179?\u-8704? {cell_anchor}\cell\lastrow\row\pard After"
        );
        let sidecar = format!(
            "<Comments>{}{}</Comments>",
            record(body_id, "", r"{\rtf1\ansi Body comment.}"),
            record(cell_id, "", r"{\rtf1\ansi Cell comment.}"),
        );
        fixture.document(fixture.first, &body, &sidecar);
        let imported = import_scrivener_with_warnings(&fixture.package).unwrap();
        let item = imported.project.get(fixture.first).unwrap();
        let rich = item.rich_text.as_ref().unwrap();
        let body_note = &rich.annotations()[0];
        assert_eq!(&item.text[body_note.range.clone()], "Body anchor");
        assert_eq!(body_note.body, "Body comment.");
        let table = &rich.tables()[0];
        assert_eq!(table.rows()[0][0], "😀 Cell anchor");
        let cell_note = &table.cell_formatting(0, 0).unwrap().annotations()[0];
        assert_eq!(&table.rows()[0][0][cell_note.range.clone()], "Cell anchor");
        assert_eq!(cell_note.body, "Cell comment.");
        assert!(
            !imported
                .warnings
                .iter()
                .any(|warning| warning.contains("linked comments")),
            "{:?}",
            imported.warnings,
        );
        let native = fixture.root.join("Native.scribbler");
        imported.project.write_new(&native).unwrap();
        let reopened = Project::read(&native).unwrap();
        assert_eq!(
            reopened.get(fixture.first).unwrap().rich_text.as_ref(),
            Some(rich)
        );
    }

    #[test]
    fn sin_import_both_routes_keep_inline_styles_ranges_links_and_compile_behavior() {
        use crate::compile::{CompileFormat, CompileSection, CompileSectionRole, CompileSettings};

        let fixture = Fixture::new();
        let note = Uuid::new_v4();
        let inspector = anchor(note, "Anchor");
        let site = link("https://example.test/", "Site");
        let body = format!(
            r"Lead \u-10179?\u-8704? {{\i \{{\\Scrv_annot \\color=\{{\\R=0.619608\\G=0.043137\\B=0.011765\}} \\text=}} {{\b styled}}\par line{{\i \\end_Scrv_annot\}}}}\{{\\Scrv_fn=Note \u-10179?\u-8704?\\end_Scrv_fn\}}, {site} and {inspector}."
        );
        let sidecar = format!(
            "<Comments>{}</Comments>",
            record(note, "", r"{\rtf1\ansi Inspector body.}"),
        );
        let directory = fixture.document(fixture.first, &body, &sidecar);
        let package = import_scrivener_with_warnings(&fixture.package).unwrap();
        let manifest = import_scrivener_with_warnings(&fixture.manifest).unwrap();
        for imported in [&package, &manifest] {
            assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
            let item = imported.project.get(fixture.first).unwrap();
            assert_eq!(item.text, "Lead 😀  styled\nlineNote 😀, Site and Anchor.");
            let rich = item.rich_text.as_ref().unwrap();
            assert_eq!(rich.annotations().len(), 3);
            let inspector = &rich.annotations()[0];
            assert_eq!(inspector.kind, AnnotationKind::Comment);
            assert_eq!(&item.text[inspector.range.clone()], "Anchor");
            assert_eq!(inspector.body, "Inspector body.");
            let annotation = &rich.annotations()[1];
            assert_eq!(annotation.kind, AnnotationKind::InlineAnnotation);
            assert_eq!(annotation.color, Some(TextColor::rgb(158, 11, 3)));
            assert_eq!(&item.text[annotation.range.clone()], " styled\nline");
            assert!(rich.format_at(annotation.range.start + 1).bold);
            assert!(!rich.format_at(annotation.range.start).italic);
            let footnote = &rich.annotations()[2];
            assert_eq!(footnote.kind, AnnotationKind::InlineFootnote);
            assert_eq!(annotation.range.end, footnote.range.start);
            assert_eq!(&item.text[footnote.range.clone()], "Note 😀");
            assert_eq!(&item.text[rich.links()[0].range.clone()], "Site");
            assert_eq!(
                rich.links()[0].target,
                ReferenceTarget::External("https://example.test/".into())
            );

            let sections = [CompileSection {
                item,
                role: CompileSectionRole::MainText,
            }];
            let mut settings = CompileSettings::default();
            settings.format = CompileFormat::PlainText;
            settings.include_inline_annotations = true;
            settings.omit_comments = true;
            let output = settings
                .renderer(&imported.project, "Fixture")
                .render_sections(&sections)
                .join("\n");
            assert!(
                output.starts_with("Lead 😀 [ styled\nline][1], Site and Anchor."),
                "{output:?}"
            );
            assert!(output.ends_with("Note 😀"), "{output:?}");
            settings.include_inline_annotations = false;
            settings.omit_footnotes = true;
            assert_eq!(
                settings
                    .renderer(&imported.project, "Fixture")
                    .render_sections(&sections)
                    .join("\n"),
                "Lead 😀 , Site and Anchor."
            );
        }
        let mut edited = package.project.clone();
        let item = edited.get_mut(fixture.first).unwrap();
        let at = item.text.find("styled").unwrap() + 1;
        let rich = item.rich_text.as_mut().unwrap();
        assert!(rich.reconcile_edit(&item.text, at..at + 1, "T"));
        item.text.replace_range(at..at + 1, "T");
        let native = fixture.root.join("Imported.scbr");
        edited.write_new(&native).unwrap();
        let project = Project::read(&native).unwrap();
        let reopened = project.get(fixture.first).unwrap();
        assert_eq!(
            reopened.text,
            "Lead 😀  sTyled\nlineNote 😀, Site and Anchor."
        );
        assert_eq!(
            reopened.rich_text,
            edited.get(fixture.first).unwrap().rich_text
        );
        assert!(reopened.rich_text.as_ref().unwrap().format_at(at).bold);
        assert_eq!(
            fs::read_to_string(directory.join("content.rtf")).unwrap(),
            format!(r"{{\rtf1\ansi\uc1 {body}}}"),
        );
    }

    #[test]
    fn sin_import_recovers_independent_notes_and_decodes_hex_in_a_table() {
        let fixture = Fixture::new();
        let body = r"\pard Prose \{literal\} \{\\Scrv_fn=Damaged \{\\scrv_fn=good\\END_SCRV_FN\} tail.\par
\trowd\cellx1000\pard\intbl X\{\\Scrv_annot \\color=\{#23aBCd\} \\text={\b blue}\\end_Scrv_annot\} Y\cell\lastrow\row
\pard Before \{\\Scrv_annot \\color=\{#oops\} \\text=red\\end_Scrv_annot\} after.";
        let directory = fixture.document(fixture.first, body, "<Comments/>");
        let rtf = fs::read(directory.join("content.rtf")).unwrap();
        let (plain_import, rich_import) = crate::interchange::decode_rtf_text(&rtf).unwrap();
        assert!(plain_import.contains(r"{\scrv_fn=good\END_SCRV_FN}"));
        assert!(rich_import.is_none_or(|rich| rich.annotations().is_empty()));
        let imported = import_scrivener_with_warnings(&fixture.package).unwrap();
        let item = imported.project.get(fixture.first).unwrap();
        assert_eq!(
            item.text,
            "Prose {literal} {\\Scrv_fn=Damaged good tail.\nBefore red after."
        );
        let rich = item.rich_text.as_ref().unwrap();
        let notes = rich.annotations();
        assert_eq!(notes.len(), 2);
        assert_eq!(&item.text[notes[0].range.clone()], "good");
        assert_eq!(notes[0].kind, AnnotationKind::InlineFootnote);
        assert_eq!(&item.text[notes[1].range.clone()], "red");
        assert_eq!(notes[1].color, Some(TextColor::rgb(255, 0, 0)));
        let table = &rich.tables()[0];
        assert_eq!(table.rows()[0][0], "Xblue Y");
        let cell = table.cell_formatting(0, 0).unwrap();
        let note = &cell.annotations()[0];
        assert_eq!(note.range, 1..5);
        assert_eq!(note.color, Some(TextColor::rgb(35, 171, 205)));
        assert!(cell.format_at(1).bold);
    }

    #[test]
    fn scrivener_linked_notes_count_fields_across_rtf_control_whitespace() {
        let id = Uuid::new_v4();
        let normal = anchor(id, "First");
        let wrapped = format!(
            r#"{{\field{{
\*
\fldinst
HYPERLINK   "scrivcmt://{id}"
}}{{\fldrslt Second}}}}"#
        );
        let braced =
            format!(r#"{{\field{{\*\fldinst{{HYPERLINK "scrivcmt://{id}"}}}}{{\fldrslt Third}}}}"#);
        let other_destination = format!(r#"{{\*\fldinstExtra HYPERLINK "scrivcmt://{id}"}}"#);
        let document = format!(r"{{\rtf1\ansi {normal}{wrapped}{braced}{other_destination}}}");
        let notes = LinkedNotes::read(None, Some(document.as_bytes()));
        assert_eq!(notes.field_count, 3);
        assert_eq!(notes.fields.get(&id.to_string()), Some(&3));
    }

    #[test]
    fn labl_t03_both_import_routes_preserve_formatted_links_and_source_hashes() {
        use sha2::{Digest, Sha256};

        let fixture = Fixture::new();
        let comment = Uuid::new_v4();
        let footnote = Uuid::new_v4();
        let destinations = [
            "https://example.test/caf%C3%A9?q=one%20two&item=3#top",
            "https://example.test/foot%2Fnote?print=yes#citation",
        ];
        let labels = ["café", "citation"];
        let comment_body = format!(
            r"{{\rtf1\ansi\uc1 Intro\line {}}}",
            link(destinations[0], r"{\b caf\u233?}"),
        );
        let footnote_body = format!(
            r"{{\rtf1\ansi\uc1 See {}}}",
            link(destinations[1], r"{\i citation}"),
        );
        let directory = fixture.document(
            fixture.first,
            &format!(
                "{} and {}",
                anchor(comment, "Comment anchor"),
                anchor(footnote, "Footnote anchor")
            ),
            &format!(
                "<Comments>{}{}</Comments>",
                record(comment, "", &comment_body),
                record(footnote, r#"Footnote="Yes""#, &footnote_body),
            ),
        );
        let sources = [
            fixture.manifest.clone(),
            directory.join("content.rtf"),
            directory.join("content.comments"),
        ];
        let hashes = || {
            sources
                .iter()
                .map(|path| Sha256::digest(fs::read(path).unwrap()))
                .collect::<Vec<_>>()
        };
        let original_hashes = hashes();
        let inventory = || {
            let mut entries = vec![];
            let mut directories = vec![fixture.package.clone()];
            while let Some(directory) = directories.pop() {
                for entry in fs::read_dir(directory).unwrap() {
                    let entry = entry.unwrap();
                    let path = entry.path();
                    if entry.file_type().unwrap().is_dir() {
                        directories.push(path);
                    } else {
                        entries.push(path);
                    }
                }
            }
            entries.sort();
            entries
        };
        let original_inventory = inventory();
        for (trial, route) in [&fixture.package, &fixture.manifest]
            .into_iter()
            .enumerate()
        {
            let imported = import_scrivener_with_warnings(route).unwrap().project;
            let destination = fixture.root.join(format!("Imported-{trial}.scbr"));
            imported.write(&destination).unwrap();
            let reopened = Project::read(&destination).unwrap();
            for project in [&imported, &reopened] {
                let item = project.get(fixture.first).unwrap();
                let notes = item.rich_text.as_ref().unwrap().annotations();
                assert_eq!(notes.len(), 2);
                for (i, note) in notes.iter().enumerate() {
                    let [link] = note.body_links() else {
                        panic!("one link per annotation")
                    };
                    assert_eq!(note.body_link_address(link), Some(destinations[i]));
                    assert_eq!(&note.body[link.range.clone()], labels[i]);
                    let style = note
                        .comment_details
                        .as_ref()
                        .unwrap()
                        .emphasis
                        .iter()
                        .find(|style| style.range.contains(&link.range.start))
                        .unwrap();
                    assert!(if i == 0 {
                        style.format.bold
                    } else {
                        style.format.italic
                    });
                }
                assert_eq!(&item.text[notes[0].range.clone()], "Comment anchor");
                assert_eq!(&item.text[notes[1].range.clone()], "Footnote anchor");
            }
        }
        assert_eq!(inventory(), original_inventory);
        assert_eq!(hashes(), original_hashes);
    }

    #[test]
    fn labl_t04_import_filters_unsupported_links_and_empty_ranges() {
        let fixture = Fixture::new();
        let id = Uuid::new_v4();
        let valid = "https://example.test/good%2Ftarget?q=1#part";
        let encoded = format!(
            r"{{\rtf1\ansi\uc1 {} {} {} {}{} Neighbor}}",
            link("https://", r"{\b Malformed}"),
            link("file:///private/note", r"{\i File}"),
            link("scrivcmt://11111111-2222-3333-4444-555555555555", "Project"),
            link("https://example.test/empty", ""),
            link(valid, r"Good caf\u233?"),
        );
        fixture.document(
            fixture.first,
            &anchor(id, "Anchor"),
            &format!("<Comments>{}</Comments>", record(id, "", &encoded)),
        );
        let project = import_scrivener_with_warnings(&fixture.package)
            .unwrap()
            .project;
        let item = project.get(fixture.first).unwrap();
        let note = &item.rich_text.as_ref().unwrap().annotations()[0];
        assert_eq!(note.body, "Malformed File Project Good café Neighbor");
        let [link] = note.body_links() else {
            panic!("only the supported link should remain")
        };
        assert_eq!(note.body_link_address(link), Some(valid));
        assert_eq!(&note.body[link.range.clone()], "Good café");
        let emphasis = &note.comment_details.as_ref().unwrap().emphasis;
        assert!(
            emphasis
                .iter()
                .any(|span| span.format.bold && &note.body[span.range.clone()] == "Malformed")
        );
        assert!(
            emphasis
                .iter()
                .any(|span| span.format.italic && &note.body[span.range.clone()] == "File")
        );
    }

    #[test]
    fn scrivener_linked_notes_keep_exact_unicode_anchors_and_round_trip() {
        let fixture = Fixture::new();
        let comment = Uuid::new_v4();
        let repeated = Uuid::new_v4();
        let footnote = Uuid::new_v4();
        let web = "https://example.com/note";
        let body = format!(
            r"Intro \u-10179?\u-8704? {} repeat {} / {} / {}.",
            anchor(comment, r"{\b caf\u233?}, here!"),
            anchor(repeated, "repeat"),
            anchor(footnote, "source"),
            link(web, "site")
        );
        let notes = format!(
            "<Comments>{}{}{}</Comments>",
            record(
                comment,
                r#"Author="R. &amp; Q." Color="0.25 0.5 0.75""#,
                r"{\rtf1\ansi\uc1 Caf\u233?\par {\i second}\line {\b third}.}"
            ),
            record(repeated, "", r"{\rtf1\ansi Occurrence.}"),
            record(
                footnote,
                r#"Footnote="Yes" Number="7" Color="0 0.25 1""#,
                r"{\rtf1\ansi Citation.}"
            ),
        );
        let directory = fixture.document(fixture.first, &body, &notes);
        fixture.document(
            fixture.second,
            &anchor(comment, "Another anchor"),
            &format!(
                "<Comments>{}</Comments>",
                record(comment, "", r"{\rtf1\ansi Another body.}")
            ),
        );

        let package = import_scrivener_with_warnings(&fixture.package).unwrap();
        let manifest = import_scrivener_with_warnings(&fixture.manifest).unwrap();
        for import in [&package, &manifest] {
            assert!(
                !import
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("linked"))
            );
            let item = import.project.get(fixture.first).unwrap();
            assert_eq!(
                item.text,
                "Intro 😀 café, here! repeat repeat / source / site."
            );
            let rich = item.rich_text.as_ref().unwrap();
            let annotations = rich.annotations();
            assert_eq!(annotations.len(), 3);
            let primary = &annotations[0];
            assert_eq!(&item.text[primary.range.clone()], "café, here!");
            assert!(rich.format_at(primary.range.start).bold);
            assert_eq!(primary.kind, AnnotationKind::Comment);
            assert_eq!(primary.body, "Café\nsecond\nthird.");
            assert_eq!(primary.color, Some(TextColor::rgb(64, 128, 191)));
            let details = primary.comment_details.as_ref().unwrap();
            assert_eq!(details.author, "R. & Q.");
            assert!(details.emphasis.iter().any(|span| span.format.italic
                && &primary.body[span.range.clone()] == "second"));
            assert!(
                details
                    .emphasis
                    .iter()
                    .any(|span| span.format.bold && &primary.body[span.range.clone()] == "third")
            );
            let occurrence = &annotations[1];
            assert_eq!(occurrence.range.start, item.text.rfind("repeat").unwrap());
            assert_eq!(occurrence.body, "Occurrence.");
            assert_eq!(occurrence.color, None);
            let footnote = &annotations[2];
            assert_eq!(&item.text[footnote.range.clone()], "source");
            assert_eq!(footnote.kind, AnnotationKind::Footnote);
            assert_eq!(footnote.body, "Citation.");
            assert_eq!(footnote.footnote_number, Some(7));
            assert_eq!(rich.links().len(), 1);
            assert_eq!(&item.text[rich.links()[0].range.clone()], "site");
            assert_eq!(
                rich.links()[0].target,
                ReferenceTarget::External(web.into())
            );

            let other = import.project.get(fixture.second).unwrap();
            let other_note = &other.rich_text.as_ref().unwrap().annotations()[0];
            assert_ne!(primary.id, other_note.id);
            assert_eq!(other_note.body, "Another body.");
            assert_eq!(&other.text[other_note.range.clone()], "Another anchor");
        }
        let original = package.project.get(fixture.first).unwrap();
        let other = manifest.project.get(fixture.first).unwrap();
        assert_ne!(
            original.rich_text.as_ref().unwrap().annotations()[0].id,
            other.rich_text.as_ref().unwrap().annotations()[0].id,
        );
        let native = fixture.root.join("Imported.scbr");
        package.project.write(&native).unwrap();
        let reopened = Project::read(&native).unwrap();
        assert_eq!(
            reopened.get(fixture.first).unwrap().rich_text,
            original.rich_text
        );
        assert_eq!(
            fs::read_to_string(directory.join("content.comments")).unwrap(),
            notes
        );
        assert_eq!(
            fs::read_to_string(directory.join("content.rtf")).unwrap(),
            format!(r"{{\rtf1\ansi\uc1 {body}}}"),
        );
    }

    #[test]
    fn scrivener_linked_notes_keep_valid_records_when_associations_are_damaged() {
        let fixture = Fixture::new();
        let valid = Uuid::new_v4();
        let duplicate_body = Uuid::new_v4();
        let duplicate_anchor = Uuid::new_v4();
        let malformed = Uuid::new_v4();
        let missing = Uuid::new_v4();
        let web = "https://example.com/original";
        fixture.document(
            fixture.first,
            &format!(
                "{} / {} / {}{} / {} / {} / {}.",
                anchor(valid, "Valid"),
                anchor(duplicate_body, "Duplicate body"),
                anchor(duplicate_anchor, "Duplicate"),
                anchor(duplicate_anchor, " anchor"),
                anchor(malformed, "Unreadable body"),
                anchor(missing, "Missing body"),
                link(web, "Ordinary link"),
            ),
            &format!(
                "<Comments>{}{}{}{}{}{}</Comments>",
                record(valid, "", r"{\rtf1\ansi Keep me.}"),
                record(duplicate_body, "", r"{\rtf1\ansi First body.}"),
                record(duplicate_body, "", "Broken duplicate record"),
                record(duplicate_anchor, "", r"{\rtf1\ansi Ambiguous anchor.}"),
                record(malformed, "", r"{\rtf1\ansi Unbalanced."),
                record(Uuid::new_v4(), "", r"{\rtf1\ansi Orphan.}"),
            ),
        );
        fixture.document(
            fixture.second,
            &anchor(missing, "Manuscript survives."),
            "<Comments><Comment",
        );
        let import = import_scrivener_with_warnings(&fixture.package).unwrap();
        assert!(
            import
                .warnings
                .iter()
                .any(|warning| warning.contains("First Scene"))
        );
        assert!(
            import
                .warnings
                .iter()
                .any(|warning| warning.contains("Second Scene"))
        );
        let first = import.project.get(fixture.first).unwrap();
        assert_eq!(
            first.text,
            "Valid / Duplicate body / Duplicate anchor / Unreadable body / Missing body / Ordinary link."
        );
        let rich = first.rich_text.as_ref().unwrap();
        assert_eq!(rich.annotations().len(), 1);
        assert_eq!(&first.text[rich.annotations()[0].range.clone()], "Valid");
        assert_eq!(rich.annotations()[0].body, "Keep me.");
        assert_eq!(rich.links().len(), 1);
        assert_eq!(
            rich.links()[0].target,
            ReferenceTarget::External(web.into())
        );
        let second = import.project.get(fixture.second).unwrap();
        assert_eq!(second.text, "Manuscript survives.");
        assert!(
            second
                .rich_text
                .as_ref()
                .is_none_or(|rich| rich.annotations().is_empty() && rich.links().is_empty())
        );
    }
}
