use crate::Workspace;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use scribbler::{
    compile::{
        CompileFormat, CompilePreset, CustomFormat, CustomFormatScope, OdtFallback, SectionLayout,
    },
    metadata::Choice,
    organization::ReferenceTarget,
    project::{Item, Kind},
    rich_text::{AnnotationKind, FormatChange, ImageSource, RichText},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const LINK: &str = "http://www.w3.org/1999/xlink";

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-rich-odt-test-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unzip(path: &Path, entry: &str) -> Vec<u8> {
    let output = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(path)
        .arg(entry)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn read_content(path: &Path) -> String {
    let output = Command::new("/usr/bin/unzip")
        .arg("-tq")
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(
        unzip(path, "mimetype"),
        b"application/vnd.oasis.opendocument.text"
    );
    let manifest = unzip(path, "META-INF/manifest.xml");
    let manifest = roxmltree::Document::parse(std::str::from_utf8(&manifest).unwrap()).unwrap();
    assert_eq!(manifest.root_element().tag_name().name(), "manifest");
    let xml = String::from_utf8(unzip(path, "content.xml")).unwrap();
    assert!(
        roxmltree::Document::parse(&xml)
            .unwrap()
            .descendants()
            .any(|node| node.has_tag_name((OFFICE, "text")))
    );
    xml
}

fn add_body(workspace: &mut Workspace, title: &str, text: &str, after: Uuid) -> Uuid {
    let mut item = Item::new(title, Kind::Text);
    item.text = text.into();
    workspace.project.add_relative(item, Some(after)).unwrap()
}

#[test]
fn rod_t01_catalog_scope_and_layouts_persist() {
    let dir = TempDirectory::new();
    let mut workspace = Workspace::blank();
    let heading = Choice::new("Heading");
    let prose = Choice::new("Prose");
    let (head_type, prose_type) = (heading.id, prose.id);
    workspace.project.metadata.sections = vec![heading, prose];
    let first = workspace.selected.unwrap();
    let item = workspace.project.get_mut(first).unwrap();
    item.title = "AlphaHeading".into();
    item.text = "OmitAlphaBody".into();
    item.metadata.section = Some(head_type);
    let second = add_body(&mut workspace, "BetaHeading", "KeepBetaBody", first);
    workspace.project.get_mut(second).unwrap().metadata.section = Some(prose_type);
    let third = add_body(&mut workspace, "GammaHeading", "OmitGammaBody", second);
    workspace.project.get_mut(third).unwrap().included = false;

    workspace.open_compile();
    let settings = &mut workspace.compile_settings;
    assert!(CompileFormat::ALL.contains(&CompileFormat::Odt));
    assert_eq!(CompileFormat::Odt.extension(), "odt");
    assert_eq!(CompileFormat::Odt.presets(), CompileFormat::Print.presets());
    assert_eq!(CompileFormat::Odt.presets().len(), 11);
    assert_eq!(
        CompileFormat::MultiMarkdownOdt.presets(),
        [
            CompilePreset::Default,
            CompilePreset::BasicMultiMarkdown,
            CompilePreset::MmdOpenOfficeDocument,
            CompilePreset::MarkdownOutline,
        ]
    );
    settings.switch_output(CompileFormat::Odt);
    for scope in [CustomFormatScope::Project, CustomFormatScope::Shared] {
        let mut compatible = CustomFormat::new("ODT only".into(), CompilePreset::Default, settings);
        compatible.outputs = [CompileFormat::Odt].into_iter().collect();
        let key = settings
            .store_custom_format(None, scope, compatible)
            .unwrap();
        assert!(settings.select_custom_format(key));
        settings.switch_output(CompileFormat::MultiMarkdownOdt);
        assert_eq!(settings.custom_format(), None);
        assert!(!settings.select_custom_format(key));
        settings.switch_output(CompileFormat::Odt);
        assert_eq!(settings.custom_format(), Some(key));
    }
    settings.set_preset(CompilePreset::Modern);
    settings.set_section_type_layout(head_type, Some(SectionLayout::Title));
    settings.set_section_type_layout(prose_type, Some(SectionLayout::TitleAndText));
    workspace.save_compile_settings();
    workspace
        .compile_settings
        .switch_output(CompileFormat::MultiMarkdownOdt);
    workspace
        .compile_settings
        .set_preset(CompilePreset::MmdOpenOfficeDocument);
    workspace
        .compile_settings
        .set_section_type_layout(head_type, Some(SectionLayout::Text));
    workspace.save_compile_settings();
    workspace.compile_selection = None;
    workspace.open_compile();
    assert_eq!(
        workspace.compile_settings.preset(),
        CompilePreset::MmdOpenOfficeDocument
    );
    assert_eq!(
        workspace.compile_settings.section_type_layout(head_type),
        Some(SectionLayout::Text)
    );
    workspace.compile_settings.switch_output(CompileFormat::Odt);
    assert_eq!(workspace.compile_settings.preset(), CompilePreset::Modern);
    assert_eq!(
        workspace.compile_settings.section_type_layout(head_type),
        Some(SectionLayout::Title)
    );
    assert_eq!(
        workspace.compile_settings.section_type_layout(prose_type),
        Some(SectionLayout::TitleAndText)
    );
    let ids = workspace.compile_selection.as_ref().unwrap();
    assert_eq!(ids, &[first, second]);
    let path = dir.0.join("catalog.odt");
    workspace.compile_to(ids, &path).unwrap();
    let xml = read_content(&path);
    assert!(xml.find("AlphaHeading").unwrap() < xml.find("BetaHeading").unwrap());
    assert!(xml.find("BetaHeading").unwrap() < xml.find("KeepBetaBody").unwrap());
    for excluded in ["OmitAlphaBody", "GammaHeading", "OmitGammaBody"] {
        assert!(!xml.contains(excluded));
    }
}

#[test]
fn rod_t02_portable_rich_content_properties_and_notes() {
    let dir = TempDirectory::new();
    let moved = dir.0.join("moved");
    fs::create_dir(&moved).unwrap();
    let mut workspace = Workspace::blank();
    let first = workspace.selected.unwrap();
    let second = add_body(&mut workspace, "Second", "EndOfBody", first);
    let item = workspace.project.get_mut(first).unwrap();
    item.text = "Bold Italic Link Image".into();
    let mut rich = RichText::default();
    assert!(rich.apply(&item.text, 0..4, FormatChange::Bold(true)));
    assert!(rich.apply(&item.text, 5..11, FormatChange::Italic(true)));
    assert!(rich.set_link(
        &item.text,
        12..16,
        ReferenceTarget::External("https://example.test/?x=1&y=2".into())
    ));
    rich.add_annotation(&item.text, 0..4, AnnotationKind::Footnote, "FootnoteMarker")
        .unwrap();
    rich.add_annotation(&item.text, 5..11, AnnotationKind::Comment, "CommentMarker")
        .unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2, 3)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    rich.insert_image(
        &mut item.text,
        17,
        "Figure".into(),
        ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
    )
    .unwrap();
    item.rich_text = Some(rich);
    workspace.compile_settings.switch_output(CompileFormat::Odt);
    workspace.compile_settings.book_title = "Editable & Portable".into();
    workspace.compile_settings.odt_metadata.keywords = "One, Two".into();
    workspace.compile_settings.odt_metadata.subjects = "First Subject, Second Subject".into();
    for (index, (flatten, omit_footnotes, omit_comments)) in [
        (false, false, false),
        (true, false, false),
        (false, false, true),
        (true, false, true),
        (false, true, false),
        (true, true, false),
    ]
    .into_iter()
    .enumerate()
    {
        let settings = &mut workspace.compile_settings;
        settings.odt_flatten_annotations = flatten;
        settings.omit_footnotes = omit_footnotes;
        settings.omit_comments = omit_comments;
        let path = dir.0.join(format!("before-{index}.odt"));
        workspace.compile_to(&[first, second], &path).unwrap();
        let relocated = moved.join("standalone.odt");
        fs::rename(path, &relocated).unwrap();
        let xml = read_content(&relocated);
        let content = roxmltree::Document::parse(&xml).unwrap();
        let tag = |ns, name| {
            content
                .descendants()
                .find(|node| node.has_tag_name((ns, name)))
        };
        assert_eq!(tag(TEXT, "note").is_some(), !flatten && !omit_footnotes);
        assert_eq!(
            tag(OFFICE, "annotation").is_some(),
            !flatten && !omit_comments
        );
        assert_eq!(
            tag(OFFICE, "annotation-end").is_some(),
            !flatten && !omit_comments
        );
        assert_eq!(xml.contains("CommentMarker"), !omit_comments);
        assert_eq!(xml.contains("FootnoteMarker"), !omit_footnotes);
        if flatten && !omit_footnotes {
            assert!(xml.find("[1]").unwrap() < xml.find("EndOfBody").unwrap());
            assert!(xml.find("EndOfBody").unwrap() < xml.find("FootnoteMarker").unwrap());
        }
        assert!(
            xml.contains("fo:font-weight=\"bold\"") && xml.contains("fo:font-style=\"italic\"")
        );
        assert_eq!(
            tag(TEXT, "a").unwrap().attribute((LINK, "href")),
            Some("https://example.test/?x=1&y=2")
        );
        let image_path = tag(DRAW, "image")
            .unwrap()
            .attribute((LINK, "href"))
            .unwrap();
        assert_eq!(unzip(&relocated, image_path), *png.get_ref());
        let meta = String::from_utf8(unzip(&relocated, "meta.xml")).unwrap();
        let meta = roxmltree::Document::parse(&meta).unwrap();
        let values = |name| {
            meta.descendants()
                .filter(move |node| node.has_tag_name(name))
                .filter_map(|node| node.text())
                .collect::<Vec<_>>()
        };
        assert_eq!(values("keyword"), ["One", "Two"]);
        assert_eq!(values("subject"), ["First Subject, Second Subject"]);
        assert_eq!(values("title"), ["Editable & Portable"]);
        fs::remove_file(relocated).unwrap();
    }
}

fn export_with_route(
    workspace: &Workspace,
    destination: &Path,
    packager: Option<&Path>,
    decide: impl FnMut(OdtFallback) -> bool,
) -> std::io::Result<bool> {
    workspace
        .compile_settings
        .renderer_with_author_defaults(&workspace.project, "Test", None)
        .export_odt_with_packager(
            &workspace
                .selected_compile_items(&[workspace.selected.unwrap()])
                .collect::<Vec<_>>(),
            destination,
            packager,
            decide,
        )
}

fn route_fixture() -> Workspace {
    let mut workspace = Workspace::blank();
    workspace.compile_settings.switch_output(CompileFormat::Odt);
    workspace
        .project
        .get_mut(workspace.selected.unwrap())
        .unwrap()
        .text = "RouteBody".into();
    workspace
}

#[test]
fn rod_t03_unavailable_preferred_route_cancel_and_export_anyway() {
    let dir = TempDirectory::new();
    let workspace = route_fixture();
    let path = dir.0.join("alternate.odt");
    fs::write(&path, b"existing bytes").unwrap();
    let missing_packager = dir.0.join("missing");
    let mut warnings = 0;
    for proceed in [false, true, true] {
        let exported = export_with_route(&workspace, &path, Some(&missing_packager), |warning| {
            assert!(matches!(warning, OdtFallback::Unavailable));
            warnings += 1;
            proceed
        })
        .unwrap();
        assert_eq!(exported, proceed);
        if proceed {
            assert!(read_content(&path).contains("RouteBody"));
        } else {
            assert_eq!(fs::read(&path).unwrap(), b"existing bytes");
        }
    }
    assert_eq!(warnings, 3);
}

#[test]
fn rod_t04_conversion_failure_write_failure_and_retry() {
    let dir = TempDirectory::new();
    let workspace = route_fixture();
    let path = dir.0.join("retry.odt");
    fs::write(&path, b"existing bytes").unwrap();

    let failed_packager = Path::new("/usr/bin/false");
    assert!(failed_packager.is_file());
    for proceed in [false, true] {
        let result = export_with_route(&workspace, &path, Some(failed_packager), |warning| {
            let OdtFallback::ConversionFailed(error) = warning else {
                panic!("unexpected warning {warning:?}");
            };
            assert!(error.to_string().contains("ZIP packaging exited"));
            proceed
        })
        .unwrap();
        assert_eq!(result, proceed);
        if proceed {
            assert!(read_content(&path).contains("RouteBody"));
        } else {
            assert_eq!(fs::read(&path).unwrap(), b"existing bytes");
        }
    }

    let blocked = dir.0.join("unwritable.odt");
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("keep"), b"preserve this file").unwrap();
    let zip = Path::new("/usr/bin/zip");
    let error = export_with_route(&workspace, &blocked, Some(zip), |warning| {
        panic!("write failure incorrectly fell back: {warning:?}")
    })
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Could not write the OpenDocument destination")
    );
    assert_eq!(
        fs::read(blocked.join("keep")).unwrap(),
        b"preserve this file"
    );
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    assert!(
        export_with_route(&workspace, &path, Some(zip), |warning| {
            panic!("valid retry unexpectedly fell back: {warning:?}")
        })
        .unwrap()
    );
    assert!(read_content(&path).contains("RouteBody"));
}
