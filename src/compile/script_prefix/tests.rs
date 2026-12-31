use std::{
    fs,
    path::{Path, PathBuf},
};

use super::super::*;
use crate::{
    organization::ReferenceTarget,
    project::Kind,
    rich_text::{Equation, FontFormat, FormatChange, ImageSource, ParagraphFormat, RichText},
    scriptwriting::{
        CustomElement, CustomElementDetails, Element, ElementFormat, ScriptDocument, ScriptFormat,
    },
};

struct Fixtures(PathBuf);

impl Fixtures {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-prefix-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }
}

impl Drop for Fixtures {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn style(inset: i32) -> ParagraphFormat {
    ParagraphFormat {
        left_inset_twips: inset,
        ..Default::default()
    }
}

fn role(id: u32, inset: i32, prefix: &str, print_only: bool) -> CustomElement {
    CustomElement {
        id,
        label: format!("Role {id}"),
        shortcut: None,
        rules: ElementFormat::new(0, false, Element::GeneralText, Element::GeneralText),
        paragraph: style(inset),
        details: CustomElementDetails {
            compile_prefix: prefix.into(),
            compile_prefix_print_only: print_only,
            ..Default::default()
        },
    }
}

fn manuscript(text: &str, insets: &[i32], script: bool) -> Item {
    let mut item = Item::new("Document", Kind::Text);
    item.text = text.into();
    item.script = script.then(|| ScriptDocument::from_body(text));
    let mut rich = RichText::default();
    for (start, inset) in crate::ebook::paragraph_starts(text).zip(insets) {
        rich.apply_paragraph_style(start, style(*inset));
    }
    item.rich_text = Some(rich);
    item
}

fn project(roles: Vec<CustomElement>, items: Vec<Item>) -> Project {
    let mut project = Project::new("Prefix test");
    project.script_format = ScriptFormat::custom("Test roles".into(), roles);
    project.items[0].children = items;
    project
}

fn sections(project: &Project) -> Vec<CompileSection<'_>> {
    project.items[0]
        .children
        .iter()
        .map(|item| CompileSection {
            item,
            role: CompileSectionRole::MainText,
        })
        .collect()
}

fn plain(project: &Project, settings: &CompileSettings, path: &Path) -> String {
    settings
        .renderer(project, "Fixture")
        .export_plain_text(&sections(project), path)
        .unwrap();
    fs::read_to_string(path).unwrap()
}

#[cfg(target_os = "macos")]
fn pdf(project: &Project, format: CompileFormat, path: &Path) -> String {
    let settings = CompileSettings {
        format,
        ..Default::default()
    };
    let mut renderer = settings.renderer(project, "Fixture");
    let rendered = renderer.render_sections(&sections(project));
    let pages = rendered.iter().map(AsRef::as_ref).collect::<Vec<_>>();
    crate::print::write_compiled_pdf_with_formats(
        &pages,
        renderer.page_footnotes(),
        renderer.page_formats(),
        &settings.resolved_page_layout(project),
        &|_| None,
        path,
    )
    .unwrap();
    pdf_text(path)
}

#[cfg(target_os = "macos")]
fn pdf_text(path: &Path) -> String {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSString;

    let bytes = fs::read(path).unwrap();
    // NSData copies the bytes. Each retained PDFKit object lives through extraction.
    unsafe {
        let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
        let document: Retained<AnyObject> =
            msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
        let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: 0_usize];
        let text: Retained<NSString> = msg_send![&*page, string];
        text.to_string()
    }
}

