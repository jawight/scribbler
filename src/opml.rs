use std::collections::HashSet;
use std::fmt::Write;
use std::io;
use std::path::Path;

use quick_xml::{Reader, events::Event};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::project::{Item, ItemTimestamp, Kind, Project};

const MAX_OUTLINE_DEPTH: usize = 256;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportContent {
    #[default]
    Titles,
    Synopses,
    Text,
    Notes,
}

impl ExportContent {
    pub const ALL: [Self; 4] = [Self::Titles, Self::Synopses, Self::Text, Self::Notes];

    pub fn name(self) -> &'static str {
        match self {
            Self::Titles => "Titles",
            Self::Synopses => "Synopses",
            Self::Text => "Text",
            Self::Notes => "Notes",
        }
    }

    fn note(self, item: &Item) -> Option<&str> {
        match self {
            Self::Titles => None,
            Self::Synopses => item.synopsis.as_deref(),
            Self::Text => Some(item.text.as_str()),
            Self::Notes => item.notes.as_deref(),
        }
        .filter(|text| !text.is_empty())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportNotes {
    #[default]
    Text,
    Synopsis,
    Notes,
}

impl ImportNotes {
    pub const ALL: [Self; 3] = [Self::Text, Self::Synopsis, Self::Notes];

    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Synopsis => "Synopsis",
            Self::Notes => "Notes",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ImportOptions {
    pub notes: ImportNotes,
    pub headings_as_text: bool,
    pub wrap_in_folder: bool,
}

pub fn export(
    project: &Project,
    ids: &[Uuid],
    entire_binder: bool,
    content: ExportContent,
    destination: &Path,
) -> io::Result<()> {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"1.0\">\n    <head>\n        <title>",
    );
    escape(&mut xml, filename_stem(destination))?;
    writeln!(
        xml,
        "</title>\n        <dateCreated>{}</dateCreated>\n    </head>\n    <body>",
        export_date()
    )
    .expect("writing to a string");

    // Traverse Binder order. Once a selected root is emitted, its children
    // have already been exported as part of that outline.
    let mut pending: Vec<_> = project.items.iter().rev().collect();
    let mut selected: HashSet<_> = ids.iter().copied().collect();
    while let Some(item) = pending.pop() {
        if entire_binder || selected.remove(&item.id) {
            write_outline(&mut xml, item, content)?;
            if !entire_binder && !selected.is_empty() {
                let mut descendants: Vec<_> = item.children.iter().collect();
                while let Some(child) = descendants.pop() {
                    selected.remove(&child.id);
                    descendants.extend(&child.children);
                }
            }
        } else {
            pending.extend(item.children.iter().rev());
        }
    }
    if !entire_binder && !selected.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "An OPML export selection no longer exists.",
        ));
    }

    xml.push_str("    </body>\n</opml>");
    crate::writing::write_output(xml.as_bytes(), destination)
}

fn write_outline(xml: &mut String, item: &Item, content: ExportContent) -> io::Result<()> {
    let mut pending = vec![(item, 2, false)];
    while let Some((item, depth, closing)) = pending.pop() {
        for _ in 0..depth {
            xml.push_str("    ");
        }
        if closing {
            xml.push_str("</outline>\n");
            continue;
        }
        xml.push_str("<outline text=\"");
        escape(xml, &item.title)?;
        if let Some(note) = content.note(item) {
            xml.push_str("\" _note=\"");
            escape(xml, note)?;
        }
        if item.children.is_empty() {
            xml.push_str("\"/>\n");
        } else {
            xml.push_str("\">\n");
            pending.push((item, depth, true));
            pending.extend(
                item.children
                    .iter()
                    .rev()
                    .map(|child| (child, depth + 1, false)),
            );
        }
    }
    Ok(())
}

