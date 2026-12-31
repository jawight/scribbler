use std::{
    fs,
    path::{Path, PathBuf},
};

use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::NSString;
use uuid::Uuid;

use crate::{
    compile::{CompileFormat, CompileSection, CompileSectionRole, CompileSettings, SectionLayout},
    print::{PageLayout, PageMargins, PdfBody, write_compiled_pdf_with_body},
    project::{Item, Kind, Project},
    rich_text::{
        AnnotationKind, FontFormat, FormatChange, ParagraphFormat, ParagraphKeep, ParagraphTabStop,
        RichText,
    },
    scriptwriting::{
        CustomElement, CustomElementDetails, Element, ElementFormat, MarginNumbering,
        ScriptDocument, ScriptFormat,
    },
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("scribbler-scn-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn geometry(index: i32) -> ParagraphFormat {
    ParagraphFormat {
        left_inset_twips: 400 + index * 120,
        ..Default::default()
    }
}

fn role(index: u32, placement: MarginNumbering) -> CustomElement {
    CustomElement {
        id: index,
        label: format!("Role {index}"),
        shortcut: None,
        rules: ElementFormat::new(0, false, Element::GeneralText, Element::GeneralText),
        paragraph: geometry(index as i32),
        details: CustomElementDetails {
            numbering: placement.saved(),
            ..Default::default()
        },
    }
}

fn item(text: &str, styles: &[ParagraphFormat], script: bool) -> Item {
    let mut item = Item::new("Test Document", Kind::Text);
    item.text = text.into();
    item.script = script.then(|| ScriptDocument::from_body(text));
    let mut rich = RichText::default();
    for (start, style) in crate::ebook::paragraph_starts(text).zip(styles) {
        rich.apply_paragraph_style(start, style.clone());
    }
    item.rich_text = Some(rich);
    item
}

fn project(format: Option<ScriptFormat>, items: Vec<Item>) -> Project {
    let mut project = Project::new("Numbering");
    project.script_format = format;
    project.items[0].children = items;
    project
}

fn format(roles: Vec<CustomElement>) -> Option<ScriptFormat> {
    ScriptFormat::custom("Numbering".into(), roles)
}

fn sections(items: &[Item]) -> Vec<CompileSection<'_>> {
    items
        .iter()
        .map(|item| CompileSection {
            item,
            role: CompileSectionRole::MainText,
        })
        .collect()
}

fn compile(
    project: &Project,
    settings: &CompileSettings,
    items: &[Item],
    path: &Path,
) -> (Vec<(usize, bool, bool)>, Vec<String>) {
    let sections = sections(items);
    let mut renderer = settings.renderer(project, "");
    let sections = renderer.render_sections(&sections);
    let body: Vec<_> = sections.iter().map(AsRef::as_ref).collect();
    let numbers: Vec<_> = renderer
        .page_script_numbers()
        .iter()
        .map(|mark| (mark.number, mark.left, mark.right))
        .collect();
    write_compiled_pdf_with_body(
        &body,
        PdfBody {
            footnotes: renderer.page_footnotes(),
            formats: renderer.page_formats(),
            paragraphs: renderer.page_paragraphs(),
            script_numbers: renderer.page_script_numbers(),
            ..Default::default()
        },
        &settings.page_layout,
        &|_| None,
        path,
    )
    .unwrap();
    let pages = pdf_pages(path);
    eprintln!("{numbers:?} {pages:?}");
    (numbers, pages)
}

fn pdf_document(path: &Path) -> Retained<AnyObject> {
    let bytes = fs::read(path).unwrap();
    // PDFKit retains the copied data for the lifetime of the document.
    unsafe {
        let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
        msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data]
    }
}

fn pdf_pages(path: &Path) -> Vec<String> {
    let document = pdf_document(path);
    // PDFKit returns a retained page and a nullable string for blank pages.
    unsafe {
        let count: usize = msg_send![&*document, pageCount];
        (0..count)
            .map(|index| {
                let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: index];
                let text: Option<Retained<NSString>> = msg_send![&*page, string];
                text.map_or_else(String::new, |text| text.to_string())
            })
            .collect()
    }
}

fn words(pages: &[String]) -> Vec<&str> {
    pages
        .iter()
        .flat_map(|text| text.split_whitespace())
        .collect()
}

