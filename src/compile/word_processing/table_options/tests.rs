use super::super::PlacedTable;
use super::*;
use crate::{
    compile::{
        CompilePreset, CompileSection, CompileSectionRole, CompileSettings, CustomFormat,
        CustomFormatScope,
    },
    project::{Item, Kind, Project},
    rich_text::RichText,
};
use std::{fs, path::Path, process::Command};

fn table(columns: usize, label: &str) -> Table {
    let mut table = Table::new(1, columns).unwrap();
    assert!(table.set_cell(0, 0, label));
    table
}

#[test]
fn cto_t02_assembled_whitespace_and_breaks() {
    let first = table(2, "first");
    let second = table(2, "second");
    let different = table(3, "different");
    for (gap, joins) in [
        ("", true),
        (" ", true),
        ("\t", true),
        ("\n\r\n", true),
        ("\u{a0}\u{2003}", true),
        ("visible", false),
        (" \u{c} ", false),
    ] {
        for across_sections in [false, true] {
            let first_table = PlacedTable {
                offset: 0,
                table: &first,
            };
            let second_table = PlacedTable {
                offset: gap.len(),
                table: &second,
            };
            let mut sections = Vec::new();
            if across_sections {
                sections.push(Section {
                    tables: std::slice::from_ref(&first_table),
                    ..Section::plain("")
                });
                sections.push(Section {
                    tables: std::slice::from_ref(&second_table),
                    ..Section::plain(gap)
                });
            }
            let single = [
                PlacedTable {
                    offset: 0,
                    table: &first,
                },
                PlacedTable {
                    offset: gap.len(),
                    table: &second,
                },
            ];
            if !across_sections {
                sections.push(Section {
                    tables: &single,
                    ..Section::plain(gap)
                });
            }
            let result = stitch(
                &sections,
                TableOptions::default(),
                CompileFormat::Docx,
                None,
                None,
            )
            .unwrap();
            assert_eq!(
                result.iter().map(Vec::len).sum::<usize>(),
                if joins { 1 } else { 2 },
                "gap {gap:?}, across sections {across_sections}"
            );
        }
    }

    let placements = [
        PlacedTable {
            offset: 0,
            table: &first,
        },
        PlacedTable {
            offset: 0,
            table: &different,
        },
        PlacedTable {
            offset: 0,
            table: &second,
        },
    ];
    let result = stitch(
        &[Section {
            tables: &placements,
            ..Section::plain("")
        }],
        TableOptions::default(),
        CompileFormat::Docx,
        None,
        None,
    )
    .unwrap();
    assert_eq!(result[0].len(), 3);
}

#[test]
fn cto_t03_stitched_geometry_and_spans() {
    let mut first = table(3, "first");
    first.set_column_widths_twips(vec![2_400, 4_200, 5_400]);
    let mut second = table(3, "second");
    assert!(second.merge_horizontal(0, 0, 3));
    second.set_column_widths_twips(vec![1_500, 1_500, 1_500]);
    let placements = [
        PlacedTable {
            offset: 0,
            table: &first,
        },
        PlacedTable {
            offset: 0,
            table: &second,
        },
    ];
    let sections = [Section {
        tables: &placements,
        ..Section::plain("")
    }];
    let layout = PageLayout {
        margin_points: 81,
        ..PageLayout::default()
    };
    for restrict in [false, true] {
        for separator in [false, true] {
            let options = TableOptions {
                restrict_to_page_width: restrict,
                blank_separator_row: separator,
                ..TableOptions::default()
            };
            let result = stitch(
                &sections,
                options,
                CompileFormat::Docx,
                None,
                restrict.then_some(&layout),
            )
            .unwrap();
            let grid = &result[0][0].1;
            assert_eq!(
                grid.column_widths_twips(),
                [2_400, 4_200, if restrict { 2_400 } else { 5_400 }]
            );
            assert_eq!(grid.row_count(), 2 + usize::from(separator));
            let span_row = grid.row_count() - 1;
            assert_eq!(grid.cell_span(span_row, 0).unwrap().width, 3);
            assert_eq!(grid.rows()[span_row][0], "second");
            if separator {
                assert!(grid.is_table_separator_row(1));
                assert_eq!(grid.rows()[1], ["", "", ""]);
            }
        }
    }
    assert_eq!(first.row_count(), 1);
    assert_eq!(second.column_widths_twips(), [1_500, 1_500, 1_500]);
    let oversized = PageLayout {
        margin_points: 157,
        ..PageLayout::default()
    };
    assert_eq!(
        stitched_widths(&first, CompileFormat::Docx, None, Some(&oversized)),
        [2_400, 4_200, 5_400]
    );
}

#[test]
fn cto_t05_format_settings_reopen_and_switch_output() {
    let mut settings = CompileSettings::default();
    settings.switch_output(CompileFormat::Docx);
    let options = TableOptions {
        stitch: true,
        restrict_to_page_width: true,
        blank_separator_row: true,
        rasterize: true,
        maximum_image_width: Some(241),
    };
    let mut format =
        CustomFormat::from_preset("Test copy".into(), CompilePreset::Default, &settings);
    format.design.table_options = options;
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, format)
        .unwrap();
    assert_eq!(settings.table_options, TableOptions::default());
    assert_eq!(settings.table_options.effective_image_width(), 600);
    assert!(settings.select_custom_format(key));
    let mut reopened: CompileSettings =
        serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
    reopened.normalize_custom_selection();
    assert_eq!(reopened.table_options, options);
    assert!(!CompileFormat::PlainText.supports_table_stitching());
    assert!(!CompileFormat::Ebook.supports_table_stitching());
    assert!(!CompileFormat::Rtfd.supports_table_rasterization());
    reopened.switch_output(CompileFormat::PlainText);
    assert_eq!(reopened.table_options, TableOptions::default());
    reopened.switch_output(CompileFormat::Docx);
    assert_eq!(reopened.table_options, options);
    let absent: TableOptions = serde_json::from_str(r#"{"rasterize":true}"#).unwrap();
    assert_eq!(absent.effective_image_width(), 1_000);
    for width in [None, Some(-1), Some(0)] {
        assert_eq!(
            TableOptions {
                maximum_image_width: width,
                ..options
            }
            .effective_image_width(),
            1_000
        );
    }
}

