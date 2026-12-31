use super::document_with_styles;
use crate::{
    compile::word_processing::{Link, Section},
    pdf_proof::Destination,
    project::{Item, Kind, Project},
    rich_text::{AnnotationKind, FormatSpan, RichText},
};
use std::{collections::HashSet, io, path::Path};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CommentExportOptions {
    pub include_titles: bool,
    pub include_source_links: bool,
}

/// Writes a note-only RTF. An empty scope leaves the destination untouched.
pub fn write_comments_and_annotations(
    project: &Project,
    selection: Option<&[Uuid]>,
    options: CommentExportOptions,
    project_path: Option<&Path>,
    destination: &Path,
) -> io::Result<bool> {
    let Some(output) = render(project, selection, options, project_path)? else {
        return Ok(false);
    };
    if let Some(project_path) = project_path.and_then(|path| path.canonicalize().ok())
        && destination
            .canonicalize()
            .is_ok_and(|path| path == project_path)
    {
        return Err(io::Error::other(
            "Choose a location outside the source project.",
        ));
    }
    crate::writing::write_output(output.as_bytes(), destination)?;
    Ok(true)
}

struct Note<'a> {
    kind: AnnotationKind,
    body: &'a str,
    spans: &'a [FormatSpan],
    start: usize,
}

fn collect_notes<'a>(text: &'a str, rich: &'a RichText, notes: &mut Vec<Note<'a>>) {
    let mut annotations: Vec<_> = rich.annotations().iter().collect();
    annotations.sort_by_key(|note| note.range.start);
    notes.extend(annotations.into_iter().filter_map(|annotation| {
        let source = text.get(annotation.range.clone())?;
        let (body, spans, start) = match annotation.kind {
            AnnotationKind::InlineAnnotation => (source, rich.spans(), annotation.range.start),
            AnnotationKind::Comment if !annotation.body_missing => (
                annotation.body.as_str(),
                annotation
                    .comment_details
                    .as_ref()
                    .map_or(&[][..], |details| details.emphasis.as_slice()),
                0,
            ),
            _ => return None,
        };
        (!body.trim().is_empty()).then_some(Note {
            kind: annotation.kind,
            body,
            spans,
            start,
        })
    }));
}

fn item_notes(item: &Item) -> Vec<Note<'_>> {
    let mut notes = Vec::new();
    if let Some(rich) = &item.rich_text {
        collect_notes(&item.text, rich, &mut notes);
        for table in rich.tables() {
            for (_, _, text, cell) in table.formatted_cells() {
                collect_notes(text, cell, &mut notes);
            }
        }
    }
    notes.sort_by_key(|note| note.kind != AnnotationKind::InlineAnnotation);
    notes
}

fn documents_with_notes<'a>(
    items: &'a [Item],
    selected: Option<&HashSet<Uuid>>,
    groups: &mut Vec<(&'a Item, Vec<Note<'a>>)>,
) {
    for item in items.iter().filter(|item| item.kind != Kind::Trash) {
        if matches!(item.kind, Kind::Text | Kind::Folder)
            && selected.is_none_or(|ids| ids.contains(&item.id))
        {
            let notes = item_notes(item);
            if !notes.is_empty() {
                groups.push((item, notes));
            }
        }
        documents_with_notes(&item.children, selected, groups);
    }
}

fn render(
    project: &Project,
    selection: Option<&[Uuid]>,
    options: CommentExportOptions,
    project_path: Option<&Path>,
) -> io::Result<Option<String>> {
    let selected = selection.map(|ids| ids.iter().copied().collect());
    let mut groups = Vec::new();
    documents_with_notes(&project.items, selected.as_ref(), &mut groups);
    if groups.is_empty() {
        return Ok(None);
    }
    let addresses = if options.include_source_links {
        source_links(project, project_path, &groups)?
    } else {
        Vec::new()
    };

    let mut text = String::new();
    let mut spans = Vec::new();
    let mut links = Vec::new();
    for (index, (item, notes)) in groups.into_iter().enumerate() {
        let address = addresses.get(index).map(String::as_str);
        if let Some(label) = options
            .include_titles
            .then_some(item.title.as_str())
            .filter(|title| !title.trim().is_empty())
            .or(address)
        {
            let range = append_paragraph(&mut text, label);
            if let Some(href) = address {
                links.push(Link { range, href });
            }
        }
        for note in notes {
            let range = append_paragraph(&mut text, note.body);
            let end = note.start + note.body.len();
            spans.extend(note.spans.iter().filter_map(|span| {
                let start = span.range.start.max(note.start) - note.start;
                let finish = span.range.end.min(end).checked_sub(note.start)?;
                note.body
                    .get(start..finish)
                    .filter(|text| !text.is_empty())?;
                Some(FormatSpan {
                    range: (range.start + start)..(range.start + finish),
                    format: span.format.clone(),
                })
            }));
        }
    }
    let section = Section {
        spans: &spans,
        links: &links,
        ..Section::plain(&text)
    };
    Ok(Some(document_with_styles(
        &[section],
        &[],
        None,
        false,
        None,
        None,
        false,
    )))
}

fn append_paragraph(text: &mut String, paragraph: &str) -> std::ops::Range<usize> {
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    let start = text.len();
    text.push_str(paragraph);
    start..text.len()
}