#[test]
fn scp_t01_plain_text_selects_manuscript_paragraphs_without_mutating_source() {
    let fixtures = Fixtures::new();
    let mut script = manuscript(
        "First\nSecond\nUnmatched\nEmpty setting",
        &[100, 100, 300, 200],
        true,
    );
    script.notes = Some("Matching notes".into());
    let body_before = script.text.clone();
    let rich_before = script.rich_text.clone();
    let notes_before = script.notes.clone();
    let id = script.id;
    let prose = manuscript("Matching prose", &[100], false);
    let project = project(
        vec![role(0, 100, "§", false), role(1, 200, "", true)],
        vec![script, prose],
    );
    let mut settings = CompileSettings {
        format: CompileFormat::PlainText,
        notes_after_text: true,
        ..Default::default()
    };
    settings.set_item_layout(id, Some(SectionLayout::TextAndNotes));
    let output = plain(&project, &settings, &fixtures.path("compile.txt"));
    assert!(
        output.contains("§First\n§Second\nUnmatched\nEmpty setting"),
        "{output:?}"
    );
    assert!(output.contains("Matching notes"), "{output:?}");
    assert!(output.contains("Matching prose"), "{output:?}");
    assert_eq!(output.matches('§').count(), 2);
    let source = project.get(id).unwrap();
    assert_eq!(source.text, body_before);
    assert_eq!(source.rich_text, rich_before);
    assert_eq!(source.notes, notes_before);
}

#[test]
fn scp_t02_first_match_and_destination_gate() {
    let fixtures = Fixtures::new();
    let project = project(
        vec![
            role(0, 100, "FIRST-", false),
            role(1, 100, "SECOND-", false),
            role(2, 200, "OPEN-", false),
            role(3, 300, "PRINT-", true),
        ],
        vec![manuscript(
            "Duplicate\nUnrestricted\nRestricted",
            &[100, 200, 300],
            true,
        )],
    );
    let expected = |output: &str, restricted: bool| {
        assert!(output.contains("FIRST-Duplicate"), "{output:?}");
        assert!(!output.contains("SECOND-"), "{output:?}");
        assert!(output.contains("OPEN-Unrestricted"), "{output:?}");
        assert_eq!(
            output.contains("PRINT-Restricted"),
            restricted,
            "{output:?}"
        );
    };
    let settings = CompileSettings {
        format: CompileFormat::PlainText,
        ..Default::default()
    };
    expected(
        &plain(&project, &settings, &fixtures.path("compile.txt")),
        false,
    );
    let settings = CompileSettings {
        format: CompileFormat::MultiMarkdownPdf,
        ..Default::default()
    };
    expected(
        &settings
            .renderer(&project, "Fixture")
            .render_sections(&sections(&project))
            .join("\n"),
        false,
    );
    let prepared = settings
        .prepare_multimarkdown_latex(&project, sections(&project).into_iter(), "Fixture", None)
        .unwrap();
    let mmd_path = fixtures.path("mmd.pdf");
    match prepared.publish(&mmd_path, |_| Some(false)) {
        #[cfg(target_os = "macos")]
        Ok(Some(_)) => expected(&pdf_text(&mmd_path), false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            eprintln!("SCP-T02 MultiMarkdown PDF artifact blocked: {error}")
        }
        #[cfg(not(target_os = "macos"))]
        Ok(Some(_)) => eprintln!("SCP-T02 MultiMarkdown PDF text extraction requires PDFKit"),
        Err(error) => panic!("MultiMarkdown PDF export: {error}"),
        Ok(None) => panic!("MultiMarkdown PDF export did not publish a file"),
    }
    #[cfg(target_os = "macos")]
    {
        expected(
            &pdf(&project, CompileFormat::Pdf, &fixtures.path("builtin.pdf")),
            true,
        );
        expected(
            &pdf(
                &project,
                CompileFormat::Print,
                &fixtures.path("print-input.pdf"),
            ),
            true,
        );
    }
}