fn escape(xml: &mut String, text: &str) -> io::Result<()> {
    for character in text.chars() {
        match character {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\'' => xml.push_str("&apos;"),
            '\t'
            | '\n'
            | '\r'
            | '\u{20}'..='\u{d7ff}'
            | '\u{e000}'..='\u{fffd}'
            | '\u{10000}'..='\u{10ffff}' => xml.push(character),
            _ => return Err(invalid("OPML cannot represent an XML control character.")),
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn export_date() -> String {
    use objc2_foundation::{NSDate, NSDateFormatter, NSLocale, ns_string};

    objc2::rc::autoreleasepool(|_| {
        let formatter = NSDateFormatter::new();
        formatter.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(ns_string!(
            "en_US_POSIX"
        ))));
        formatter.setDateFormat(Some(ns_string!("yyyy-MM-dd HH:mm:ss Z")));
        formatter.stringFromDate(&NSDate::now()).to_string()
    })
}

#[cfg(not(target_os = "macos"))]
fn export_date() -> String {
    use std::time::UNIX_EPOCH;

    let seconds = UNIX_EPOCH.elapsed().unwrap_or_default().as_secs();
    // Compute the Gregorian date in UTC, with March as the first month.
    let shifted = seconds / 86_400 + 719_468;
    let era = shifted / 146_097;
    let era_day = shifted % 146_097;
    let era_year = (era_day - era_day / 1_460 + era_day / 36_524 - era_day / 146_096) / 365;
    let year_day = era_day - (365 * era_year + era_year / 4 - era_year / 100);
    let shifted_month = (5 * year_day + 2) / 153;
    let day = year_day - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12 + 1;
    let year = era_year + era * 400 + u64::from(month <= 2);
    let hour = seconds / 3_600 % 24;
    let minute = seconds / 60 % 60;
    let second = seconds % 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} +0000")
}

fn filename_stem(path: &Path) -> &str {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
}

pub fn import(path: &Path, options: ImportOptions) -> io::Result<Vec<Item>> {
    let source = std::fs::read_to_string(path)?;
    match Document::parse(&source) {
        Ok(document) => import_document(&document, path, options),
        Err(roxmltree::Error::UnclosedRootNode) => {
            let complete = close_truncated_outlines(source)?;
            let document = Document::parse(&complete).map_err(invalid)?;
            import_document(&document, path, options)
        }
        Err(error) => Err(invalid(error)),
    }
}

fn close_truncated_outlines(mut source: String) -> io::Result<String> {
    // Accept a complete prefix ending in an outline start/empty/end event.
    // Reparse the repaired XML to validate attributes, names and entity references.
    let mut reader = Reader::from_str(&source);
    let mut open = Vec::new();
    let mut ends_with_outline = false;
    loop {
        match reader.read_event().map_err(invalid)? {
            Event::Start(start) => {
                let name: &[u8] = match start.name().as_ref() {
                    b"opml" => b"opml",
                    b"body" => b"body",
                    b"outline" => b"outline",
                    _ => b"",
                };
                open.push(name);
                if open.len() > MAX_OUTLINE_DEPTH + 2 {
                    return Err(invalid("OPML has too many nested outlines."));
                }
                ends_with_outline = name == b"outline";
            }
            Event::Empty(element) => ends_with_outline = element.name().as_ref() == b"outline",
            Event::End(end) => {
                open.pop();
                ends_with_outline = end.name().as_ref() == b"outline";
            }
            Event::Text(text) if text.as_ref().iter().all(|byte| byte.is_ascii_whitespace()) => {}
            Event::DocType(_) => return Err(invalid("OPML document types are unsupported.")),
            Event::Eof => break,
            _ => ends_with_outline = false,
        }
    }
    if !ends_with_outline
        || !matches!(open.as_slice(), [b"opml", b"body", children @ ..]
            if children.iter().all(|name| *name == b"outline"))
    {
        return Err(invalid(roxmltree::Error::UnclosedRootNode));
    }

    let ends: String = open
        .iter()
        .rev()
        .map(|name| match *name {
            b"outline" => "</outline>",
            b"body" => "</body>",
            _ => "</opml>",
        })
        .collect();
    source.push_str(&ends);
    Ok(source)
}

fn import_document(
    document: &Document<'_>,
    path: &Path,
    options: ImportOptions,
) -> io::Result<Vec<Item>> {
    let root = document.root_element();
    if !root.has_tag_name("opml") {
        return Err(invalid("Expected an OPML root element."));
    }

    let mut head = None;
    let mut body = None;
    for child in root.children() {
        if child.is_text() && !child.text().unwrap_or_default().trim().is_empty() {
            return Err(invalid("Unexpected text under the OPML root."));
        }
        if !child.is_element() {
            continue;
        }
        if child.has_tag_name("head") && head.is_none() && body.is_none() {
            head = Some(child);
        } else if child.has_tag_name("body") && body.is_none() {
            body = Some(child);
        } else {
            return Err(invalid("Unexpected element under the OPML root."));
        }
    }
    let body = body.ok_or_else(|| invalid("OPML body is missing."))?;
    let date = head_text(head, "dateCreated")
        .filter(|date| !date.trim().is_empty())
        .map(ItemTimestamp::Imported);
    let items = read_outlines(body, options, date.as_ref(), 0)?;
    if options.wrap_in_folder {
        let title = head_text(head, "title")
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| filename_stem(path).to_owned());
        let mut folder = dated_item(title, Kind::Folder, date.as_ref());
        folder.children = items;
        Ok(vec![folder])
    } else {
        Ok(items)
    }
}