fn source_links(
    project: &Project,
    path: Option<&Path>,
    groups: &[(&Item, Vec<Note<'_>>)],
) -> io::Result<Vec<String>> {
    let save_first = || io::Error::other("Save this project before exporting source links.");
    let path = path
        .and_then(|path| path.canonicalize().ok())
        .filter(|path| path.is_file())
        .ok_or_else(save_first)?;
    let (saved, upgrade) = Project::read_with_format(&path).map_err(|_| save_first())?;
    if upgrade || saved.id != project.id {
        return Err(save_first());
    }
    groups
        .iter()
        .map(|(item, _)| {
            let destination = Destination {
                path: path.clone(),
                project: project.id,
                item: item.id,
            };
            if destination.item_in(&saved).is_none() {
                return Err(save_first());
            }
            destination.url()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("scribbler-comments-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn document(title: &str, annotation: &str, comment: &str) -> Item {
        let mut item = Item::new(title, Kind::Text);
        item.text = format!("Manuscript anchor {annotation} inlinefootnote");
        let mut rich = RichText::default();
        rich.add_annotation(&item.text, 11..17, AnnotationKind::Comment, comment)
            .unwrap();
        rich.add_annotation(
            &item.text,
            18..18 + annotation.len(),
            AnnotationKind::InlineAnnotation,
            "",
        )
        .unwrap();
        rich.add_annotation(
            &item.text,
            11..17,
            AnnotationKind::Footnote,
            "Linked footnote",
        )
        .unwrap();
        rich.add_annotation(
            &item.text,
            19 + annotation.len()..item.text.len(),
            AnnotationKind::InlineFootnote,
            "",
        )
        .unwrap();
        item.rich_text = Some(rich);
        item
    }

    fn project() -> Project {
        let mut project = Project::new("Witness");
        let mut parent = document("Same title", "Annotation one", "Comment one");
        parent
            .children
            .push(document("Same title", "Annotation two", "Comment two"));
        project.items[0].children = vec![parent];
        project.items[2]
            .children
            .push(document("Trashed", "Trash annotation", "Trash comment"));
        project
    }

    #[test]
    fn eca_01_whole_binder_outputs_only_notes_in_document_order() {
        let project = project();
        let output = render(&project, None, CommentExportOptions::default(), None)
            .unwrap()
            .unwrap();
        let mut offset = 0;
        for note in [
            "Annotation one",
            "Comment one",
            "Annotation two",
            "Comment two",
        ] {
            offset += output[offset..].find(note).unwrap() + note.len();
        }
        for excluded in ["Manuscript", "anchor", "footnote", "Trash", "Same title"] {
            assert!(!output.contains(excluded));
        }

        #[cfg(target_os = "macos")]
        {
            let directory = TestDirectory::new();
            let path = directory.0.join("Notes.rtf");
            fs::write(&path, output).unwrap();
            let decoded = std::process::Command::new("/usr/bin/textutil")
                .args(["-convert", "txt", "-stdout"])
                .arg(path)
                .output()
                .unwrap();
            assert!(decoded.status.success());
            assert_eq!(
                String::from_utf8(decoded.stdout).unwrap().trim_end(),
                "Annotation one\n\nComment one\n\nAnnotation two\n\nComment two"
            );
        }
    }

    #[test]
    fn eca_02_selected_parent_exports_only_its_notes() {
        let project = project();
        let parent = project.items[0].children[0].id;
        let output = render(
            &project,
            Some(&[parent]),
            CommentExportOptions::default(),
            None,
        )
        .unwrap()
        .unwrap();
        assert!(output.contains("Annotation one"));
        assert!(output.contains("Comment one"));
        assert!(!output.contains("Annotation two"));
        assert!(!output.contains("Comment two"));
    }

    #[test]
    fn eca_03_title_and_link_options_preserve_duplicate_identities() {
        let project = project();
        let directory = TestDirectory::new();
        let path = directory.0.join("Witness project.scbr");
        project.write(&path).unwrap();
        let path = path.canonicalize().unwrap();
        let parent = &project.items[0].children[0];
        let child = &parent.children[0];
        for include_titles in [false, true] {
            for include_source_links in [false, true] {
                let output = render(
                    &project,
                    None,
                    CommentExportOptions {
                        include_titles,
                        include_source_links,
                    },
                    Some(&path),
                )
                .unwrap()
                .unwrap();
                assert_eq!(
                    output.matches("Same title").count(),
                    if include_titles { 2 } else { 0 }
                );
                for item in [parent, child] {
                    let destination = Destination {
                        path: path.clone(),
                        project: project.id,
                        item: item.id,
                    };
                    let url = destination.url().unwrap();
                    let appearances = match (include_source_links, include_titles) {
                        (false, _) => 0,
                        (true, true) => 1,
                        (true, false) => 2,
                    };
                    assert_eq!(output.matches(&url).count(), appearances);
                    let resolved = Destination::parse(&url).unwrap();
                    assert_eq!(
                        resolved.item_in(&resolved.read_project().unwrap().0),
                        Some(item.id)
                    );
                }
            }
        }
    }

    #[test]
    fn eca_04_empty_failure_and_retry_keep_existing_files_intact() {
        let project = project();
        let directory = TestDirectory::new();
        let destination = directory.0.join("Export.rtf");
        let options = CommentExportOptions::default();
        assert!(
            !write_comments_and_annotations(&project, Some(&[]), options, None, &destination)
                .unwrap()
        );
        assert!(!destination.exists());
        std::fs::create_dir(&destination).unwrap();
        let existing = destination.join("preserved.rtf");
        std::fs::write(&existing, b"preserved").unwrap();
        assert!(
            write_comments_and_annotations(&project, None, options, None, &destination).is_err()
        );
        assert_eq!(std::fs::read(&existing).unwrap(), b"preserved");
        assert_eq!(std::fs::read_dir(&directory.0).unwrap().count(), 1);
        let retry = directory.0.join("Retry.rtf");
        assert!(write_comments_and_annotations(&project, None, options, None, &retry).unwrap());
        assert!(
            std::fs::read_to_string(retry)
                .unwrap()
                .contains("Annotation one")
        );
    }
}
