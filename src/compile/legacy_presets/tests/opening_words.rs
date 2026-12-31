use super::*;
use crate::{
    compile::{EbookSeparator, LayoutSeparators, SectionSeparators},
    rich_text::{CharacterFormat, FormatSpan, RichText},
};
use std::{borrow::Cow, process::Command};

const COUNT: &str = "SCRMainTextWordsToUppercaseInNewSectionsKey";
const CAPS: &str = "SCRMainTextUppercaseFirstWordsUseSmallCapsKey";

fn choices(layout: &CustomSectionLayout) -> (u8, bool, bool) {
    (
        layout.opening_word_count,
        layout.opening_words_small_caps,
        layout.opening_words_without_break,
    )
}

fn store(
    settings: &mut CompileSettings,
    key: crate::compile::CustomFormatKey,
    edit: impl FnOnce(&mut CustomFormat),
) {
    let mut format = settings
        .custom_formats(CustomFormatScope::Project)
        .next()
        .unwrap()
        .clone();
    edit(&mut format);
    settings
        .store_custom_format(Some(key), CustomFormatScope::Project, format)
        .unwrap();
    assert!(settings.select_custom_format(key));
}

fn reopen(fixture: &Fixture, project: &Project, settings: &CompileSettings) -> CompileSettings {
    let mut project = project.clone();
    let path = fixture.path("Opening Words.scribbler");
    project.compile_settings = Some(settings.clone());
    project.write(&path).unwrap();
    let mut settings = Project::read(path).unwrap().compile_settings.unwrap();
    settings.normalize_custom_selection();
    settings
}

fn row(count: Option<Value>, caps: Option<Value>) -> Value {
    let Value::Dictionary(mut row) = affix_layout(false, true, "", "") else {
        unreachable!()
    };
    if let Some(count) = count {
        row.insert(COUNT.into(), count);
    }
    if let Some(caps) = caps {
        row.insert(CAPS.into(), caps);
    }
    row.into()
}

fn rendered(project: &Project, settings: &CompileSettings) -> Vec<String> {
    let sections = project.items[0]
        .children
        .iter()
        .map(section)
        .collect::<Vec<_>>();
    settings
        .renderer(project, "Opening Words")
        .render_sections(&sections)
        .into_iter()
        .map(Cow::into_owned)
        .collect()
}

