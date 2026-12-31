use crate::{
    compile::{CompileFormat, CompilePreset, CompileSection, CompileSectionRole, CompileSettings},
    organization::ReferenceTarget,
    project::{Item, Kind, Project},
    rich_text::{AnnotationKind, RichText},
};
use roxmltree::{Document, Node};
use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
    process::Command,
};

const ROWS: [[&str; 3]; 2] = [
    ["CellBinder", "CellWeb", "PlainNeighbor"],
    ["CellNote", "CellOmittedTarget", "PlainLast"],
];
const CELL_URL: &str = "https://example.test/cell";
const BODY_URL: &str = "https://example.test/body";
const CELL_COMMENT: &str = "CellCommentBody";
const BODY_COMMENT: &str = "BodyCommentBody";
const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn range(text: &str, label: &str) -> Range<usize> {
    let start = text.find(label).unwrap();
    start..start + label.len()
}

fn fixture(stitched: bool) -> Project {
    let mut project = Project::new("Table Compile");
    let mut target = Item::new("Destination", Kind::Text);
    target.text = "Destination text".into();
    let omitted = Item::new("Excluded", Kind::Text);
    let source = &mut project.items[0].children[0];
    source.text = "Before\nBodyBinder BodyWeb BodyNote\nAfter".into();
    let mut rich = RichText::default();
    for (label, destination) in [
        ("BodyBinder", ReferenceTarget::Item(target.id)),
        ("BodyWeb", ReferenceTarget::External(BODY_URL.into())),
    ] {
        assert!(rich.set_link(&source.text, range(&source.text, label), destination));
    }
    rich.add_annotation(
        &source.text,
        range(&source.text, "BodyNote"),
        AnnotationKind::Comment,
        BODY_COMMENT,
    )
    .unwrap();

    let mut table = rich
        .insert_table_at(
            &source.text,
            "Before\n".len(),
            if stitched { 1 } else { 2 },
            3,
        )
        .unwrap();
    for (row, labels) in ROWS.iter().enumerate() {
        if stitched && row == 1 {
            table = rich
                .insert_table_at(&source.text, "Before\n".len(), 1, 3)
                .unwrap();
        }
        let table = rich.table_mut(table).unwrap();
        let table_row = if stitched { 0 } else { row };
        for (column, &label) in labels.iter().enumerate() {
            assert!(table.set_cell(table_row, column, label));
            let mut cell = RichText::default();
            let destination = match label {
                "CellBinder" => Some(ReferenceTarget::Item(target.id)),
                "CellWeb" => Some(ReferenceTarget::External(CELL_URL.into())),
                "CellOmittedTarget" => Some(ReferenceTarget::Item(omitted.id)),
                "CellNote" => {
                    cell.add_annotation(
                        label,
                        0..label.len(),
                        AnnotationKind::Comment,
                        CELL_COMMENT,
                    )
                    .unwrap();
                    None
                }
                _ => None,
            };
            if let Some(destination) = destination {
                assert!(cell.set_link(label, 0..label.len(), destination));
            }
            if cell != RichText::default() {
                assert!(table.set_cell_formatting(table_row, column, cell));
            }
        }
    }
    source.rich_text = Some(rich);
    project.items[0].children.extend([target, omitted]);
    project
}

fn archive_part(path: &Path, entry: &str) -> Option<String> {
    let output = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(path)
        .arg(entry)
        .output()
        .unwrap();
    match output.status.code() {
        Some(0) => Some(String::from_utf8(output.stdout).unwrap()),
        Some(11) => None,
        _ => panic!("unzip failed: {}", String::from_utf8_lossy(&output.stderr)),
    }
}

fn text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(|child| child.has_tag_name("t"))
        .filter_map(|child| child.text())
        .collect()
}