#[test]
fn scp_t03_literal_prefix_inherits_first_character_formats_without_moving_links_onto_prefix() {
    let fixtures = Fixtures::new();
    let prefix = "  é.! ";
    let mut item = manuscript("Body", &[100], true);
    let rich = item.rich_text.as_mut().unwrap();
    rich.apply(&item.text, 0..1, FormatChange::Bold(true));
    let font = FontFormat {
        family: "Courier".into(),
        half_points: 28,
    };
    rich.apply_font(&item.text, 0..1, font.clone());
    assert!(rich.set_link(
        &item.text,
        0..1,
        ReferenceTarget::External("https://example.com".into())
    ));
    let project = project(vec![role(0, 100, prefix, false)], vec![item]);
    let settings = CompileSettings {
        format: CompileFormat::Rtf,
        ..Default::default()
    };
    let item = &project.items[0].children[0];
    let rendered = settings.renderer(&project, "Fixture").render_parts(
        item,
        SectionLayout::Text,
        &NamedFootnotes::default(),
        None,
    );
    assert_eq!(rendered.text.as_deref().unwrap(), format!("{prefix}Body"));
    let range = 0..prefix.len() + 1;
    assert!(
        rendered
            .formats
            .iter()
            .any(|span| span.range == range && span.format.bold)
    );
    assert!(
        rendered
            .fonts
            .iter()
            .any(|span| span.range == range && span.format == font)
    );
    assert_eq!(rendered.links[0].range, prefix.len()..prefix.len() + 1);
    let rtf = fixtures.path("compile.rtf");
    settings
        .export_rtf_with_author_defaults(
            &project,
            sections(&project).into_iter(),
            "Fixture",
            None,
            &rtf,
        )
        .unwrap();
    let exported = crate::interchange::import_file(&rtf).unwrap();
    assert!(
        exported.text.contains(&format!("{prefix}Body")),
        "{:?}",
        exported.text
    );
    assert!(exported.rich_text.unwrap().format_at(0).bold);
    let settings = CompileSettings {
        format: CompileFormat::PlainText,
        ..Default::default()
    };
    let output = plain(&project, &settings, &fixtures.path("compile.txt"));
    assert!(output.starts_with(&format!("{prefix}Body")), "{output:?}");
}

