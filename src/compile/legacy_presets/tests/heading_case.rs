use super::*;
use crate::compile::WebPageCss;

const PREFIX: &str = "[PreFiX] ";
const TITLE: &str = "MiXeD Title";
const SUFFIX: &str = " / SuFfIx!";
const BODY: &str = "MiXeD Body.";

fn store_layouts(
    settings: &mut CompileSettings,
    key: crate::compile::CustomFormatKey,
    update: impl FnOnce(&mut [CustomSectionLayout]),
) {
    let mut format = settings
        .custom_formats(CustomFormatScope::Project)
        .next()
        .unwrap()
        .clone();
    update(&mut format.section_layouts);
    settings
        .store_custom_format(Some(key), CustomFormatScope::Project, format)
        .unwrap();
    assert!(settings.select_custom_format(key));
}

fn reopen(fixture: &Fixture, mut project: Project, settings: CompileSettings) -> Project {
    let path = fixture.path("Heading Case.scribbler");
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

#[test]
fn chc_t01_plain_heading_case_round_trip_without_source_changes() {
    let fixture = Fixture::new();
    let (project, mut settings, key) = affix_project(
        &fixture,
        [(affix_layout(true, true, PREFIX, SUFFIX), TITLE, BODY)],
        CompileFormat::PlainText,
    );
    store_layouts(&mut settings, key, |layouts| {
        layouts[0].title_prefix_case = HeadingCase::Uppercase;
        layouts[0].title_case = HeadingCase::Lowercase;
    });
    let expected = "[PREFIX] mixed title / SuFfIx!\n\nMiXeD Body.";
    assert_eq!(affix_plain(&fixture, &project, &settings, None), expected);
    let project = reopen(&fixture, project, settings);
    let settings = project.compile_settings.as_ref().unwrap();
    assert_eq!(affix_plain(&fixture, &project, settings, None), expected);
    let item = &project.items[0].children[0];
    let layout = &settings.custom_section_layouts()[0];
    assert_eq!((item.title.as_str(), item.text.as_str()), (TITLE, BODY));
    assert_eq!(
        (layout.title_prefix.as_str(), layout.title_suffix.as_str()),
        (PREFIX, SUFFIX)
    );
}

#[test]
fn chc_t02_excluded_title_keeps_case_for_plain_text_and_markdown() {
    let fixture = Fixture::new();
    let (project, mut settings, key) = affix_project(
        &fixture,
        [
            (affix_layout(false, true, PREFIX, SUFFIX), TITLE, BODY),
            (
                affix_layout(false, true, "", ""),
                "Empty control",
                "Control body.",
            ),
        ],
        CompileFormat::PlainText,
    );
    store_layouts(&mut settings, key, |layouts| {
        for layout in layouts {
            layout.title_case = HeadingCase::Uppercase;
            layout.title_prefix_case = HeadingCase::Lowercase;
            layout.title_suffix_case = HeadingCase::SmallCaps;
        }
    });
    let mut project = reopen(&fixture, project, settings);
    let mut settings = project.compile_settings.take().unwrap();
    assert_eq!(
        settings.custom_section_layouts()[0].title_case,
        HeadingCase::Uppercase
    );
    let compile_markdown = |settings: &mut CompileSettings, heading: &str| {
        settings.switch_output(CompileFormat::Markdown);
        assert!(settings.select_custom_format(key));
        settings.markdown.heading_level = Some(2);
        settings.markdown_project_metadata.0.clear();
        let items = project.items[0]
            .children
            .iter()
            .map(section)
            .collect::<Vec<_>>();
        let output = settings
            .renderer(&project, "Heading Case")
            .render_sections(&items);
        assert_eq!(
            output,
            [format!("## {heading}\n\n{BODY}"), "Control body.".into()]
        );
        settings.switch_output(CompileFormat::PlainText);
        assert!(settings.select_custom_format(key));
    };
    let only_affixes = "[prefix]  / SUFFIX!";
    assert_eq!(
        affix_plain(&fixture, &project, &settings, None),
        format!("{only_affixes}\n\n{BODY}\n\nControl body."),
    );
    compile_markdown(&mut settings, only_affixes);
    store_layouts(&mut settings, key, |layouts| {
        layouts[0].include_title = true
    });
    let full_heading = "[prefix] MIXED TITLE / SUFFIX!";
    assert_eq!(
        affix_plain(&fixture, &project, &settings, None),
        format!("{full_heading}\n\n{BODY}\n\nControl body."),
    );
    compile_markdown(&mut settings, full_heading);
}

#[test]
fn chc_t03_import_validate_cancel_save_and_compile() {
    use HeadingCase::{Lowercase, Normal, SmallCaps, Uppercase};

    let fixture = Fixture::new();
    let rows = [
        [Some(3.into()), Some(1.into()), Some(0.into())],
        [Some(1.into()), Some(3.into()), Some(2.into())],
        [Some(2.into()), Some(0.into()), Some(1.into())],
        [Some(0.into()), Some(2.into()), Some(3.into())],
        [
            Some(97.into()),
            Some("unsupported".into()),
            Some((-1).into()),
        ],
        [None, None, None],
    ];
    let rows = rows
        .into_iter()
        .map(|choices| {
            let Value::Dictionary(mut layout) = affix_layout(true, true, PREFIX, SUFFIX) else {
                unreachable!()
            };
            for (key, choice) in [
                "SCRTitleCaseKey",
                "SCRTitlePrefixCaseKey",
                "SCRTitleSuffixCaseKey",
            ]
            .into_iter()
            .zip(choices)
            {
                if let Some(choice) = choice {
                    layout.insert(key.into(), choice);
                }
            }
            Value::Dictionary(layout)
        })
        .collect::<Vec<_>>();
    let expected = [
        (Lowercase, Uppercase, Normal),
        (Uppercase, Lowercase, SmallCaps),
        (SmallCaps, Normal, Uppercase),
        (Normal, SmallCaps, Lowercase),
        (Normal, Normal, Normal),
        (Normal, Normal, Normal),
    ];
    let cases = |format: &CustomFormat| {
        format
            .section_layouts
            .iter()
            .map(|layout| {
                (
                    layout.title_case,
                    layout.title_prefix_case,
                    layout.title_suffix_case,
                )
            })
            .collect::<Vec<_>>()
    };
    for binary in [false, true] {
        let path = fixture.path("Heading Cases.plist");
        write_preset(
            &path,
            &[(LAYOUT_FAMILIES[2].0, rows.clone().into())],
            binary,
        );
        let before = fs::read(&path).unwrap();
        let mut settings = CompileSettings {
            format: CompileFormat::PlainText,
            ..CompileSettings::default()
        };
        let canceled = CustomFormat::read_legacy_preset(&path).unwrap();
        assert_eq!(cases(&canceled), expected);
        let unsupported = &canceled.legacy_options.as_ref().unwrap().unsupported;
        assert_eq!(unsupported.len(), 3);
        for key in [
            "SCRTitleCaseKey",
            "SCRTitlePrefixCaseKey",
            "SCRTitleSuffixCaseKey",
        ] {
            assert!(unsupported.contains(&format!("Text (Level 5): {key}")));
        }
        drop(canceled);
        assert_eq!(
            settings.custom_formats(CustomFormatScope::Project).count(),
            0
        );
        assert_eq!(fs::read(&path).unwrap(), before);

        let mut draft = CustomFormat::read_legacy_preset(&path).unwrap();
        draft.set_output_supported(CompileFormat::PlainText, true);
        let key = settings
            .store_custom_format(None, CustomFormatScope::Project, draft)
            .unwrap();
        assert!(settings.select_custom_format(key));
        let mut project = Project::new("Heading Case");
        let layout_ids = settings
            .custom_section_layouts()
            .iter()
            .map(|layout| layout.id)
            .collect::<Vec<_>>();
        project.items[0].children.clear();
        for (index, id) in layout_ids.into_iter().enumerate() {
            let choice = crate::metadata::Choice::new(format!("Type {}", index + 1));
            let mut item = crate::project::Item::new(TITLE, crate::project::Kind::Text);
            item.metadata.section = Some(choice.id);
            item.text = BODY.into();
            settings.set_section_type_layout(choice.id, Some(SectionLayout::Custom(id)));
            project.metadata.sections.push(choice);
            project.items[0].children.push(item);
        }
        let project = reopen(&fixture, project, settings);
        let settings = project.compile_settings.as_ref().unwrap();
        let format = settings
            .custom_formats(CustomFormatScope::Project)
            .next()
            .unwrap();
        assert_eq!(cases(format), expected);
        let output = affix_plain(&fixture, &project, settings, None);
        let headings = output.split("\n\n").step_by(2).collect::<Vec<_>>();
        assert_eq!(
            headings,
            [
                "[PREFIX] mixed title / SuFfIx!",
                "[prefix] MIXED TITLE / SUFFIX!",
                "[PreFiX] MIXED TITLE / SUFFIX!",
                "[PREFIX] MiXeD Title / suffix!",
                "[PreFiX] MiXeD Title / SuFfIx!",
                "[PreFiX] MiXeD Title / SuFfIx!",
            ]
        );

        let mut saved_format = serde_json::to_value(format).unwrap();
        saved_format["section_layouts"][0]["title_case"] = "future_case".into();
        saved_format["section_layouts"][0]
            .as_object_mut()
            .unwrap()
            .remove("title_suffix_case");
        let restored: CustomFormat = serde_json::from_value(saved_format).unwrap();
        assert_eq!(cases(&restored)[0], (Normal, Uppercase, Normal));
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn chc_t04_small_caps_keep_mixed_case_on_rich_routes() {
    let fixture = Fixture::new();
    let (project, mut settings, key) = affix_project(
        &fixture,
        [(affix_layout(true, true, PREFIX, SUFFIX), TITLE, BODY)],
        CompileFormat::PlainText,
    );
    store_layouts(&mut settings, key, |layouts| {
        layouts[0].title_prefix_case = HeadingCase::SmallCaps;
        layouts[0].title_suffix_case = HeadingCase::Uppercase;
    });
    assert_eq!(
        affix_plain(&fixture, &project, &settings, None),
        "[PREFIX] MiXeD Title / SUFFIX!\n\nMiXeD Body.",
    );
    let sections = || project.items[0].children.iter().map(section);
    let html = fixture.path("Heading Case.html");
    settings.switch_output(CompileFormat::WebPage);
    assert!(settings.select_custom_format(key));
    settings.web_page.css = WebPageCss::Inline;
    settings
        .prepare_web_page(&project, sections(), "Heading Case", None)
        .unwrap()
        .publish(&html, None)
        .unwrap();
    let html_source = fs::read_to_string(&html).unwrap();
    assert!(html_source.contains(
        r#"<h1 style="white-space:pre-wrap;"><span style="font-variant:small-caps;">[PreFiX] </span>MiXeD Title / SUFFIX!</h1>"#,
    ), "{html_source}");
    settings.web_page.css = WebPageCss::None;
    let no_css = fixture.path("Heading Case without CSS.html");
    settings
        .prepare_web_page(&project, sections(), "Heading Case", None)
        .unwrap()
        .publish(&no_css, None)
        .unwrap();
    let no_css_source = fs::read_to_string(no_css).unwrap();
    assert!(
        no_css_source.contains("<h1>[PREFIX] MiXeD Title / SUFFIX!</h1>"),
        "{no_css_source}"
    );

    let rtf = fixture.path("Heading Case.rtf");
    settings.switch_output(CompileFormat::Rtf);
    assert!(settings.select_custom_format(key));
    settings
        .export_rtf_with_author_defaults(&project, sections(), "Heading Case", None, &rtf)
        .unwrap();
    let rtf_source = fs::read_to_string(&rtf).unwrap();
    assert!(
        rtf_source
            .lines()
            .any(|line| line.contains(r"\outlinelevel0 ")
                && line.contains(r"{\scaps [PreFiX] }MiXeD Title / SUFFIX!")),
        "{rtf_source}"
    );

    let entry = |archive: &Path, entry: &str| {
        let output = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(archive)
            .arg(entry)
            .output()
            .unwrap();
        assert!(output.status.success(), "{entry}: {:?}", output.stderr);
        String::from_utf8(output.stdout).unwrap()
    };
    let docx = fixture.path("Heading Case.docx");
    settings.switch_output(CompileFormat::Docx);
    assert!(settings.select_custom_format(key));
    settings
        .export_word_processing_with_author_defaults(
            &project,
            sections(),
            "Heading Case",
            None,
            &docx,
        )
        .unwrap();
    let docx = entry(&docx, "word/document.xml");
    assert!(
        docx.contains(
            r#"<w:smallCaps/><w:sz w:val="32"/></w:rPr><w:t xml:space="preserve">[PreFiX] </w:t>"#
        ),
        "{docx}"
    );
    assert!(
        docx.contains(r#"<w:t xml:space="preserve">MiXeD Title / SUFFIX!</w:t>"#),
        "{docx}"
    );

    let odt = fixture.path("Heading Case.odt");
    settings.switch_output(CompileFormat::Odt);
    assert!(settings.select_custom_format(key));
    assert!(
        settings
            .renderer(&project, "Heading Case")
            .export_odt_with_packager(
                &sections().collect::<Vec<_>>(),
                &odt,
                Some(Path::new("/usr/bin/zip")),
                |_| false
            )
            .unwrap()
    );
    let odt = entry(&odt, "content.xml");
    assert!(odt.contains(r#"fo:font-variant="small-caps""#), "{odt}");
    assert!(
        odt.contains(
            r#"[PreFiX]<text:s/></text:span>MiXeD<text:s/>Title<text:s/>/<text:s/>SUFFIX!</text:h>"#
        ),
        "{odt}"
    );

    let epub = fixture.path("Heading Case.epub");
    settings.switch_output(CompileFormat::Ebook);
    assert!(settings.select_custom_format(key));
    settings
        .export_ebook(&project, sections(), "Heading Case", &epub)
        .unwrap();
    let chapter = entry(&epub, "EPUB/chapter-1.xhtml");
    assert!(chapter.contains(
        r#"<h1 style="white-space: pre-wrap"><span style="font-variant: small-caps">[PreFiX] </span>MiXeD Title / SUFFIX!</h1>"#,
    ), "{chapter}");
    assert!(
        entry(&epub, "EPUB/contents.xhtml")
            .contains(r#"<a href="chapter-1.xhtml">[PreFiX] MiXeD Title / SUFFIX!</a>"#,)
    );

    store_layouts(&mut settings, key, |layouts| {
        let layout = &mut layouts[0];
        layout.include_title = false;
        layout.title_case = HeadingCase::Lowercase;
        layout.title_prefix = "ﬀß [".into();
        layout.title_prefix_case = HeadingCase::Uppercase;
        layout.title_suffix = "ÉcHo]".into();
        layout.title_suffix_case = HeadingCase::SmallCaps;
    });
    settings
        .export_ebook(&project, sections(), "Heading Case", &epub)
        .unwrap();
    let chapter = entry(&epub, "EPUB/chapter-1.xhtml");
    assert!(chapter.contains(
        r#"<h1 style="white-space: pre-wrap">FFSS [<span style="font-variant: small-caps">ÉcHo]</span></h1>"#,
    ), "{chapter}");
    let nav = entry(&epub, "EPUB/contents.xhtml");
    assert!(
        nav.contains(r#"<a href="chapter-1.xhtml">MiXeD Title</a>"#),
        "{nav}"
    );
}

#[test]
fn screenplay_heading_case_overrides_default_uppercase_for_included_parts() {
    for (output, preset) in [
        (CompileFormat::PlainText, CompilePreset::PlainTextScreenplay),
        (CompileFormat::Print, CompilePreset::ScriptOrScreenplay),
    ] {
        let fixture = Fixture::new();
        let (mut project, mut settings, key) = affix_project(
            &fixture,
            [
                (affix_layout(true, true, PREFIX, SUFFIX), TITLE, BODY),
                (affix_layout(true, true, PREFIX, SUFFIX), TITLE, BODY),
                (affix_layout(false, true, PREFIX, SUFFIX), TITLE, BODY),
            ],
            output,
        );
        let mut format =
            CustomFormat::from_preset("Screenplay heading case".into(), preset, &settings);
        format.id = key.id;
        format.section_layouts = settings.custom_section_layouts().to_vec();
        format.section_layouts[0].title_case = HeadingCase::Lowercase;
        format.section_layouts[2].title_case = HeadingCase::Lowercase;
        let key = settings
            .store_custom_format(Some(key), CustomFormatScope::Project, format)
            .unwrap();
        assert!(settings.select_custom_format(key));
        assert_eq!(settings.preset(), preset);

        let mut built_in = crate::project::Item::new(TITLE, crate::project::Kind::Text);
        built_in.text = BODY.into();
        project.items[0].children.push(built_in);
        let expected = [
            format!("[PreFiX] mixed title / SuFfIx!\n\n{BODY}"),
            format!("[PREFIX] MIXED TITLE / SUFFIX!\n\n{BODY}"),
            format!("[PREFIX]  / SUFFIX!\n\n{BODY}"),
            format!("MIXED TITLE\n\n{BODY}"),
        ];
        if output == CompileFormat::PlainText {
            assert_eq!(
                affix_plain(&fixture, &project, &settings, None),
                expected.join("\n\n"),
            );
        } else {
            let sections = project.items[0]
                .children
                .iter()
                .map(section)
                .collect::<Vec<_>>();
            assert_eq!(
                settings
                    .renderer(&project, "Screenplay")
                    .render_sections(&sections),
                [expected.join("\n\n")]
            );
        }
    }
}
