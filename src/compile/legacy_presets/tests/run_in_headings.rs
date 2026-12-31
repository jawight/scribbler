use super::*;
use crate::rich_text::{
    CharacterFormat, FontFormat, FontSpan, FormatSpan, ParagraphFormat, ParagraphStyle, RichText,
    StyleKind,
};

const RUN_IN: &str = "SCRPlaceTitleAsRunInHeadKey";

fn row(title: bool, body: bool, prefix: &str, suffix: &str, choice: Option<Value>) -> Value {
    let Value::Dictionary(mut row) = affix_layout(title, body, prefix, suffix) else {
        unreachable!()
    };
    if let Some(choice) = choice {
        row.insert(RUN_IN.into(), choice);
    }
    row.into()
}

fn update_format(
    settings: &mut CompileSettings,
    key: crate::compile::CustomFormatKey,
    update: impl FnOnce(&mut CustomFormat),
) {
    let mut format = settings
        .custom_formats(CustomFormatScope::Project)
        .next()
        .unwrap()
        .clone();
    update(&mut format);
    settings
        .store_custom_format(Some(key), CustomFormatScope::Project, format)
        .unwrap();
    assert!(settings.select_custom_format(key));
}

fn reopen(fixture: &Fixture, mut project: Project, settings: CompileSettings) -> Project {
    let path = fixture.path("Run In Heading Cases.scribbler");
    project.compile_settings = Some(settings);
    project.write(&path).unwrap();
    let mut project = Project::read(&path).unwrap();
    project
        .compile_settings
        .as_mut()
        .unwrap()
        .normalize_custom_selection();
    project
}

fn rendered(project: &Project, settings: &CompileSettings) -> Vec<String> {
    let items = project.items[0]
        .children
        .iter()
        .map(section)
        .collect::<Vec<_>>();
    settings
        .renderer(project, "Run-in Heading")
        .render_sections(&items)
        .into_iter()
        .map(std::borrow::Cow::into_owned)
        .collect()
}