fn manuscript(body: &str, anchor: usize, cells: [&str; 2], widths: [u32; 2]) -> Item {
    let mut item = Item::new("Manuscript", Kind::Text);
    item.text = body.into();
    let mut rich = RichText::default();
    let id = rich.insert_table_at(body, anchor, 1, 2).unwrap();
    let table = rich.table_mut(id).unwrap();
    table.set_column_widths_twips(widths.into());
    for (column, text) in cells.into_iter().enumerate() {
        assert!(table.set_cell(0, column, text));
    }
    item.rich_text = Some(rich);
    item
}

#[test]
fn cto_t01_native_exports_stitch_at_assembled_positions() {
    let first = manuscript("Before pair\n", 12, ["First A", "First B"], [2_400, 4_200]);
    let second = manuscript("After pair", 0, ["Second A", "Second B"], [3_200, 5_200]);
    let project = Project::new("Table fixture");
    let sections = [&first, &second].map(|item| CompileSection {
        item,
        role: CompileSectionRole::MainText,
    });
    let root = std::env::temp_dir().join(format!("scribbler-cto-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let result = std::panic::catch_unwind(|| {
        for (format, filename, marker) in [
            (CompileFormat::Docx, "test.docx", "<w:tbl>"),
            (CompileFormat::Rtf, "test.rtf", "\\lastrow"),
            (CompileFormat::Rtfd, "test.rtfd", "\\lastrow"),
        ] {
            for stitch in [false, true] {
                let mut settings = CompileSettings::default();
                settings.switch_output(format);
                settings.set_preset(CompilePreset::Default);
                settings.table_options.stitch = stitch;
                let path = root.join(filename);
                settings
                    .export_word_processing_with_author_defaults(
                        &project,
                        sections.iter().cloned(),
                        "Table fixture",
                        None,
                        &path,
                    )
                    .unwrap();
                let data = export_contents(format, &path);
                assert_eq!(
                    data.matches(marker).count(),
                    if stitch { 1 } else { 2 },
                    "{format:?}, stitch {stitch}"
                );
                let offsets = [
                    "Before", "First A", "First B", "Second A", "Second B", "After",
                ]
                .map(|label| {
                    data.find(label).unwrap_or_else(|| {
                        panic!("{label:?} missing from {format:?}, stitch {stitch}")
                    })
                });
                assert!(
                    offsets.windows(2).all(|pair| pair[0] < pair[1]),
                    "{format:?}"
                );
            }
        }
    });
    fs::remove_dir_all(root).unwrap();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn cto_t03_width_limit_preserves_default_docx_page_numbering() {
    let mut prose = Item::new("Prose", Kind::Text);
    prose.text = "No table".into();
    let first = manuscript("Before pair\n", 12, ["First A", "First B"], [2_400, 8_000]);
    let second = manuscript("After pair", 0, ["Second A", "Second B"], [3_200, 5_200]);
    let mut project = Project::new("Table fixture");
    project.direct_page_layout.margin_points = 81;
    let mut settings = CompileSettings::default();
    settings.switch_output(CompileFormat::Docx);
    settings.set_preset(CompilePreset::Default);
    settings.use_project_page_setup = true;
    settings.table_options.stitch = true;

    let root = std::env::temp_dir().join(format!("scribbler-cto-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let path = root.join("test.docx");
    let result = std::panic::catch_unwind(|| {
        for (items, joined) in [(&[&prose][..], false), (&[&first, &second][..], true)] {
            let export = |settings: &CompileSettings| {
                let sections = items.iter().map(|&item| CompileSection {
                    item,
                    role: CompileSectionRole::MainText,
                });
                settings
                    .export_word_processing_with_author_defaults(
                        &project,
                        sections,
                        "Table fixture",
                        None,
                        &path,
                    )
                    .unwrap();
                export_contents(CompileFormat::Docx, &path)
            };
            let baseline = export(&settings);
            let mut restricted = settings.clone();
            restricted.table_options.restrict_to_page_width = true;
            let limited = export(&restricted);
            let section_properties = |xml: &str| {
                let start = xml.find("<w:sectPr>").unwrap();
                let end = xml.find("</w:sectPr>").unwrap();
                xml[start..end].to_owned()
            };
            let page = section_properties(&limited);
            assert_eq!(page, section_properties(&baseline));
            assert!(page.contains("<w:footerReference"));
            assert!(page.contains("<w:pgNumType"));
            if joined {
                assert_eq!(limited.matches("<w:tbl>").count(), 1);
                assert!(baseline.contains(r#"<w:gridCol w:w="8000"/>"#));
                assert!(limited.contains(r#"<w:gridCol w:w="6600"/>"#));
            } else {
                assert_eq!(limited, baseline);
            }
        }
    });
    fs::remove_dir_all(root).unwrap();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

fn export_contents(format: CompileFormat, path: &Path) -> String {
    match format {
        CompileFormat::Docx => {
            let output = Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(path)
                .arg("word/document.xml")
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap()
        }
        CompileFormat::Rtfd => fs::read_to_string(path.join("TXT.rtf")).unwrap(),
        _ => fs::read_to_string(path).unwrap(),
    }
}