#[test]
fn scn_t01_destinations_and_source() {
    use MarginNumbering::*;
    let fixture = Fixture::new();
    let source = item(
        "Hidden\nInset\nOpposite\nPaired\nUnmatched\nInvisible\nLocal\nRemote\nTwin",
        &[0, 1, 2, 3, 4, 0, 1, 2, 3].map(geometry),
        true,
    );
    let original = serde_json::to_value(&source).unwrap();
    let project = project(
        format(
            [Off, Left, Right, Both]
                .into_iter()
                .enumerate()
                .map(|(index, placement)| role(index as u32, placement))
                .collect(),
        ),
        vec![source],
    );
    let children = &project.items[0].children;
    let expected = [
        (1, true, false),
        (2, false, true),
        (3, true, true),
        (4, true, false),
        (5, false, true),
        (6, true, true),
    ];
    for target in [CompileFormat::Pdf, CompileFormat::Print] {
        let settings = CompileSettings {
            format: target,
            ..Default::default()
        };
        let (numbers, pages) = compile(&project, &settings, children, &fixture.path("body.pdf"));
        assert_eq!(numbers, expected);
        let digits: Vec<_> = words(&pages)
            .into_iter()
            .filter(|word| word.bytes().all(|byte| byte.is_ascii_digit()))
            .collect();
        assert_eq!(digits, ["1", "2", "3", "3", "4", "5", "6", "6"]);
    }
    for target in [
        CompileFormat::PlainText,
        CompileFormat::Rtf,
        CompileFormat::MultiMarkdownPdf,
        CompileFormat::FinalDraft,
        CompileFormat::Fountain,
    ] {
        let settings = CompileSettings {
            format: target,
            ..Default::default()
        };
        let contents = sections(children);
        let mut renderer = settings.renderer(&project, "");
        let body = renderer.render_sections(&contents);
        assert!(renderer.page_script_numbers().is_empty());
        assert!(!body.join("\n").bytes().any(|byte| byte.is_ascii_digit()));
        let path = fixture.path(if target == CompileFormat::Rtf {
            "unmarked.rtf"
        } else {
            "unmarked"
        });
        let exported = match target {
            CompileFormat::PlainText => {
                renderer.export_plain_text(&contents, &path).unwrap();
                true
            }
            CompileFormat::Rtf => {
                settings
                    .export_rtf_with_author_defaults(
                        &project,
                        contents.into_iter(),
                        "",
                        None,
                        &path,
                    )
                    .unwrap();
                assert_eq!(
                    crate::interchange::import_file(&path).unwrap().text.trim(),
                    children[0].text
                );
                false
            }
            CompileFormat::FinalDraft => {
                renderer
                    .export_final_draft(&contents, Default::default(), &path)
                    .unwrap();
                true
            }
            CompileFormat::Fountain => {
                renderer.export_fountain(&contents, &path).unwrap();
                true
            }
            CompileFormat::MultiMarkdownPdf => {
                let prepared = settings
                    .prepare_multimarkdown_latex(&project, contents.into_iter(), "", None)
                    .unwrap();
                let pdf = fixture.path("multimarkdown.pdf");
                match prepared.publish(&pdf, |_| Some(false)) {
                    Ok(Some(_)) => {
                        let pages = pdf_pages(&pdf);
                        assert!(!pages.join("").bytes().any(|byte| byte.is_ascii_digit()));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        eprintln!("SCN-T01 MultiMarkdown PDF artifact blocked: {error}");
                    }
                    result => panic!(
                        "Unexpected MultiMarkdown PDF result: {}",
                        result.err().unwrap()
                    ),
                }
                false
            }
            _ => unreachable!(),
        };
        if exported {
            let body = fs::read_to_string(path).unwrap();
            for line in children[0].text.lines() {
                assert!(body.contains(line), "{body:?}");
                for digit in 1..=6 {
                    assert!(!body.contains(&format!("{digit}\t{line}")));
                    assert!(!body.contains(&format!("{line}\t{digit}")));
                }
            }
        }
    }
    assert_eq!(serde_json::to_value(&children[0]).unwrap(), original);
    assert_eq!(
        project
            .script_format
            .as_ref()
            .unwrap()
            .margin_numbering(Element::Custom(3)),
        Both
    );
}