fn check_docx(path: &Path, include_comments: bool, include_links: bool) {
    let xml = archive_part(path, "word/document.xml").unwrap();
    let doc = Document::parse(&xml).unwrap();
    let tables: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name("tbl"))
        .collect();
    assert_eq!(tables.len(), 1);
    let cells: Vec<_> = tables[0]
        .descendants()
        .filter(|n| n.has_tag_name("tc"))
        .collect();
    assert_eq!(
        cells.iter().map(|&cell| text(cell)).collect::<Vec<_>>(),
        ROWS.into_iter().flatten().collect::<Vec<_>>()
    );

    let links: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name("hyperlink"))
        .collect();
    assert_eq!(links.len(), if include_links { 4 } else { 0 });
    assert!(
        doc.descendants().any(|n| n.has_tag_name("bookmarkStart")
            && n.attribute((WORD, "name")) == Some("Destination"))
    );
    if include_links {
        let rels = archive_part(path, "word/_rels/document.xml.rels").unwrap();
        let rels = Document::parse(&rels).unwrap();
        for (label, url) in [
            ("CellBinder", None),
            ("CellWeb", Some(CELL_URL)),
            ("BodyBinder", None),
            ("BodyWeb", Some(BODY_URL)),
        ] {
            let link = links.iter().find(|&&link| text(link) == label).unwrap();
            assert_eq!(
                link.ancestors().any(|n| n.has_tag_name("tc")),
                label.starts_with("Cell")
            );
            if let Some(url) = url {
                let id = link.attribute((REL, "id")).unwrap();
                assert!(rels.descendants().any(|n| n.attribute("Id") == Some(id)
                    && n.attribute("Target") == Some(url)
                    && n.attribute("TargetMode") == Some("External")));
            } else {
                assert_eq!(link.attribute((WORD, "anchor")), Some("Destination"));
            }
        }
    }

    let comments = archive_part(path, "word/comments.xml");
    assert_eq!(comments.is_some(), include_comments);
    for marker in ["commentRangeStart", "commentRangeEnd", "commentReference"] {
        assert_eq!(
            doc.descendants().filter(|n| n.has_tag_name(marker)).count(),
            if include_comments { 2 } else { 0 }
        );
    }
    if let Some(comments) = comments {
        let comments = Document::parse(&comments).unwrap();
        let mut ids = Vec::new();
        for (container, comment, label) in [
            (cells[3], CELL_COMMENT, "CellNote"),
            (
                doc.descendants()
                    .find(|n| n.has_tag_name("p") && text(*n) == "BodyBinder BodyWeb BodyNote")
                    .unwrap(),
                BODY_COMMENT,
                "BodyNote",
            ),
        ] {
            let find = |marker| {
                container
                    .descendants()
                    .find(|n| n.has_tag_name(marker))
                    .unwrap()
            };
            let start = find("commentRangeStart");
            let end = find("commentRangeEnd");
            let reference = find("commentReference");
            let id = start.attribute((WORD, "id")).unwrap();
            assert_eq!(end.attribute((WORD, "id")), Some(id));
            assert_eq!(reference.attribute((WORD, "id")), Some(id));
            let start_offset = start.range().end;
            let end_offset = end.range().start;
            let anchored: String = container
                .descendants()
                .filter(|n| n.has_tag_name("t"))
                .filter(|n| n.range().start >= start_offset && n.range().end <= end_offset)
                .filter_map(|n| n.text())
                .collect();
            assert_eq!(anchored, label);
            let record = comments
                .descendants()
                .find(|n| n.has_tag_name("comment") && n.attribute((WORD, "id")) == Some(id))
                .unwrap();
            assert_eq!(text(record), comment);
            ids.push(id);
        }
        assert_ne!(ids[0], ids[1]);
    }
}