fn head_text(head: Option<Node<'_, '_>>, tag: &str) -> Option<String> {
    let node = head?.children().find(|node| node.has_tag_name(tag))?;
    Some(
        node.children()
            .filter(Node::is_text)
            .filter_map(|child| child.text())
            .collect(),
    )
}

fn read_outlines(
    node: Node<'_, '_>,
    options: ImportOptions,
    date: Option<&ItemTimestamp>,
    depth: usize,
) -> io::Result<Vec<Item>> {
    let mut items = Vec::new();
    for child in node.children() {
        if child.is_text() && !child.text().unwrap_or_default().trim().is_empty() {
            return Err(invalid("Unexpected text in the OPML outline."));
        }
        if !child.is_element() {
            continue;
        }
        if !child.has_tag_name("outline") {
            return Err(invalid("Expected an OPML outline element."));
        }
        if depth == MAX_OUTLINE_DEPTH {
            return Err(invalid("OPML has too many nested outlines."));
        }
        let children = read_outlines(child, options, date, depth + 1)?;
        let heading = child.attribute("text").unwrap_or_default();
        let note = child.attribute("_note").filter(|value| !value.is_empty());
        let kind = if !children.is_empty()
            && !options.headings_as_text
            && options.notes != ImportNotes::Text
        {
            Kind::Folder
        } else {
            Kind::Text
        };
        let title = if options.headings_as_text {
            ""
        } else {
            heading
        };
        let mut item = dated_item(title, kind, date);
        item.children = children;

        if options.headings_as_text {
            item.text = heading.to_owned();
            item.notes = note.map(str::to_owned);
        } else {
            match options.notes {
                ImportNotes::Text => item.text = note.unwrap_or_default().to_owned(),
                ImportNotes::Synopsis => item.synopsis = note.map(str::to_owned),
                ImportNotes::Notes => item.notes = note.map(str::to_owned),
            }
        }
        items.push(item);
    }
    Ok(items)
}