#[test]
fn scn_t02_scope_and_job_reset() {
    use MarginNumbering::*;
    let fixture = Fixture::new();
    let project = project(
        format(vec![role(0, Left), role(1, Right)]),
        vec![
            item(
                "First Ordinary <$n>\nSecond",
                &[geometry(0), geometry(1)],
                true,
            ),
            item("\x0cThird\nFourth", &[geometry(0), geometry(1)], true),
            item("Excluded", &[geometry(0)], true),
        ],
    );
    let settings = CompileSettings {
        format: CompileFormat::Pdf,
        ..Default::default()
    };
    let children = &project.items[0].children;
    let path = fixture.path("body.pdf");
    let (numbers, pages) = compile(&project, &settings, &children[..2], &path);
    assert_eq!(
        numbers,
        [
            (1, true, false),
            (2, false, true),
            (3, true, false),
            (4, false, true)
        ]
    );
    assert_eq!(pages.len(), 2);
    assert_eq!(
        words(&pages),
        [
            "1", "First", "Ordinary", "1", "Second", "2", "3", "Third", "Fourth", "4"
        ]
    );
    assert_eq!(
        compile(&project, &settings, &children[..2], &path),
        (numbers, pages)
    );
    let (numbers, pages) = compile(&project, &settings, &children[1..2], &path);
    assert_eq!(numbers, [(1, true, false), (2, false, true)]);
    assert_eq!(words(&pages), ["1", "Third", "Fourth", "2"]);
}

#[test]
fn scn_t03_equal_ranges_prose_and_notes() {
    let fixture = Fixture::new();
    let mut scripted = item(
        "Adjacent\nSame\nDifferent\nRepeated",
        &[0, 0, 1, 0].map(geometry),
        true,
    );
    scripted.notes = Some("Document Notes".into());
    let project = project(
        format(vec![role(0, MarginNumbering::Left)]),
        vec![scripted, item("Matching Prose", &[geometry(0)], false)],
    );
    let mut settings = CompileSettings {
        format: CompileFormat::Pdf,
        suppress_section_subtitles: true,
        notes_after_text: true,
        ..Default::default()
    };
    let children = &project.items[0].children;
    settings.set_item_layout(children[0].id, Some(SectionLayout::TextAndNotes));
    let path = fixture.path("body.pdf");
    let (numbers, pages) = compile(&project, &settings, children, &path);
    assert_eq!(
        numbers,
        [(1, true, false), (2, true, false), (3, true, false)]
    );
    assert_eq!(
        words(&pages),
        [
            "1",
            "Adjacent",
            "Same",
            "Different",
            "2",
            "Repeated",
            "Document",
            "Notes",
            "3",
            "Matching",
            "Prose"
        ]
    );
    let (numbers, pages) = compile(&project, &settings, &children[1..], &path);
    assert!(numbers.is_empty());
    assert_eq!(words(&pages), ["Matching", "Prose"]);
}