fn archive_entry(path: &Path, entry: &str) -> String {
    let result = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(path)
        .arg(entry)
        .output()
        .unwrap();
    assert!(result.status.success(), "{entry}: {:?}", result.stderr);
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn cow_t01_save_reopen_cancel_zero_and_input_validation() {
    let fixture = Fixture::new();
    let (project, mut settings, key) = affix_project(
        &fixture,
        [(row(None, None), "Heading", "first second third")],
        CompileFormat::PlainText,
    );
    let mut new = CustomSectionLayout::new("New layout".into());
    assert_eq!(choices(&new), (0, false, false));
    new.opening_word_count = CustomSectionLayout::parse_opening_word_count("1").unwrap();
    new.opening_words_small_caps = true;
    new.opening_words_without_break = true;
    store(&mut settings, key, |format| {
        let layout = &mut format.section_layouts[0];
        new.id = layout.id;
        *layout = new;
    });
    settings = reopen(&fixture, &project, &settings);
    assert_eq!(
        choices(&settings.custom_section_layouts()[0]),
        (1, true, true)
    );
    assert_eq!(
        affix_plain(&fixture, &project, &settings, None),
        "FIRST second third"
    );
    let mut canceled = settings.custom_section_layouts()[0].clone();
    canceled.opening_word_count = 9;
    canceled.opening_words_small_caps = false;
    canceled.opening_words_without_break = false;
    assert_ne!(
        choices(&canceled),
        choices(&settings.custom_section_layouts()[0])
    );
    drop(canceled);
    assert_eq!(
        choices(&settings.custom_section_layouts()[0]),
        (1, true, true)
    );
    for input in ["-1", "0.5", "11", "999", "no", ""] {
        assert_eq!(
            CustomSectionLayout::parse_opening_word_count(input),
            None,
            "{input}"
        );
    }
    assert_eq!(
        CustomSectionLayout::parse_opening_word_count("10"),
        Some(10)
    );
    store(&mut settings, key, |format| {
        format.section_layouts[0].opening_word_count = 0;
    });
    settings = reopen(&fixture, &project, &settings);
    assert_eq!(
        choices(&settings.custom_section_layouts()[0]),
        (0, true, true)
    );
    assert_eq!(
        affix_plain(&fixture, &project, &settings, None),
        "first second third"
    );
}

#[test]
fn cow_t02_legacy_fields_import_independently_and_source_is_unchanged() {
    let fixture = Fixture::new();
    let variants = [
        (
            Some(0_i64.into()),
            Some(true.into()),
            (0, true, false),
            None,
        ),
        (
            Some(1_i64.into()),
            Some(false.into()),
            (1, false, false),
            None,
        ),
        (
            Some(3_i64.into()),
            Some(true.into()),
            (3, true, false),
            None,
        ),
        (None, None, (0, false, false), None),
        (
            Some((-1_i64).into()),
            Some(true.into()),
            (0, true, false),
            Some(COUNT),
        ),
        (
            Some(Value::Real(1.5)),
            Some(true.into()),
            (0, true, false),
            Some(COUNT),
        ),
        (
            Some("three".into()),
            Some(true.into()),
            (0, true, false),
            Some(COUNT),
        ),
        (
            Some(11_i64.into()),
            Some(true.into()),
            (0, true, false),
            Some(COUNT),
        ),
        (
            Some(3_i64.into()),
            Some("yes".into()),
            (3, false, false),
            Some(CAPS),
        ),
    ];
    for (count, caps, expected, warning) in variants {
        let path = fixture.path("Legacy.plist");
        let rows = [
            row(count, caps),
            row(Some(1_i64.into()), Some(false.into())),
        ];
        write_preset(
            &path,
            &[(LAYOUT_FAMILIES[2].0, rows.to_vec().into())],
            false,
        );
        let bytes = fs::read(&path).unwrap();
        let catalog = CompileSettings::default();
        let draft = CustomFormat::read_legacy_preset(&path).unwrap();
        assert_eq!(choices(&draft.section_layouts[0]), expected);
        assert_eq!(choices(&draft.section_layouts[1]), (1, false, false));
        let warnings = &draft.legacy_options.as_ref().unwrap().unsupported;
        assert_eq!(
            warnings,
            &warning
                .into_iter()
                .map(|key| format!("Text (Level 1): {key}"))
                .collect::<Vec<_>>()
        );
        drop(draft);
        assert_eq!(
            catalog.custom_formats(CustomFormatScope::Project).count(),
            0
        );
        let (project, settings, key) = affix_project(
            &fixture,
            rows.into_iter()
                .zip(["Body A", "Body B"])
                .map(|(row, title)| (row, title, "one two three four")),
            CompileFormat::PlainText,
        );
        let mut reopened = reopen(&fixture, &project, &settings);
        assert_eq!(choices(&reopened.custom_section_layouts()[0]), expected);
        assert_eq!(
            choices(&reopened.custom_section_layouts()[1]),
            (1, false, false)
        );
        let imported = affix_plain(&fixture, &project, &reopened, None);
        store(&mut reopened, key, |format| {
            for (layout, (count, caps, without_break)) in format
                .section_layouts
                .iter_mut()
                .zip([expected, (1, false, false)])
            {
                let mut equivalent = CustomSectionLayout::new(layout.name.clone());
                equivalent.id = layout.id;
                equivalent.opening_word_count = count;
                equivalent.opening_words_small_caps = caps;
                equivalent.opening_words_without_break = without_break;
                *layout = equivalent;
            }
        });
        assert_eq!(affix_plain(&fixture, &project, &reopened, None), imported);
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn cow_t03_hard_and_soft_separators_and_body_exclusions() {
    let fixture = Fixture::new();
    let (mut project, mut settings, key) = affix_project(
        &fixture,
        [
            (row(Some(2_i64.into()), None), "First", "one two first"),
            (row(Some(2_i64.into()), None), "Second", "three four later"),
        ],
        CompileFormat::PlainText,
    );
    for override_break in [false, true] {
        for (separator, hard) in [
            (SectionSeparator::PageBreak, true),
            (SectionSeparator::Double, false),
            (SectionSeparator::Custom("***".into()), false),
        ] {
            settings.section_separators = Some(SectionSeparators::default());
            store(&mut settings, key, |format| {
                let layout = &mut format.section_layouts[1];
                layout.opening_words_without_break = override_break;
                layout.separators = Some(SectionSeparatorSet {
                    before: separator,
                    ..Default::default()
                });
            });
            let output = affix_plain(&fixture, &project, &settings, None);
            assert!(output.contains("ONE TWO first"), "{output}");
            let expected = if hard || override_break {
                "THREE FOUR later"
            } else {
                "three four later"
            };
            assert!(output.ends_with(expected), "{output}");
        }
    }
    let second_id = project.items[0].children[1].id;
    settings.set_item_layout(second_id, Some(SectionLayout::AsIs));
    assert!(affix_plain(&fixture, &project, &settings, None).ends_with("three four later"));
    settings.set_item_layout(second_id, None);
    store(&mut settings, key, |format| {
        format.section_layouts[1].include_title = true;
        format.section_layouts[1].include_text = false;
    });
    assert!(affix_plain(&fixture, &project, &settings, None).ends_with("Second"));
    store(&mut settings, key, |format| {
        format.section_layouts[1].include_text = true;
        format.set_output_supported(CompileFormat::Ebook, true);
    });
    project.items[0].children[1].text.clear();
    assert!(
        affix_plain(&fixture, &project, &settings, None)
            .trim_end()
            .ends_with("Second")
    );
    project.items[0].children[1].text = "three four later".into();

    settings.switch_output(CompileFormat::Ebook);
    assert!(settings.select_custom_format(key));
    let layout_id = settings.custom_section_layouts()[1].id;
    let path = fixture.path("Boundaries.epub");
    for override_break in [false, true] {
        store(&mut settings, key, |format| {
            format.section_layouts[1].opening_words_without_break = override_break;
        });
        for (separator, hard) in [
            (EbookSeparator::SectionBreak, true),
            (EbookSeparator::EmptyLine, false),
            (EbookSeparator::Custom("***".into()), false),
        ] {
            settings.ebook_separators.layouts.insert(
                SectionLayout::Custom(layout_id),
                LayoutSeparators {
                    before: Some(separator),
                    ..Default::default()
                },
            );
            settings
                .export_ebook(
                    &project,
                    project.items[0].children.iter().map(section),
                    "Boundaries",
                    &path,
                )
                .unwrap();
            assert!(archive_entry(&path, "EPUB/chapter-1.xhtml").contains("ONE TWO first"));
            let chapter = if hard {
                "EPUB/chapter-2.xhtml"
            } else {
                "EPUB/chapter-1.xhtml"
            };
            let output = archive_entry(&path, chapter);
            let expected = if hard || override_break {
                "THREE FOUR later"
            } else {
                "three four later"
            };
            assert!(output.contains(expected), "{output}");
        }
    }
}

#[test]
fn cow_t04_only_main_text_changes_with_run_in_separate_and_hidden_headings() {
    let fixture = Fixture::new();
    let (mut project, mut settings, key) = affix_project(
        &fixture,
        [
            (
                row(Some(2_i64.into()), None),
                "run-in heading",
                "one two three",
            ),
            (
                row(Some(2_i64.into()), None),
                "separate heading",
                "one two three",
            ),
            (
                row(Some(2_i64.into()), None),
                "hidden heading",
                "one two three",
            ),
        ],
        CompileFormat::PlainText,
    );
    project.items[0].children[1].synopsis = Some("synopsis stays mixed".into());
    project.items[0].children[1].notes = Some("notes stay mixed".into());
    store(&mut settings, key, |format| {
        for layout in &mut format.section_layouts {
            layout.opening_words_without_break = true;
        }
        let layouts = &mut format.section_layouts;
        layouts[0].include_title = true;
        layouts[0].run_in_heading = true;
        layouts[1].include_title = true;
        layouts[1].include_synopsis = true;
        layouts[1].include_notes = true;
        format.set_output_supported(CompileFormat::Markdown, true);
        format.set_output_supported(CompileFormat::PandocWord, true);
    });
    let output = rendered(&project, &settings);
    assert_eq!(output[0], "run-in heading ONE TWO three");
    assert!(output[1].starts_with("separate heading"));
    assert!(output[1].contains("synopsis stays mixed"));
    assert!(output[1].contains("notes stay mixed"));
    assert!(output[1].contains("ONE TWO three"));
    assert_eq!(output[2], "ONE TWO three");
    store(&mut settings, key, |format| {
        for layout in &mut format.section_layouts {
            layout.opening_words_without_break = false;
        }
    });
    let output = rendered(&project, &settings);
    assert_eq!(output[0], "run-in heading ONE TWO three");
    assert!(output[1].contains("one two three"));
    assert_eq!(output[2], "one two three");
    settings.switch_output(CompileFormat::Markdown);
    assert!(settings.select_custom_format(key));
    assert!(
        rendered(&project, &settings)
            .join("\n")
            .contains("ONE TWO three")
    );
    settings.switch_output(CompileFormat::PandocWord);
    assert!(settings.select_custom_format(key));
    assert!(
        rendered(&project, &settings)
            .join("\n")
            .contains("one two three")
    );
    assert!(
        !rendered(&project, &settings)
            .join("\n")
            .contains("ONE TWO three")
    );
}

#[test]
fn cow_t05_word_boundaries_and_paragraph_clamp() {
    use crate::compile::opening_words;
    let test_cases = [
        ("  “Hello,” world!", 1, "  “Hello", "  “HELLO,” world!"),
        (
            "  “Hello,” world!",
            2,
            "  “Hello,” world",
            "  “HELLO,” WORLD!",
        ),
        ("Don't re-enter now.", 1, "Don't", "DON'T re-enter now."),
        ("Don't re-enter now.", 2, "Don't re", "DON'T RE-enter now."),
        ("😀 Smile now.", 1, "😀", "😀 Smile now."),
        ("😀 Smile now.", 2, "😀 Smile", "😀 SMILE now."),
        (
            "123,456.78 words here",
            1,
            "123,456.78",
            "123,456.78 words here",
        ),
        (
            "123,456.78 words here",
            2,
            "123,456.78 words",
            "123,456.78 WORDS here",
        ),
        ("e\u{301}lan second", 1, "e\u{301}lan", "E\u{301}LAN second"),
        (
            "first\r\nsecond paragraph",
            1,
            "first",
            "FIRST\r\nsecond paragraph",
        ),
        (
            "first\nsecond paragraph",
            2,
            "first",
            "FIRST\nsecond paragraph",
        ),
        (
            "first\nsecond paragraph",
            10,
            "first",
            "FIRST\nsecond paragraph",
        ),
    ];
    #[cfg(target_os = "macos")]
    for (body, first, second) in [
        ("中文写作 编译", "中文", "中文写作"),
        ("日本語の文字", "日本語", "日本語の"),
    ] {
        assert_eq!(&body[opening_words::range(body, 1)], first);
        assert_eq!(&body[opening_words::range(body, 2)], second);
    }
    let fixture = Fixture::new();
    for (body, count, selected, expected) in test_cases {
        assert_eq!(&body[opening_words::range(body, count)], selected);
        let (project, settings, _) = affix_project(
            &fixture,
            [(row(Some(i64::from(count).into()), None), "Heading", body)],
            CompileFormat::PlainText,
        );
        assert_eq!(affix_plain(&fixture, &project, &settings, None), expected);
    }
}

#[test]
fn cow_t06_fontless_rich_and_ebook_small_caps_preserve_source_and_styles() {
    let fixture = Fixture::new();
    let body = "MiXeD one two\nNext paragraph";
    let (mut project, mut settings, key) = affix_project(
        &fixture,
        [(row(Some(2_i64.into()), None), "Heading", body)],
        CompileFormat::PlainText,
    );
    project.items[0].children[0].rich_text = Some(RichText::from_spans(
        body,
        vec![
            FormatSpan {
                range: 0..5,
                format: CharacterFormat {
                    bold: true,
                    ..Default::default()
                },
            },
            FormatSpan {
                range: 10..13,
                format: CharacterFormat {
                    italic: true,
                    ..Default::default()
                },
            },
        ],
    ));
    let source = project.items[0].children[0].clone();
    let sections = || project.items[0].children.iter().map(section);
    for caps in [false, true] {
        settings.switch_output(CompileFormat::PlainText);
        store(&mut settings, key, |format| {
            format.section_layouts[0].opening_words_small_caps = caps;
            for output in [
                CompileFormat::Rtf,
                CompileFormat::Docx,
                CompileFormat::Ebook,
            ] {
                format.set_output_supported(output, true);
            }
        });
        assert_eq!(
            affix_plain(&fixture, &project, &settings, None),
            "MIXED ONE two\nNext paragraph"
        );
        settings.switch_output(CompileFormat::Rtf);
        assert!(settings.select_custom_format(key));
        let rtf = fixture.path("Opening.rtf");
        settings
            .export_rtf_with_author_defaults(&project, sections(), "Opening", None, &rtf)
            .unwrap();
        #[cfg(target_os = "macos")]
        {
            let decoded = Command::new("/usr/bin/textutil")
                .args(["-convert", "txt", "-stdout"])
                .arg(&rtf)
                .output()
                .unwrap();
            assert!(decoded.status.success(), "{:?}", decoded.stderr);
            let decoded = String::from_utf8(decoded.stdout).unwrap();
            assert!(
                decoded.lines().any(|line| line
                    == if caps {
                        "MiXeD one two"
                    } else {
                        "MIXED ONE two"
                    }),
                "{decoded}"
            );
            assert!(
                decoded.lines().any(|line| line == "Next paragraph"),
                "{decoded}"
            );
        }
        let rtf = fs::read_to_string(rtf).unwrap();
        let expected = if caps {
            r"{\b\scaps MiXeD}{\scaps  one}"
        } else {
            r"{\b MIXED} ONE"
        };
        assert!(rtf.contains(expected), "{rtf}");
        assert!(rtf.contains(r"{\i two}"), "{rtf}");
        assert!(rtf.contains("Next paragraph"));

        settings.switch_output(CompileFormat::Docx);
        assert!(settings.select_custom_format(key));
        let docx = fixture.path("Opening.docx");
        settings
            .export_word_processing_with_author_defaults(
                &project,
                sections(),
                "Opening",
                None,
                &docx,
            )
            .unwrap();
        let xml = archive_entry(&docx, "word/document.xml");
        assert_eq!(
            xml.matches("<w:smallCaps/>").count(),
            if caps { 2 } else { 0 },
            "{xml}"
        );
        assert!(
            xml.contains(if caps { ">MiXeD</w:t>" } else { ">MIXED</w:t>" }),
            "{xml}"
        );
        assert!(
            xml.contains("<w:i/>")
                && xml.contains(">two</w:t>")
                && xml.contains(">Next paragraph</w:t>"),
            "{xml}"
        );

        settings.switch_output(CompileFormat::Ebook);
        assert!(settings.select_custom_format(key));
        let epub = fixture.path("Opening.epub");
        settings
            .export_ebook(&project, sections(), "Opening", &epub)
            .unwrap();
        let html = archive_entry(&epub, "EPUB/chapter-1.xhtml");
        let expected = if caps {
            r#"<strong><span style="font-variant: small-caps">MiXeD</span></strong><span style="font-variant: small-caps"> one</span>"#
        } else {
            "<strong>MIXED</strong> ONE"
        };
        assert!(html.contains(expected), "{html}");
        assert!(
            html.contains("<em>two</em>") && html.contains("<p>Next paragraph</p>"),
            "{html}"
        );
    }
    assert_eq!(project.items[0].children[0], source);
}

#[test]
fn opening_word_expansion_keeps_metadata_and_runs_after_replacements() {
    use crate::{
        organization::ReferenceTarget,
        rich_text::{ParagraphFormat, ParagraphStyle},
    };

    let fixture = Fixture::new();
    let body = "ſtrange link\nsecond";
    let (mut project, mut settings, key) = affix_project(
        &fixture,
        [(row(Some(1_i64.into()), None), "heading", body)],
        CompileFormat::Rtf,
    );
    let item = &mut project.items[0].children[0];
    let mut rich = RichText::from_spans(
        body,
        vec![FormatSpan {
            range: 0..2,
            format: CharacterFormat {
                bold: true,
                ..Default::default()
            },
        }],
    );
    let link = body.find("link").unwrap();
    assert!(rich.set_link(
        body,
        link..link + 4,
        ReferenceTarget::External("https://example.com/".into())
    ));
    rich.set_paragraph_styles(vec![ParagraphStyle {
        start: body.find("second").unwrap(),
        format: ParagraphFormat {
            first_line_offset_twips: 360,
            ..Default::default()
        },
    }]);
    item.rich_text = Some(rich);
    store(&mut settings, key, |format| {
        format.section_layouts[0].include_title = true;
        format.section_layouts[0].run_in_heading = true;
        format.set_output_supported(CompileFormat::Ebook, true);
    });
    let sections = || project.items[0].children.iter().map(section);
    let rtf = fixture.path("Expansion.rtf");
    settings
        .export_rtf_with_author_defaults(&project, sections(), "Expansion", None, &rtf)
        .unwrap();
    let output = fs::read_to_string(rtf).unwrap();
    assert!(
        output.contains(r"{\f0\fs32\b heading}{\b  }{\b S}TRANGE "),
        "{output}"
    );
    assert!(output.contains(r"{\field{\*\fldinst HYPERLINK"), "{output}");
    assert!(output.contains(r"\fldrslt link"), "{output}");
    assert!(output.contains(r"\fi360\sb0\sa0 second"), "{output}");

    settings.switch_output(CompileFormat::Ebook);
    assert!(settings.select_custom_format(key));
    let epub = fixture.path("Expansion.epub");
    settings
        .export_ebook(&project, sections(), "Expansion", &epub)
        .unwrap();
    let output = archive_entry(&epub, "EPUB/chapter-1.xhtml");
    assert!(output.contains(r#"<strong>heading</strong> <strong>S</strong>TRANGE <a href="https://example.com/">link</a>"#), "{output}");
    assert!(output.contains("<p>second</p>"), "{output}");

    settings.replacements.push(crate::compile::Replacement {
        find: "ſtrange".into(),
        case_sensitive: true,
        replace: "two words".into(),
        ..Default::default()
    });
    settings
        .export_ebook(&project, sections(), "Expansion", &epub)
        .unwrap();
    let output = archive_entry(&epub, "EPUB/chapter-1.xhtml");
    assert!(output.contains(" TWO words "), "{output}");
    assert_eq!(project.items[0].children[0].text, body);
}