fn dated_item(title: impl Into<String>, kind: Kind, date: Option<&ItemTimestamp>) -> Item {
    let mut item = Item::new(title, kind);
    if let Some(date) = date {
        item.created_at = Some(date.clone());
        item.modified_at = Some(date.clone());
    }
    item
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("scribbler-opml-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn import(&self, xml: &str, options: ImportOptions) -> io::Result<Vec<Item>> {
            let path = self.0.join("Source.opml");
            fs::write(&path, xml).unwrap();
            import(&path, options)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn export_preserves_binder_order_and_deduplicates_selected_subtrees() {
        let fixture = Fixture::new();
        let path = fixture.0.join("Outline & More.opml");
        let mut project = Project::new("Project");
        let first = &mut project.items[0].children[0];
        first.title = "<First> \"é\"".into();
        first.text = "First & second\nThird".into();
        first.children.push(Item::new("Child", Kind::Text));
        let first_id = first.id;
        let child_id = first.children[0].id;
        let research_id = project.items[1].id;
        project.items[2]
            .children
            .push(Item::new("Deleted", Kind::Text));

        export(
            &project,
            &[research_id, child_id, first_id, research_id],
            false,
            ExportContent::Text,
            &path,
        )
        .unwrap();

        let xml = fs::read_to_string(&path).unwrap();
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
        assert!(xml.ends_with("\n</opml>"));
        assert!(xml.contains("<title>Outline &amp; More</title>"));
        assert!(xml.contains(
            "        <outline text=\"&lt;First&gt; &quot;é&quot;\" _note=\"First &amp; second\nThird\">"
        ));
        let imported = import(&path, ImportOptions::default()).unwrap();
        assert_eq!(imported.len(), 2);
        assert_eq!(imported[0].title, "<First> \"é\"");
        assert_eq!(imported[0].text, "First & second Third");
        assert_eq!(imported[0].children[0].title, "Child");
        assert_eq!(imported[1].title, "Research");

        export(&project, &[], true, ExportContent::Titles, &path).unwrap();
        let imported = import(&path, ImportOptions::default()).unwrap();
        let titles: Vec<_> = imported.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["Draft", "Research", "Trash"]);
        assert_eq!(imported[2].children[0].title, "Deleted");
        assert!(imported[0].children[0].text.is_empty());
    }

    #[test]
    fn import_routes_notes_decodes_references_and_preserves_tree() {
        let fixture = Fixture::new();
        let xml = r#"<?xml version="1.0"?>
<opml version="2.0">
    <head><title>Résumé &amp; Plan</title><dateCreated>2004-03-03 12:00:00 -0700</dateCreated></head>
    <body>
        <outline text='A &quot;title&quot;' _note="one&#10;two
three &amp; &apos;four&apos;">
            <outline text="" note="ignored"/>
            <outline/>
        </outline>
        <outline text="Last" _note="The End"/>
    </body>
</opml>"#;
        let expected_note = "one\ntwo three & 'four'";
        for notes in ImportNotes::ALL {
            let imported = fixture
                .import(
                    xml,
                    ImportOptions {
                        notes,
                        wrap_in_folder: true,
                        ..ImportOptions::default()
                    },
                )
                .unwrap();
            let folder = &imported[0];
            let first = &folder.children[0];
            assert_eq!(folder.title, "Résumé & Plan");
            assert_eq!(folder.kind, Kind::Folder);
            assert_eq!(first.title, "A \"title\"");
            assert_eq!(first.children[0].title, "");
            assert_eq!(first.children[1].title, "");
            assert_eq!(first.children[0].notes, None);
            assert_eq!(first.children[0].synopsis, None);
            assert!(first.children[0].text.is_empty());
            assert_ne!(first.children[0].id, first.children[1].id);
            assert_eq!(folder.children[1].title, "Last");
            assert_eq!(first.created_at, folder.created_at);
            assert_eq!(first.modified_at, first.created_at);
            assert_eq!(
                first.created_at,
                Some(ItemTimestamp::Imported("2004-03-03 12:00:00 -0700".into()))
            );
            match notes {
                ImportNotes::Text => {
                    assert_eq!(first.kind, Kind::Text);
                    assert_eq!(first.text, expected_note);
                }
                ImportNotes::Synopsis => {
                    assert_eq!(first.kind, Kind::Folder);
                    assert_eq!(first.synopsis.as_deref(), Some(expected_note));
                }
                ImportNotes::Notes => {
                    assert_eq!(first.kind, Kind::Folder);
                    assert_eq!(first.notes.as_deref(), Some(expected_note));
                }
            }
        }

        let imported = fixture
            .import(
                xml,
                ImportOptions {
                    notes: ImportNotes::Synopsis,
                    headings_as_text: true,
                    ..ImportOptions::default()
                },
            )
            .unwrap();
        assert_eq!(imported[0].title, "");
        assert_eq!(imported[0].kind, Kind::Text);
        assert_eq!(imported[0].text, "A \"title\"");
        assert_eq!(imported[0].notes.as_deref(), Some(expected_note));
    }

    #[test]
    fn recovers_complete_outline_prefix_at_end_of_file() {
        let fixture = Fixture::new();
        let options = ImportOptions {
            wrap_in_folder: true,
            ..ImportOptions::default()
        };
        let imports = fixture
            .import(
                r#"<opml version="1.0"><head/><body><outline text="Parent"><outline text="First"/><outline text="Last">"#,
                options,
            )
            .unwrap();
        assert_eq!(imports[0].title, "Source");
        assert_eq!(imports[0].children[0].children[1].title, "Last");
        assert!(imports[0].children[0].created_at.is_some());
    }

    #[test]
    fn rejects_malformed_xml_and_excessive_nesting() {
        let fixture = Fixture::new();
        for xml in [
            r#"<opml><body><outline text="unfinished"#,
            r#"<opml><body><outline text="one" text="two">"#,
            r#"<opml><body><outline text="one"><unknown/>"#,
            r#"<opml><head><outline text="one">"#,
            r#"<opml><body><outline>&unknown;</outline></body></opml>"#,
            r#"<!DOCTYPE opml SYSTEM "unsupported"><opml><body/></opml>"#,
            r#"<opml><body><outline></body></opml>"#,
        ] {
            let error = fixture.import(xml, ImportOptions::default()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{xml}");
        }

        let mut too_deep = format!("<opml><body>{}", "<outline>".repeat(MAX_OUTLINE_DEPTH + 1));
        assert!(fixture.import(&too_deep, ImportOptions::default()).is_err());
        too_deep.push_str(&"</outline>".repeat(MAX_OUTLINE_DEPTH + 1));
        too_deep.push_str("</body></opml>");
        assert!(fixture.import(&too_deep, ImportOptions::default()).is_err());
    }
}