#[test]
fn scn_t04_fractional_indent_tabs_font_break_and_keep() {
    let fixture = Fixture::new();
    let mut numbered = role(0, MarginNumbering::Both);
    numbered.paragraph.left_inset_twips = 640;
    numbered.paragraph.first_line_offset_twips = 7;
    numbered.paragraph.tab_stops = vec![ParagraphTabStop::left(920), ParagraphTabStop::left(1950)];
    numbered.details.compile_prefix = "🌟".into();
    let line = "Cue\tAuthored tab and enough body text to wrap on narrow paper.";
    let text = format!("\x0c{line}\nFollower");
    let mut first_style = numbered.paragraph.clone();
    first_style.keep_with_next = ParagraphKeep::Atomic;
    let mut source = item(&text, &[first_style, geometry(2)], true);
    let rich = source.rich_text.as_mut().unwrap();
    for change in [FormatChange::Bold(true), FormatChange::Italic(true)] {
        rich.apply(&source.text, 0..2, change);
    }
    rich.apply_font(
        &source.text,
        0..2,
        FontFormat {
            family: "Courier-BoldOblique".into(),
            half_points: 24,
        },
    );
    rich.add_annotation(
        &source.text,
        1..line.len() + 1,
        AnnotationKind::Footnote,
        "Witness footnote",
    )
    .unwrap();
    let before = serde_json::to_value(&source).unwrap();
    let project = project(format(vec![numbered]), vec![source]);
    let children = &project.items[0].children;
    for (width, expected_wrap) in [(650_000, false), (325_000, true)] {
        let settings = CompileSettings {
            format: CompileFormat::Pdf,
            page_layout: PageLayout {
                paper_size_millipoints: Some([width, 150_000]),
                margins: Some(PageMargins {
                    left: 25,
                    right: 35,
                    top: 20,
                    bottom: 20,
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        let path = fixture.path("edge.pdf");
        let (numbers, pages) = compile(&project, &settings, children, &path);
        assert_eq!(numbers, [(1, true, true)]);
        assert!(pages[0].is_empty());
        let page = pages.iter().find(|page| page.contains("Cue")).unwrap();
        assert!(page.contains("Follower"), "{pages:?}");
        assert!(page.contains("Witness footnote"), "{pages:?}");
        let document = pdf_document(&path);
        let page_index = pages.iter().position(|p| p.contains("Cue")).unwrap();
        let (left, right, body, authored) = unsafe {
            use objc2_foundation::{NSRange, NSRect};
            let page_obj: Retained<AnyObject> = msg_send![&*document, pageAtIndex: page_index];
            let bounds = |offset: usize, len: usize| -> NSRect {
                let location = page[..offset].encode_utf16().count();
                let selection: Retained<AnyObject> =
                    msg_send![&*page_obj, selectionForRange: NSRange::new(location, len)];
                msg_send![&*selection, boundsForPage: &*page_obj]
            };
            let first_digit = page.find('1').unwrap();
            let offset = page[..first_digit].encode_utf16().count();
            let selection: Retained<AnyObject> =
                msg_send![&*page_obj, selectionForRange: NSRange::new(offset, 1)];
            let attribute: Retained<NSString> = NSString::from_str("NSFont");
            let attributed: Retained<AnyObject> = msg_send![&*selection, attributedString];
            let font: Retained<AnyObject> = msg_send![&*attributed, attribute: &*attribute, atIndex: 0_usize, effectiveRange: std::ptr::null_mut::<NSRange>()];
            let font_name: Retained<NSString> = msg_send![&*font, fontName];
            let font_name = font_name.to_string();
            assert!(font_name.ends_with("Courier"), "{font_name}");
            let rightmost = page
                .match_indices('1')
                .map(|(index, _)| bounds(index, 1))
                .max_by(|a, b| a.origin.x.total_cmp(&b.origin.x))
                .unwrap();
            (
                bounds(first_digit, 1),
                rightmost,
                bounds(page.find('🌟').unwrap(), 2),
                bounds(page.find("Authored").unwrap(), 8),
            )
        };
        eprintln!(
            "paper={width} left={left:?} right={right:?} body={body:?} authored={authored:?}"
        );
        assert!((left.origin.x - 25.0).abs() < 1.5);
        assert!((body.origin.x - 57.0).abs() < 1.5);
        assert!(
            (right.origin.x + right.size.width - (f64::from(width) / 1000.0 - 35.0)).abs() < 1.5
        );
        assert_eq!((right.origin.y - left.origin.y).abs() > 5.0, expected_wrap);
        assert!(authored.origin.x > body.origin.x);
    }
    assert_eq!(serde_json::to_value(&children[0]).unwrap(), before);
}

fn write_legacy(path: &Path) {
    use plist::{Dictionary, Value};
    let placements = [
        Some(1),
        Some(4),
        Some(2),
        Some(0),
        Some(3),
        None,
        Some(9),
        Some(-3),
        Some(1),
    ];
    let rows = placements
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            let mut role = Dictionary::new();
            role.insert(
                "KBScriptElementTitleKey".into(),
                Value::String(format!("Role {index}")),
            );
            role.insert(
                "KBScriptElementHeadIndentInInchesKey".into(),
                Value::Real((index + 1) as f64 / 4.0),
            );
            if let Some(value) = value {
                role.insert(
                    "KBScriptElementCompileNumberingType".into(),
                    Value::Integer(value.into()),
                );
            }
            Value::Dictionary(role)
        })
        .collect();
    let mut root = Dictionary::new();
    root.insert("SCRScriptSettingsElementsKey".into(), Value::Array(rows));
    Value::Dictionary(root).to_file_xml(path).unwrap();
}

#[test]
fn scn_t05_current_legacy_reopen_and_fallback() {
    use MarginNumbering::*;
    let fixture = Fixture::new();
    let current = fixture.path("Current.xml");
    let mut xml = String::from(
        "<ScrivenerScriptFormat><Name>Current</Name><Units>Points</Units><ScriptElements>",
    );
    for (i, placement) in [
        Some("lEfT"),
        None,
        Some("rIgHt MaRgIn"),
        Some("Unknown"),
        Some("BoTH"),
        Some("Off"),
    ]
    .into_iter()
    .enumerate()
    {
        let numbering = placement.map_or_else(String::new, |value| {
            format!("<Numbering>{value}</Numbering>")
        });
        xml.push_str(&format!("<Element><Title>Role {i}</Title><ParagraphFormat><Indent>{}</Indent>{numbering}</ParagraphFormat></Element>", 15+i*6));
    }
    xml.push_str("</ScriptElements></ScrivenerScriptFormat>");
    fs::write(&current, &xml).unwrap();
    let scriv = fixture.path("Legacy.scriv");
    fs::create_dir_all(scriv.join("Settings")).unwrap();
    fs::create_dir_all(scriv.join("Files/Data")).unwrap();
    let legacy = scriv.join("Settings/scriptformat.xml");
    write_legacy(&legacy);
    let [draft, research, trash] = std::array::from_fn(|_| Uuid::new_v4());
    fs::write(scriv.join("Legacy.scrivx"), format!(
        "<ScrivenerProject Version=\"2.0\"><Binder><BinderItem UUID=\"{draft}\" Type=\"DraftFolder\"/><BinderItem UUID=\"{research}\" Type=\"ResearchFolder\"/><BinderItem UUID=\"{trash}\" Type=\"TrashFolder\"/></Binder></ScrivenerProject>"
    )).unwrap();
    let current_format = crate::interchange::import_script_format_template(&current).unwrap();
    let legacy_format = crate::interchange::import_scrivener(&scriv)
        .unwrap()
        .script_format
        .unwrap();
    let legacy_original = fs::read(&legacy).unwrap();
    for (name, format, expected, numeric) in [
        (
            "Current",
            current_format,
            vec![Left, Off, Right, Off, Both, Off],
            vec![1, 2, 3],
        ),
        (
            "Legacy",
            legacy_format,
            vec![
                Left,
                Historical(4),
                Right,
                Off,
                Both,
                Off,
                Historical(9),
                Historical(-3),
                Left,
            ],
            vec![1, 3, 4, 7],
        ),
    ] {
        let lines = [
            "Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota",
        ];
        let styles: Vec<_> = format
            .ordered_elements()
            .iter()
            .map(|&role| format.paragraph_format(role))
            .collect();
        let project = project(
            Some(format),
            vec![item(&lines[..styles.len()].join("\n"), &styles, true)],
        );
        let saved = fixture.path(&format!("{name}.scribbler"));
        project.write(&saved).unwrap();
        let reopened = Project::read(&saved).unwrap();
        let reopened_format = reopened.script_format.as_ref().unwrap();
        for (index, placement) in expected.into_iter().enumerate() {
            assert_eq!(
                reopened_format.margin_numbering(Element::Custom(index as u32)),
                placement
            );
        }
        let settings = CompileSettings {
            format: CompileFormat::Pdf,
            ..Default::default()
        };
        let (numbers, pages) = compile(
            &reopened,
            &settings,
            &reopened.items[0].children,
            &fixture.path("settings.pdf"),
        );
        let actual: Vec<_> = numbers.iter().map(|mark| mark.0).collect();
        assert_eq!(actual, numeric);
        let shown: Vec<_> = words(&pages)
            .into_iter()
            .filter_map(|word| word.parse::<usize>().ok())
            .collect();
        let expected: Vec<_> = numbers
            .into_iter()
            .flat_map(|(value, left, right)| {
                [left.then_some(value), right.then_some(value)]
                    .into_iter()
                    .flatten()
            })
            .collect();
        assert_eq!(shown, expected);
    }
    assert_eq!(fs::read(&current).unwrap(), xml.as_bytes());
    assert_eq!(fs::read(&legacy).unwrap(), legacy_original);

    fs::remove_file(&legacy).unwrap();
    let imported = crate::interchange::import_scrivener(&scriv).unwrap();
    let fresh = Project::new("Fresh");
    let fallback = ScriptFormat::fallback_screenplay();
    let roles = [
        Element::Scene,
        Element::Action,
        Element::Character,
        Element::Dialogue,
        Element::Parenthetical,
        Element::Transition,
        Element::Shot,
    ];
    let body = item(
        "Scene\nAction\nCharacter\nDialogue\nParenthetical\nTransition\nShot",
        &roles.map(|role| fallback.paragraph_format(role)),
        true,
    );
    for project in [imported, fresh] {
        assert!(project.script_format.is_none());
        let settings = CompileSettings {
            format: CompileFormat::Pdf,
            ..Default::default()
        };
        let (numbers, _) = compile(
            &project,
            &settings,
            std::slice::from_ref(&body),
            &fixture.path("fallback.pdf"),
        );
        assert_eq!(
            numbers,
            [
                (1, true, false),
                (2, true, false),
                (4, true, false),
                (6, true, false)
            ]
        );
    }
}
