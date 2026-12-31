use crate::{
    compile::{CompileFormat, CompilePreset, CompileSection, CompileSectionRole, CompileSettings},
    project::{Item, Kind, Project},
    rich_text::{
        CharacterFormat, FontFormat, FormatChange, ParagraphAlignment, ParagraphFormat, RichText,
        Table, TextColor,
    },
};
use roxmltree::{Document, Node};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

struct FixtureDir(PathBuf);

impl FixtureDir {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("scribbler-docx-table-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn settings() -> CompileSettings {
    let mut settings = CompileSettings {
        format: CompileFormat::Docx,
        ..Default::default()
    };
    settings.set_preset(CompilePreset::Default);
    settings
}

fn export(settings: &CompileSettings, project: &Project, path: &Path) -> io::Result<()> {
    settings.export_word_processing_with_author_defaults(
        project,
        [CompileSection {
            item: &project.items[0].children[0],
            role: CompileSectionRole::MainText,
        }]
        .into_iter(),
        "Fixture",
        None,
        path,
    )
}

fn body_xml(path: &Path) -> String {
    let output = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(path)
        .arg("word/document.xml")
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn children<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Vec<Node<'a, 'input>> {
    node.children()
        .filter(|node| node.has_tag_name(name))
        .collect()
}

fn text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(|node| node.has_tag_name("t"))
        .filter_map(|node| node.text())
        .collect()
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute((super::WORD, name))
}

fn body<'a, 'input>(document: &'a Document<'input>) -> Node<'a, 'input> {
    document.root_element().first_element_child().unwrap()
}

fn styled_cell(table: &mut Table) {
    let text = "Café 🦊\n\nLast";
    assert!(table.set_cell(0, 0, text));
    let mut rich = RichText::default();
    let first = "Café 🦊".len();
    rich.apply(
        text,
        0..first,
        FormatChange::Set(CharacterFormat {
            bold: true,
            italic: true,
            foreground: Some(TextColor::rgb(0x12, 0x36, 0xA0)),
            ..CharacterFormat::default()
        }),
    );
    rich.apply_font(
        text,
        0..first,
        FontFormat {
            family: "Geneva".into(),
            half_points: 32,
        },
    );
    rich.apply_paragraph_style(
        0,
        ParagraphFormat {
            alignment: ParagraphAlignment::Center,
            space_after_twips: 180,
            ..ParagraphFormat::default()
        },
    );
    rich.apply_paragraph_style(
        first + 2,
        ParagraphFormat {
            alignment: ParagraphAlignment::Right,
            space_before_twips: 100,
            ..ParagraphFormat::default()
        },
    );
    assert!(table.set_cell_formatting(0, 0, rich));
}

#[test]
fn ste_t01_docx_preserves_anchors_and_cell_styles() {
    let dir = FixtureDir::new();
    let mut project = Project::new("Fixture");
    let item = &mut project.items[0].children[0];
    item.text = "Before table\nAfter table\nFinal paragraph".into();
    let mut rich = RichText::default();
    // Insert the later table first to exercise source ordering.
    let final_anchor = item.text.find("Final").unwrap();
    let second = rich
        .insert_table_at(&item.text, final_anchor, 1, 1)
        .unwrap();
    rich.table_mut(second)
        .unwrap()
        .set_cell(0, 0, "Separate table");
    let anchor = item.text.find('\n').unwrap();
    let first = rich.insert_table_at(&item.text, anchor, 3, 3).unwrap();
    let grid = rich.table_mut(first).unwrap();
    styled_cell(grid);
    grid.set_cell(2, 2, "Neighbor");
    item.rich_text = Some(rich);
    let mut excluded = Item::new("Excluded", Kind::Text);
    let mut rich = RichText::default();
    let table = rich.insert_table(1, 1).unwrap();
    rich.table_mut(table)
        .unwrap()
        .set_cell(0, 0, "Excluded table");
    excluded.rich_text = Some(rich);
    project.items[0].children.push(excluded);

    let source = project.clone();
    let path = dir.0.join("output.docx");
    export(&settings(), &project, &path).unwrap();
    assert_eq!(project, source);
    let xml = body_xml(&path);
    let document = Document::parse(&xml).unwrap();
    let blocks: Vec<_> = body(&document)
        .children()
        .filter(|node| node.has_tag_name("p") || node.has_tag_name("tbl"))
        .map(|node| (node.tag_name().name(), text(node)))
        .collect();
    assert_eq!(
        blocks,
        [
            ("p", "Before table".into()),
            ("tbl", "Café 🦊LastNeighbor".into()),
            ("p", "After table".into()),
            ("tbl", "Separate table".into()),
            ("p", "Final paragraph".into()),
        ]
    );
    let table = children(body(&document), "tbl")[0];
    let rows = children(table, "tr");
    assert_eq!(rows.len(), 3);
    let cells = children(rows[0], "tc");
    assert_eq!(cells.len(), 3);
    let paragraphs = children(cells[0], "p");
    assert_eq!(
        paragraphs.iter().copied().map(text).collect::<Vec<_>>(),
        ["Café 🦊", "", "Last"]
    );
    for (paragraph, alignment, spacing, value) in [
        (paragraphs[0], "center", "after", "180"),
        (paragraphs[2], "right", "before", "100"),
    ] {
        let properties = children(paragraph, "pPr")[0];
        assert_eq!(attr(children(properties, "jc")[0], "val"), Some(alignment));
        assert_eq!(
            attr(children(properties, "spacing")[0], spacing),
            Some(value)
        );
    }
    assert_eq!(children(cells[1], "p").len(), 1);
    assert_eq!(text(cells[1]), "");
    let properties = paragraphs[0]
        .descendants()
        .find(|node| node.has_tag_name("rPr"))
        .unwrap();
    for tag in ["b", "i"] {
        assert_eq!(children(properties, tag).len(), 1);
    }
    assert_eq!(
        attr(children(properties, "rFonts")[0], "ascii"),
        Some("Geneva")
    );
    assert_eq!(attr(children(properties, "sz")[0], "val"), Some("32"));
    assert_eq!(
        attr(children(properties, "color")[0], "val"),
        Some("1236A0")
    );
}

fn merged_project(height: usize, width: usize) -> Project {
    let mut project = Project::new("Merged table");
    let item = &mut project.items[0].children[0];
    item.text = "Before\nAfter".into();
    let mut rich = RichText::default();
    let id = rich.insert_table_at(&item.text, 7, 3, 3).unwrap();
    let table = rich.table_mut(id).unwrap();
    for row in 0..3 {
        for column in 0..3 {
            table.set_cell(row, column, format!("[{row},{column}]"));
        }
    }
    let occupied = (0..height)
        .flat_map(|row| (0..width).map(move |column| (row, column)))
        .collect::<Vec<_>>();
    assert_eq!(table.merge_cells(&occupied), Some((0, 0)));
    let origin = format!("{}\nSoft\nBreak", table.rows()[0][0]);
    table.set_cell(0, 0, &origin);
    let mut cell_rich = RichText::default();
    assert!(cell_rich.mark_soft_break(&origin, origin.rfind('\n').unwrap()));
    assert!(table.set_cell_formatting(0, 0, cell_rich));
    item.rich_text = Some(rich);
    project
}

fn check_merge(path: &Path, height: usize, width: usize) {
    let xml = body_xml(path);
    let document = Document::parse(&xml).unwrap();
    let table = children(body(&document), "tbl")[0];
    assert_eq!(children(children(table, "tblGrid")[0], "gridCol").len(), 3);
    let rows = children(table, "tr");
    assert_eq!(rows.len(), 3);
    for (row, element) in rows.into_iter().enumerate() {
        let cells = children(element, "tc");
        assert_eq!(cells.len(), if row < height { 4 - width } else { 3 });
        for (cell, node) in cells.into_iter().enumerate() {
            if row < height && cell == 0 {
                let properties = children(node, "tcPr")[0];
                let horizontal = children(properties, "gridSpan");
                assert_eq!(
                    horizontal.first().and_then(|&node| attr(node, "val")),
                    if width == 1 {
                        None
                    } else {
                        Some(if width == 2 { "2" } else { "3" })
                    }
                );
                let vertical = children(properties, "vMerge");
                assert_eq!(vertical.len(), usize::from(height > 1));
                if row == 0 {
                    if height > 1 {
                        assert_eq!(attr(vertical[0], "val"), Some("restart"));
                    }
                    let paragraphs = children(node, "p");
                    let expected = (0..height)
                        .flat_map(|row| (0..width).map(move |column| format!("[{row},{column}]")))
                        .chain(["SoftBreak".into()])
                        .collect::<Vec<_>>();
                    assert_eq!(
                        paragraphs.iter().copied().map(text).collect::<Vec<_>>(),
                        expected
                    );
                    assert_eq!(
                        paragraphs
                            .last()
                            .unwrap()
                            .descendants()
                            .filter(|node| node.has_tag_name("br"))
                            .count(),
                        1
                    );
                } else {
                    assert_eq!(attr(vertical[0], "val"), None);
                    assert_eq!(text(node), "");
                }
            } else {
                let column = if row < height { cell + width - 1 } else { cell };
                assert_eq!(text(node), format!("[{row},{column}]"));
            }
        }
    }
    for row in 0..3 {
        for column in 0..3 {
            assert_eq!(xml.matches(&format!("[{row},{column}]")).count(), 1);
        }
    }
}

#[test]
fn ste_t02_docx_preserves_merge_origins_and_continuations() {
    let dir = FixtureDir::new();
    for (height, width) in [(1, 2), (2, 1), (2, 2)] {
        let path = dir.0.join(format!("{height}x{width}.docx"));
        export(&settings(), &merged_project(height, width), &path).unwrap();
        check_merge(&path, height, width);
    }
}

#[test]
fn ste_t03_docx_preserves_fully_covered_row_after_project_reopen() {
    let dir = FixtureDir::new();
    let project = merged_project(2, 3);
    let before = dir.0.join("before.docx");
    let after = dir.0.join("after.docx");
    export(&settings(), &project, &before).unwrap();
    check_merge(&before, 2, 3);
    let source = dir.0.join("Fixture.scribbler");
    project.write(&source).unwrap();
    let reopened = Project::read(&source).unwrap();
    assert_eq!(
        reopened.items[0].children[0].rich_text,
        project.items[0].children[0].rich_text
    );
    export(&settings(), &reopened, &after).unwrap();
    check_merge(&after, 2, 3);
}

#[test]
fn ste_t04_docx_default_keeps_adjacent_tables_separate() {
    let dir = FixtureDir::new();
    let mut project = Project::new("Fixture");
    let item = &mut project.items[0].children[0];
    item.text = "First\n\n\nVisible\nLast".into();
    let mut rich = RichText::default();
    for (index, (offset, columns)) in [(6, 2), (7, 2), (8, 3), (16, 3)].into_iter().enumerate() {
        let id = rich
            .insert_table_at(&item.text, offset, 1, columns)
            .unwrap();
        rich.table_mut(id)
            .unwrap()
            .set_cell(0, 0, format!("Table {index}"));
    }
    item.rich_text = Some(rich);
    let path = dir.0.join("output.docx");
    export(&settings(), &project, &path).unwrap();
    let xml = body_xml(&path);
    let document = Document::parse(&xml).unwrap();
    let tables = children(body(&document), "tbl");
    assert_eq!(
        tables.iter().copied().map(text).collect::<Vec<_>>(),
        ["Table 0", "Table 1", "Table 2", "Table 3"]
    );
    assert_eq!(
        tables
            .iter()
            .map(|&table| children(children(table, "tblGrid")[0], "gridCol").len())
            .collect::<Vec<_>>(),
        [2, 2, 3, 3]
    );
    assert!(xml.find("Table 2").unwrap() < xml.find("Visible").unwrap());
    assert!(xml.find("Visible").unwrap() < xml.find("Table 3").unwrap());
}

#[test]
fn ste_t05_docx_preserves_previous_export_and_source_on_failure() {
    let fixture = assert_export_rejection_and_retry(CompileFormat::Docx, "docx");
    check_merge(&fixture.0.join("output.docx"), 2, 2);
}

#[test]
fn ste_t05_rtf_preserves_previous_export_and_source_on_failure() {
    let fixture = assert_export_rejection_and_retry(CompileFormat::Rtf, "rtf");
    let path = fixture.0.join("output.rtf");
    let output = fs::read_to_string(&path).unwrap();
    assert_eq!(output.matches(r"\trowd").count(), 3);
    assert_eq!(output.matches(r"\clvmrg").count(), 2);
    #[cfg(target_os = "macos")]
    {
        let readback = Command::new("/usr/bin/textutil")
            .args(["-convert", "html", "-stdout"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(readback.status.success());
        let html = String::from_utf8(readback.stdout).unwrap();
        assert!(html.contains("rowspan=\"2\""));
        assert!(html.contains("colspan=\"2\""));
        assert!(html.contains("[2,2]"));
    }
}

fn assert_export_rejection_and_retry(format: CompileFormat, extension: &str) -> FixtureDir {
    let dir = FixtureDir::new();
    let mut settings = settings();
    settings.format = format;
    let valid = merged_project(2, 2);
    let path = dir.0.join(format!("output.{extension}"));
    export(&settings, &valid, &path).unwrap();
    let previous = fs::read(&path).unwrap();
    let mut invalid = valid.clone();
    let item = &mut invalid.items[0].children[0];
    let mut data = serde_json::to_value(item.rich_text.as_ref().unwrap()).unwrap();
    let spans = data["tables"][0]["horizontal_merges"]
        .as_array_mut()
        .unwrap();
    spans[0]["width"] = 9.into();
    item.rich_text = Some(serde_json::from_value(data).unwrap());
    let original = invalid.clone();
    let failure = export(&settings, &invalid, &path).unwrap_err();
    assert_eq!(failure.kind(), io::ErrorKind::InvalidData);
    assert!(failure.to_string().contains("merged spans"));
    assert_eq!(fs::read(&path).unwrap(), previous);
    assert_eq!(invalid, original);
    let destination = dir.0.join(format!("directory.{extension}"));
    fs::create_dir(&destination).unwrap();
    assert!(export(&settings, &valid, &destination).is_err());
    assert!(destination.is_dir());
    assert_eq!(fs::read(&path).unwrap(), previous);
    export(&settings, &valid, &path).unwrap();
    dir
}