#[test]
fn scp_t04_import_save_reopen_and_dedicated_export() {
    let fixtures = Fixtures::new();
    let template = fixtures.path("ScriptFormat.xml");
    fs::write(&template, r#"<ScrivenerScriptFormat><Name>Prefix import</Name><Units>Points</Units>
<ScriptElements>
<Element><Title>Open</Title><ParagraphFormat><Indent>1</Indent><CompilePrefix>OPEN-</CompilePrefix></ParagraphFormat></Element>
<Element><Title>Print</Title><ParagraphFormat><Indent>2</Indent><CompilePrefix PrintOnly="Yes">PRINT-</CompilePrefix></ParagraphFormat></Element>
<Element><Title>Empty</Title><ParagraphFormat><Indent>3</Indent><CompilePrefix PrintOnly="Yes"/></ParagraphFormat></Element>
<Element><Title>Space</Title><ParagraphFormat><Indent>4</Indent><CompilePrefix>  </CompilePrefix></ParagraphFormat></Element>
</ScriptElements></ScrivenerScriptFormat>"#).unwrap();
    let format = crate::interchange::import_script_format_template(&template).unwrap();
    let mut item = manuscript("First\nSecond\nThird\nFourth", &[], true);
    for (start, role) in crate::ebook::paragraph_starts(&item.text).zip(format.ordered_elements()) {
        item.rich_text
            .as_mut()
            .unwrap()
            .apply_paragraph_style(start, format.paragraph_format(*role));
    }
    let mut project = Project::new("Prefix import");
    project.items[0].children = vec![item];
    project.script_format = Some(format.clone());
    let saved = fixtures.path("Project.scribbler");
    project.write(&saved).unwrap();
    let project = Project::read(&saved).unwrap();
    assert_eq!(project.script_format.as_ref(), Some(&format));
    for (role, (prefix, print_only)) in format.ordered_elements().iter().zip([
        ("OPEN-", false),
        ("PRINT-", true),
        ("", true),
        ("  ", false),
    ]) {
        let details = &format.custom_element(*role).unwrap().details;
        assert_eq!(details.compile_prefix, prefix);
        assert_eq!(details.compile_prefix_print_only, print_only);
    }
    let settings = CompileSettings {
        format: CompileFormat::PlainText,
        ..Default::default()
    };
    let txt = plain(&project, &settings, &fixtures.path("compile.txt"));
    assert!(
        txt.contains("OPEN-First\nSecond\nThird\n  Fourth"),
        "{txt:?}"
    );
    #[cfg(target_os = "macos")]
    {
        let pdf = pdf(&project, CompileFormat::Pdf, &fixtures.path("builtin.pdf"));
        assert!(
            pdf.contains("OPEN-First") && pdf.contains("PRINT-Second") && pdf.contains("Third"),
            "{pdf:?}"
        );
    }
    for format in [CompileFormat::FinalDraft, CompileFormat::Fountain] {
        let settings = CompileSettings {
            format,
            ..Default::default()
        };
        let mut renderer = settings.renderer(&project, "Fixture");
        let path = fixtures.path(&format!("compile.{}", format.extension()));
        if format == CompileFormat::FinalDraft {
            renderer
                .export_final_draft(&sections(&project), Default::default(), &path)
                .unwrap();
        } else {
            renderer
                .export_fountain(&sections(&project), &path)
                .unwrap();
        }
        let output = fs::read_to_string(path).unwrap();
        for text in ["First", "Second", "Third", "Fourth"] {
            assert!(output.contains(text), "{output:?}");
        }
        assert!(
            !output.contains("OPEN-") && !output.contains("PRINT-"),
            "{output:?}"
        );
    }
}

#[test]
fn ebook_image_at_matching_paragraph_start_receives_one_prefix() {
    let mut item = manuscript("First\nSecond", &[100, 100], true);
    let rich = item.rich_text.as_mut().unwrap();
    rich.insert_equation(
        &mut item.text,
        "First\n".len(),
        ImageSource::Embedded("eA==".into()),
        Equation {
            source: "x".into(),
            mathml: None,
            display: false,
        },
    )
    .unwrap();
    rich.apply_paragraph_style("First\n".len(), style(100));
    let project = project(vec![role(0, 100, "Prefix-", false)], vec![item]);
    let settings = CompileSettings {
        format: CompileFormat::Epub2,
        ..Default::default()
    };
    let item = &project.items[0].children[0];
    let chapter = settings
        .renderer(&project, "Fixture")
        .prepare_chapter(item, &NamedFootnotes::default(), false, |_| {
            Ok(EbookAsset::default())
        })
        .unwrap();
    assert_eq!(
        chapter.text,
        format!("Prefix-First\nPrefix-{IMAGE_MARKER}Second")
    );
    assert_eq!(chapter.images[0].0, "Prefix-First\nPrefix-".len());
}

#[test]
fn prefix_keeps_adjacent_footnote_endpoints_on_their_own_text() {
    let mut item = manuscript("First\nNoteSecond", &[100, 100], true);
    let rich = item.rich_text.as_mut().unwrap();
    rich.add_annotation(&item.text, 6..10, AnnotationKind::InlineFootnote, "")
        .unwrap();
    rich.add_annotation(
        &item.text,
        0..6,
        AnnotationKind::Footnote,
        "Previous paragraph",
    )
    .unwrap();
    rich.add_annotation(
        &item.text,
        10..16,
        AnnotationKind::Footnote,
        "Current paragraph",
    )
    .unwrap();
    let project = project(vec![role(0, 100, "§", false)], vec![item]);
    let settings = CompileSettings {
        format: CompileFormat::Pdf,
        ..Default::default()
    };
    let mut renderer = settings.renderer(&project, "Fixture");
    let item = &project.items[0].children[0];
    let rendered =
        renderer.render_parts(item, SectionLayout::Text, &NamedFootnotes::default(), None);
    assert_eq!(rendered.text.as_deref(), Some("§First\n§Second"));
    assert_eq!(
        rendered
            .annotations
            .iter()
            .map(|note| (note.end, note.body))
            .collect::<Vec<_>>(),
        vec![
            ("§First\n".len(), "Previous paragraph"),
            ("§First\n§".len(), "Note"),
            ("§First\n§Second".len(), "Current paragraph"),
        ],
    );
}