fn check_rtf(path: &Path, include_comments: bool, include_links: bool) {
    let output = fs::read_to_string(path).unwrap();
    let rows: Vec<_> = output
        .split(r"\trowd")
        .skip(1)
        .map(|row| row.split_once(r"\row").unwrap().0)
        .collect();
    assert_eq!(rows.len(), ROWS.len());
    for (row, labels) in rows.iter().zip(ROWS) {
        assert_eq!(row.matches(r"\cellx").count(), labels.len());
        assert_eq!(row.matches(r"\cell ").count(), labels.len());
        for (cell, label) in row.split(r"\cell ").zip(labels) {
            assert!(cell.contains(label));
            let expected = match label {
                "CellBinder" if include_links => Some(r#"HYPERLINK \\l "Destination""#),
                "CellWeb" if include_links => Some(r#"HYPERLINK "https://example.test/cell""#),
                _ => None,
            };
            assert_eq!(cell.contains("HYPERLINK"), expected.is_some());
            if let Some(expected) = expected {
                assert!(cell.contains(expected), "{cell:?}");
            }
            assert_eq!(
                cell.contains(CELL_COMMENT),
                include_comments && label == "CellNote"
            );
        }
    }
    assert!(output.contains(r"{\*\bkmkstart Destination}"));
    assert_eq!(
        output.matches("HYPERLINK").count(),
        if include_links { 4 } else { 0 }
    );
    assert_eq!(
        output.matches(r#"HYPERLINK \\l "Destination""#).count(),
        if include_links { 2 } else { 0 }
    );
    assert_eq!(output.contains(BODY_URL), include_links);
    assert_eq!(output.contains(BODY_COMMENT), include_comments);
    assert_eq!(
        output.matches(r"\atrfstart").count(),
        if include_comments { 2 } else { 0 }
    );
    if include_comments {
        for (label, comment, id) in [("BodyNote", BODY_COMMENT, 1), ("CellNote", CELL_COMMENT, 2)] {
            let start = output.find(&format!(r"{{\*\atrfstart {id}}}")).unwrap();
            let end = output.find(&format!(r"{{\*\atrfend {id}}}")).unwrap();
            assert!(output[start..end].contains(label));
            assert!(
                output[end..].starts_with(&format!(
                    r"{{\*\atrfend {id}}}\chatn{{\*\annotation{{\*\atnref {id}}}\pard\plain\f0\fs20 {comment}}}",
                )),
                "{}",
                &output[end..]
            );
        }
    }
}

struct OutputDir {
    path: PathBuf,
    retain: bool,
}

impl OutputDir {
    fn new() -> Self {
        let retain_root = std::env::var_os("SCRIBBLER_TNI_ARTIFACT_DIR").map(PathBuf::from);
        let root = retain_root.clone().unwrap_or_else(std::env::temp_dir);
        let path = root.join(format!(
            "scribbler-tni-cell-exports-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir(&path).unwrap();
        let retain = retain_root.is_some();
        if retain {
            println!("Retained cell Compile artifacts in {}", path.display());
        }
        Self { path, retain }
    }
}

impl Drop for OutputDir {
    fn drop(&mut self) {
        if !self.retain {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[test]
fn tni_t05_editable_exports_keep_cell_associations_and_apply_output_controls() {
    let output = OutputDir::new();
    for (name, stitch, comments, links) in [
        ("comments-included", false, true, true),
        ("comments-omitted", false, false, true),
        ("links-omitted", false, true, false),
        ("stitched", true, true, true),
    ] {
        let project = fixture(stitch);
        for (format, extension) in [(CompileFormat::Docx, "docx"), (CompileFormat::Rtf, "rtf")] {
            let mut settings = CompileSettings {
                format,
                ..CompileSettings::default()
            };
            settings.set_preset(CompilePreset::Default);
            settings.table_options.stitch = stitch;
            settings.omit_comments = !comments;
            settings.remove_hyperlinks = !links;
            let path = output.path.join(format!("{name}.{extension}"));
            settings
                .export_word_processing_with_author_defaults(
                    &project,
                    project.items[0]
                        .children
                        .iter()
                        .take(2)
                        .map(|item| CompileSection {
                            item,
                            role: CompileSectionRole::MainText,
                        }),
                    "Table Compile",
                    None,
                    &path,
                )
                .unwrap();
            if format == CompileFormat::Docx {
                check_docx(&path, comments, links);
            } else {
                check_rtf(&path, comments, links);
            }
        }
    }
}