#[test]
fn crh_t01_import_cancel_save_reopen_and_compile() {
    let fixture = Fixture::new();
    let choices = [
        Some(true.into()),
        Some(false.into()),
        None,
        Some("enabled".into()),
    ];
    let rows = choices.map(|choice| row(true, true, "", "", choice));
    let path = fixture.path("Cancel.plist");
    write_preset(
        &path,
        &[(LAYOUT_FAMILIES[2].0, rows.to_vec().into())],
        false,
    );
    let before = fs::read(&path).unwrap();
    let untouched = CompileSettings::default();
    let canceled = CustomFormat::read_legacy_preset(&path).unwrap();
    assert_eq!(
        canceled
            .section_layouts
            .iter()
            .map(|layout| layout.run_in_heading)
            .collect::<Vec<_>>(),
        [true, false, false, false],
    );
    assert_eq!(
        canceled.legacy_options.as_ref().unwrap().unsupported,
        [format!("Text (Level 4+): {RUN_IN}")],
    );
    drop(canceled);
    assert_eq!(
        untouched.custom_formats(CustomFormatScope::Project).count(),
        0
    );
    assert_eq!(fs::read(&path).unwrap(), before);

    let (project, settings, _) = affix_project(
        &fixture,
        rows.into_iter().map(|row| (row, "Heading", "Body")),
        CompileFormat::PlainText,
    );
    let project = reopen(&fixture, project, settings);
    let settings = project.compile_settings.as_ref().unwrap();
    assert_eq!(
        rendered(&project, settings),
        [
            "Heading Body",
            "Heading\n\nBody",
            "Heading\n\nBody",
            "Heading\n\nBody"
        ]
    );
    assert!(
        project.items[0]
            .children
            .iter()
            .all(|item| item.title == "Heading" && item.text == "Body")
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn crh_t02_literal_whitespace_and_affix_only_headings() {
    let fixture = Fixture::new();
    let documents = [
        (
            row(true, true, "", "", Some(true.into())),
            "Heading",
            "Body first\nSecond",
        ),
        (
            row(true, true, "", " ", Some(true.into())),
            "Space",
            "Body first\nSecond",
        ),
        (
            row(true, true, "", "\t", Some(true.into())),
            "Tab",
            "Body first\nSecond",
        ),
        (
            row(false, true, "Earlier  \n", "Final", Some(true.into())),
            "Hidden",
            "Body first\nSecond",
        ),
        (
            row(false, true, "", "", Some(true.into())),
            "Hidden too",
            "Body first\nSecond",
        ),
    ];
    let (project, mut settings, key) = affix_project(&fixture, documents, CompileFormat::PlainText);
    assert_eq!(
        rendered(&project, &settings),
        [
            "Heading Body first\nSecond",
            "Space Body first\nSecond",
            "Tab\tBody first\nSecond",
            "Earlier  \nFinal Body first\nSecond",
            "Body first\nSecond",
        ]
    );
    update_format(&mut settings, key, |format| {
        for layout in &mut format.section_layouts {
            layout.run_in_heading = false;
        }
    });
    assert_eq!(
        rendered(&project, &settings),
        [
            "Heading\n\nBody first\nSecond",
            "Space \n\nBody first\nSecond",
            "Tab\t\n\nBody first\nSecond",
            "Earlier  \nFinal\n\nBody first\nSecond",
            "Body first\nSecond",
        ]
    );
}

#[test]
fn crh_t03_content_order_and_empty_blocks() {
    let fixture = Fixture::new();
    let (mut project, mut settings, key) = affix_project(
        &fixture,
        [(
            row(true, true, "", "", Some(true.into())),
            "Heading",
            "Body",
        )],
        CompileFormat::PlainText,
    );
    let body = &mut project.items[0].children[0];
    body.synopsis = Some("Summary".into());
    body.notes = Some("Note".into());
    update_format(&mut settings, key, |format| {
        let layout = &mut format.section_layouts[0];
        layout.include_synopsis = true;
        layout.include_notes = true;
    });
    settings.suppress_section_subtitles = true;
    settings.notes_after_text = false;
    assert_eq!(
        rendered(&project, &settings),
        ["Heading Summary\n\nNote\n\nBody"]
    );
    project.items[0].children[0].synopsis = Some(String::new());
    assert_eq!(rendered(&project, &settings), ["Heading Note\n\nBody"]);
    settings.notes_after_text = true;
    assert_eq!(rendered(&project, &settings), ["Heading Body\n\nNote"]);
    project.items[0].children[0].text.clear();
    assert_eq!(rendered(&project, &settings), ["Heading Note"]);
    update_format(&mut settings, key, |format| {
        let layout = &mut format.section_layouts[0];
        layout.include_synopsis = false;
        layout.include_text = false;
    });
    settings.suppress_section_subtitles = false;
    assert_eq!(rendered(&project, &settings), ["Heading Note"]);
}

#[test]
fn crh_t04_suppression_counts_choices_and_survives_reopen() {
    let fixture = Fixture::new();
    let (project, mut settings, key) = affix_project(
        &fixture,
        [
            (
                row(true, true, "", "", Some(true.into())),
                "Metadata",
                "Body",
            ),
            (
                row(true, true, "", "", Some(true.into())),
                "Subtitles",
                "Body",
            ),
        ],
        CompileFormat::PlainText,
    );
    update_format(&mut settings, key, |format| {
        format.section_layouts[0].include_metadata = true;
        format.section_layouts[1].include_notes = true;
        format
            .legacy_options
            .as_mut()
            .unwrap()
            .suppress_section_subtitles = Some(false);
    });
    let mut project = reopen(&fixture, project, settings);
    let mut settings = project.compile_settings.take().unwrap();
    assert!(
        settings
            .custom_section_layouts()
            .iter()
            .all(|layout| layout.run_in_heading)
    );
    assert_eq!(
        rendered(&project, &settings),
        ["Metadata\n\nBody", "Subtitles\n\nBody"]
    );
    update_format(&mut settings, key, |format| {
        format.section_layouts[0].include_metadata = false;
        format
            .legacy_options
            .as_mut()
            .unwrap()
            .suppress_section_subtitles = Some(true);
    });
    assert_eq!(
        rendered(&project, &settings),
        ["Metadata Body", "Subtitles Body"]
    );
}

#[test]
fn crh_t05_rtf_retains_heading_characters_and_body_paragraph_format() {
    let fixture = Fixture::new();
    let (mut project, mut settings, key) = affix_project(
        &fixture,
        [(
            row(true, true, "Earlier\n", "", Some(true.into())),
            "Final",
            "Body\nLater",
        )],
        CompileFormat::Rtf,
    );
    let style = project.formatting.save_style(
        "Indented Body",
        StyleKind::Paragraph,
        CharacterFormat::default(),
    );
    for named_style in [Some(style), None] {
        let item = &mut project.items[0].children[0];
        let mut rich = RichText::from_spans(
            &item.text,
            vec![FormatSpan {
                range: 0..4,
                format: CharacterFormat {
                    named_style,
                    ..Default::default()
                },
            }],
        );
        rich.set_fonts(
            &item.text,
            vec![FontSpan {
                range: 0..4,
                format: FontFormat {
                    family: "Times New Roman".into(),
                    half_points: 22,
                },
            }],
        );
        rich.set_paragraph_styles(vec![ParagraphStyle {
            start: 0,
            format: ParagraphFormat {
                first_line_offset_twips: 360,
                ..Default::default()
            },
        }]);
        item.rich_text = Some(rich);
        let path = fixture.path("Run In.rtf");
        settings
            .export_rtf_with_author_defaults(
                &project,
                project.items[0].children.iter().map(section),
                "Run In",
                None,
                &path,
            )
            .unwrap();
        #[cfg(target_os = "macos")]
        {
            let reader = std::process::Command::new("/usr/bin/textutil")
                .args(["-convert", "txt", "-stdout"])
                .arg(&path)
                .output()
                .unwrap();
            assert!(reader.status.success(), "{:?}", reader.stderr);
            let text = String::from_utf8(reader.stdout).unwrap();
            assert_eq!(text.trim_end_matches('\n'), "Earlier\nFinal Body\nLater");
            let reader = std::process::Command::new("/usr/bin/textutil")
                .args(["-convert", "html", "-stdout"])
                .arg(&path)
                .output()
                .unwrap();
            assert!(reader.status.success(), "{:?}", reader.stderr);
            let html = String::from_utf8(reader.stdout).unwrap();
            assert!(html.contains("16.0px") || html.contains("16.0pt"), "{html}");
            assert!(html.contains("11.0px") || html.contains("11.0pt"), "{html}");
            assert!(
                html.contains("text-indent: 18.0px") || html.contains("text-indent: 18.0pt"),
                "{html}"
            );
        }
        let rtf = fs::read_to_string(path).unwrap();
        assert!(rtf.contains(r"\outlinelevel0 "), "{rtf}");
        assert!(
            rtf.lines().any(|line| line.ends_with(r"Earlier\par")),
            "{rtf}"
        );
        let paragraph = rtf.lines().find(|line| line.contains("Final")).unwrap();
        assert!(paragraph.contains(r"\ql\li0\fi360"), "{rtf}");
        assert!(paragraph.contains(r"{\f0\fs32\b Final}"), "{rtf}");
        if named_style.is_some() {
            assert!(paragraph.contains(r"\pard\s1"), "{rtf}");
            assert!(rtf.contains(r"{\s1 Indented Body;}"), "{rtf}");
            assert!(
                paragraph.contains(r"{\cs1\f0\fs22  }{\cs1\f0\fs22 Body}"),
                "{rtf}"
            );
        } else {
            assert!(!paragraph.contains(r"\pard\s1"), "{rtf}");
            assert!(paragraph.contains(r"{\f0\fs22  }{\f0\fs22 Body}"), "{rtf}");
        }
    }
    settings.switch_output(CompileFormat::PlainText);
    assert!(settings.select_custom_format(key));
    assert_eq!(
        affix_plain(&fixture, &project, &settings, None),
        "Earlier\nFinal Body\nLater"
    );
}

#[test]
fn crh_t06_heading_only_boundary_and_markdown_markup() {
    let fixture = Fixture::new();
    let (project, mut settings, key) = affix_project(
        &fixture,
        [
            (
                row(true, false, "", "", Some(true.into())),
                "Heading only",
                "",
            ),
            (
                row(true, true, "Earlier\n", "", Some(true.into())),
                "Joined",
                "Body\nLater",
            ),
        ],
        CompileFormat::PlainText,
    );
    assert_eq!(
        affix_plain(&fixture, &project, &settings, None),
        "Heading only\n\nEarlier\nJoined Body\nLater"
    );
    settings.switch_output(CompileFormat::Markdown);
    assert!(settings.select_custom_format(key));
    settings.markdown.heading_level = Some(2);
    settings.markdown_project_metadata.0.clear();
    assert_eq!(
        rendered(&project, &settings),
        ["## Heading only", "## Earlier\nJoined Body\nLater"]
    );
    settings.markdown.convert_links = true;
    assert_eq!(
        rendered(&project, &settings),
        ["## Heading only", "## Earlier\nJoined Body\nLater"]
    );
}

#[test]
fn run_in_structured_routes_keep_sections_and_navigation() {
    let fixture = Fixture::new();
    let (project, mut settings, key) = affix_project(
        &fixture,
        [
            (
                row(true, true, "Earlier\n", "", Some(true.into())),
                "Joined",
                "Body\nLater",
            ),
            (
                row(true, false, "", "", Some(true.into())),
                "Heading only",
                "",
            ),
        ],
        CompileFormat::PlainText,
    );
    let sections = || project.items[0].children.iter().map(section);
    let entry = |path: &Path, entry: &str| {
        let result = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(path)
            .arg(entry)
            .output()
            .unwrap();
        assert!(result.status.success(), "{entry}: {:?}", result.stderr);
        String::from_utf8(result.stdout).unwrap()
    };

    settings.switch_output(CompileFormat::Docx);
    assert!(settings.select_custom_format(key));
    let path = fixture.path("Run In.docx");
    settings
        .export_word_processing_with_author_defaults(&project, sections(), "Run In", None, &path)
        .unwrap();
    let output = entry(&path, "word/document.xml");
    let doc = roxmltree::Document::parse(&output).unwrap();
    let paragraphs = doc
        .descendants()
        .filter(|node| {
            node.has_tag_name((
                "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
                "p",
            ))
        })
        .map(|node| {
            node.descendants()
                .filter(|node| node.is_text())
                .filter_map(|node| node.text())
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        paragraphs,
        ["Earlier", "Joined Body", "Later", "Heading only"]
    );
    assert_eq!(
        doc.descendants()
            .filter(|node| node.tag_name().name() == "bookmarkStart")
            .count(),
        2
    );

    settings.switch_output(CompileFormat::Odt);
    assert!(settings.select_custom_format(key));
    let path = fixture.path("Run In.odt");
    assert!(
        settings
            .renderer(&project, "Run In")
            .export_odt_with_packager(
                &sections().collect::<Vec<_>>(),
                &path,
                Some(Path::new("/usr/bin/zip")),
                |_| false
            )
            .unwrap()
    );
    let output = entry(&path, "content.xml");
    assert!(output.contains("Earlier</text:h>"), "{output}");
    assert!(
        output.contains("Joined</text:span><text:s/>Body</text:p>"),
        "{output}"
    );
    assert!(output.contains("Later</text:p>"), "{output}");
    assert_eq!(output.matches("<text:bookmark ").count(), 2, "{output}");

    settings.switch_output(CompileFormat::WebPage);
    assert!(settings.select_custom_format(key));
    let path = fixture.path("Run In.html");
    settings
        .prepare_web_page(&project, sections(), "Run In", None)
        .unwrap()
        .publish(&path, None)
        .unwrap();
    let output = fs::read_to_string(path).unwrap();
    assert!(output.contains("Earlier</h1>"), "{output}");
    assert!(output.contains("Joined</strong> Body</p>"), "{output}");
    assert!(output.contains("Later</p>"), "{output}");
    assert_eq!(output.matches("<div id=\"item-").count(), 2, "{output}");

    settings.switch_output(CompileFormat::Ebook);
    assert!(settings.select_custom_format(key));
    let path = fixture.path("Run In.epub");
    settings
        .export_ebook(&project, sections(), "Run In", &path)
        .unwrap();
    let chapter = entry(&path, "EPUB/chapter-1.xhtml");
    assert!(chapter.contains("Earlier</h1>"), "{chapter}");
    assert!(
        chapter.contains("<p><strong>Joined</strong> Body</p>"),
        "{chapter}"
    );
    assert!(chapter.contains("<p>Later</p>"), "{chapter}");
    let contents = entry(&path, "EPUB/contents.xhtml");
    assert!(contents.contains("Earlier\nJoined</a>"), "{contents}");
    assert!(contents.contains("Heading only</a>"), "{contents}");

    settings.switch_output(CompileFormat::Pdf);
    assert!(settings.select_custom_format(key));
    let mut renderer = settings.renderer(&project, "Run In");
    let sections = renderer.render_sections(&sections().collect::<Vec<_>>());
    assert_eq!(sections, ["Earlier\nJoined Body\nLater\n\nHeading only"]);
    assert_eq!(renderer.page_formats()[0].range, 8..14);
    #[cfg(target_os = "macos")]
    {
        let path = fixture.path("Run In.pdf");
        crate::print::write_compiled_pdf_with_formats(
            &sections
                .iter()
                .map(std::borrow::Cow::as_ref)
                .collect::<Vec<_>>(),
            renderer.page_footnotes(),
            renderer.page_formats(),
            &Default::default(),
            &|_| None,
            &path,
        )
        .unwrap();
        assert!(fs::read(path).unwrap().starts_with(b"%PDF-"));
    }
}
