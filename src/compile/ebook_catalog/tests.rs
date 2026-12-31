use super::*;
use crate::compile::CompileFormat;
use crate::{
    compile::{
        CompileSection, CompileSectionRole, CustomFormat, CustomFormatScope, EbookCoverSource,
    },
    project::{Attachment, Project},
    scriptwriting::{Element, ScriptDocument},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{io::Cursor, path::PathBuf, process::Command};
use uuid::Uuid;

struct Fixture {
    project: Project,
    directory: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("scribbler-epc-{}", Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let mut project = Project::new("Ebook catalog");
        project.items[0].children.clear();
        Self { project, directory }
    }

    fn push(&mut self, title: &str, kind: Kind, text: &str) -> Uuid {
        let mut item = Item::new(title, kind);
        item.text = text.into();
        let id = item.id;
        self.project.items[0].children.push(item);
        id
    }

    fn export(&self, settings: &CompileSettings) {
        settings
            .export_ebook(
                &self.project,
                self.project.items[0]
                    .children
                    .iter()
                    .map(|item| CompileSection {
                        item,
                        role: CompileSectionRole::MainText,
                    }),
                "Ebook catalog",
                &self.directory.join("test.epub"),
            )
            .unwrap();
    }

    fn read(&self, name: &str) -> Option<String> {
        let output = Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(self.directory.join("test.epub"))
            .arg(format!("EPUB/{name}"))
            .output()
            .unwrap();
        output
            .status
            .success()
            .then(|| String::from_utf8(output.stdout).unwrap())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn ebook_settings(preset: CompilePreset) -> CompileSettings {
    let mut settings = CompileSettings::default();
    settings.switch_output(CompileFormat::Ebook);
    settings.set_preset(preset);
    settings
}

#[test]
fn epc_t01_catalog_compatibility_and_saved_selection() {
    let mut fixture = Fixture::new();
    let mut settings = CompileSettings::default();
    settings.switch_output(CompileFormat::PlainText);
    settings.set_preset(CompilePreset::PlainTextManuscript);
    settings.switch_output(CompileFormat::Ebook);
    for (name, output) in [
        ("Compatible", CompileFormat::Ebook),
        ("Other", CompileFormat::PlainText),
    ] {
        let mut custom = CustomFormat::new(name.into(), CompilePreset::Default, &settings);
        custom.outputs = [output].into_iter().collect();
        settings
            .store_custom_format(None, CustomFormatScope::Project, custom)
            .unwrap();
    }
    assert_eq!(
        settings
            .format
            .presets()
            .iter()
            .map(|preset| preset.name())
            .collect::<Vec<_>>(),
        ["Default", "Ebook", "Ebook Screenplay", "Outline Document"]
    );
    let compatible = |settings: &CompileSettings| {
        settings
            .custom_formats(CustomFormatScope::Project)
            .filter(|custom| custom.outputs.contains(&settings.format))
            .map(|custom| custom.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(compatible(&settings), ["Compatible"]);
    let section = Uuid::new_v4();
    settings.set_preset(CompilePreset::EbookScreenplay);
    settings.set_section_type_layout(section, Some(SectionLayout::EbookScriptTitlePage));
    fixture.project.compile_settings = Some(settings.clone());
    let path = fixture.directory.join("catalog.scribbler");
    fixture.project.write(&path).unwrap();
    settings.switch_output(CompileFormat::PlainText);
    assert_eq!(settings.preset(), CompilePreset::PlainTextManuscript);
    assert_eq!(compatible(&settings), ["Other"]);
    settings.switch_output(CompileFormat::Ebook);
    let reopened = Project::read(&path).unwrap().compile_settings.unwrap();
    for settings in [settings, reopened] {
        assert_eq!(settings.preset(), CompilePreset::EbookScreenplay);
        assert_eq!(
            settings.section_type_layout(section),
            Some(SectionLayout::EbookScriptTitlePage)
        );
        assert_eq!(compatible(&settings), ["Compatible"]);
    }
}

#[test]
fn epc_t02_ebook_content_and_boundaries() {
    let mut fixture = Fixture::new();
    let mut settings = ebook_settings(CompilePreset::Ebook);
    for (title, kind, body, layout) in [
        (
            "Heading Fixture",
            Kind::Folder,
            "OMITTED-HEADING-BODY",
            SectionLayout::Title,
        ),
        (
            "Chapter Fixture",
            Kind::Text,
            "CHAPTER-BODY",
            SectionLayout::TitleAndText,
        ),
        (
            "Hidden section A",
            Kind::Text,
            "SECTION-A",
            SectionLayout::EbookSectionText,
        ),
        (
            "Hidden section B",
            Kind::Text,
            "SECTION-B",
            SectionLayout::EbookSectionText,
        ),
    ] {
        let id = fixture.push(title, kind, body);
        settings.section_layouts.insert(id, layout);
    }
    fixture.export(&settings);
    let first = fixture.read("chapter-1.xhtml").unwrap();
    assert!(first.contains("<h1>Heading Fixture</h1>"));
    assert!(!first.contains("OMITTED-HEADING-BODY"));
    let second = fixture.read("chapter-2.xhtml").unwrap();
    assert!(second.contains("<h1>Chapter Fixture</h1>"));
    assert!(second.contains("<p>CHAPTER-BODY</p>"));
    assert!(second.contains("<p>SECTION-A</p>\n</section>\n<p></p>\n<section"));
    assert!(second.contains("<p>SECTION-B</p>"));
    assert!(!second.contains("Hidden section"));
    assert!(fixture.read("chapter-3.xhtml").is_none());
    let nav = fixture.read("contents.xhtml").unwrap();
    assert!(nav.contains("chapter-1.xhtml") && nav.contains("Heading Fixture"));
    assert!(nav.contains("chapter-2.xhtml") && nav.contains("Chapter Fixture"));
}

#[test]
fn epc_t03_screenplay_title_page_and_script_text() {
    let mut fixture = Fixture::new();
    let mut settings = ebook_settings(CompilePreset::EbookScreenplay);
    let title_page = fixture.push("Binder Cover", Kind::Text, "TITLE-PAGE-BODY");
    settings
        .section_layouts
        .insert(title_page, SectionLayout::EbookScriptTitlePage);
    for (title, body, elements) in [
        (
            "Binder Scene A",
            "Alice\nFirst dialogue",
            vec![Element::Character, Element::Dialogue],
        ),
        ("Binder Scene B", "Second action", vec![Element::Action]),
    ] {
        let id = fixture.push(title, Kind::Text, body);
        fixture.project.get_mut(id).unwrap().script = Some(ScriptDocument::from_elements(elements));
        settings
            .section_layouts
            .insert(id, SectionLayout::EbookScriptText);
    }
    fixture.export(&settings);
    let first = fixture.read("chapter-1.xhtml").unwrap();
    assert!(first.contains("<p>TITLE-PAGE-BODY</p>"));
    assert!(!first.contains("<h1>"));
    assert!(!first.contains("First dialogue"));
    let second = fixture.read("chapter-2.xhtml").unwrap();
    assert!(second.contains(r#"<p class="script character">Alice</p>"#));
    assert!(second.contains(r#"<p class="script dialogue">First dialogue</p>"#));
    assert!(second.contains("First dialogue</p>\n<section"));
    assert!(second.contains(r#"<p class="script action">Second action</p>"#));
    assert!(
        second.contains("font-family: monospace") && second.contains("margin-inline-start: 35%")
    );
    assert!(!second.contains("<h1>") && !second.contains("<h2>"));
    assert!(fixture.read("chapter-3.xhtml").is_none());
    settings.set_preset(CompilePreset::Ebook);
    settings.section_layouts.clear();
    fixture.export(&settings);
    let control = fixture.read("chapter-2.xhtml").unwrap();
    assert!(control.contains("<h1>Binder Scene A</h1>"));
    assert!(control.contains("<p>Alice</p>"));
    assert!(!control.contains("font-family: monospace"));
}

#[test]
fn epc_t04_outline_and_selected_publication_pages() {
    let mut fixture = Fixture::new();
    let mut settings = ebook_settings(CompilePreset::EbookOutlineDocument);
    for (title, synopsis, layout) in [
        ("Hidden Heading", "ONLY-SYNOPSIS", SectionLayout::Synopsis),
        (
            "Heading With Synopsis",
            "SECOND-SYNOPSIS",
            SectionLayout::TitleAndSynopsis,
        ),
        ("Visible Heading", "HIDDEN-SYNOPSIS", SectionLayout::Title),
    ] {
        let id = fixture.push(title, Kind::Text, "OMITTED-MAIN-TEXT");
        fixture.project.get_mut(id).unwrap().synopsis = Some(synopsis.into());
        settings.section_layouts.insert(id, layout);
    }
    let mut cover = Item::new("Cover artwork", Kind::Text);
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(1, 1)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    cover.attachments.push(Attachment {
        name: "Cover.PNG".into(),
        data_base64: STANDARD.encode(png.get_ref()),
    });
    let cover_id = cover.id;
    fixture.project.items.push(cover);
    assert!(
        settings
            .ebook_layouts()
            .unwrap()
            .contains(&SectionLayout::EbookNumberedSynopsis)
    );
    assert!(
        settings
            .ebook_layouts()
            .unwrap()
            .contains(&SectionLayout::EbookNumberedSynopsisRestart)
    );
    for preset in [
        CompilePreset::EbookOutlineDocument,
        CompilePreset::Ebook,
        CompilePreset::EbookScreenplay,
    ] {
        let mut trial = ebook_settings(preset);
        eprintln!(
            "{} initial options: cover={:?}, cover_page={}, contents={}",
            preset.name(),
            trial.ebook_cover,
            trial.ebook_cover_page,
            trial.ebook_contents.visible,
        );
        if preset == CompilePreset::EbookOutlineDocument {
            trial.section_layouts.clone_from(&settings.section_layouts);
        }
        for cover_page in [true, false] {
            trial.ebook_cover = EbookCoverSource::Item(cover_id);
            trial.ebook_cover_page = cover_page;
            trial.ebook_contents.visible = !cover_page;
            fixture.export(&trial);
            let package = fixture.read("package.opf").unwrap();
            assert!(package.contains(r#"properties="cover-image""#));
            assert_eq!(package.contains(r#"itemref idref="cover""#), cover_page);
            assert_eq!(fixture.read("cover.xhtml").is_some(), cover_page);
            assert_eq!(package.contains(r#"itemref idref="contents""#), !cover_page);
            let opening = if cover_page { "cover" } else { "contents" };
            assert!(package.contains(&format!(
                "<spine toc=\"ncx\">\n    <itemref idref=\"{opening}\"/>"
            )));
            let nav = fixture.read("contents.xhtml").unwrap();
            assert!(nav.contains(r#"epub:type="toc""#) && nav.contains("chapter-1.xhtml"));
            assert!(
                fixture
                    .read("navigation.ncx")
                    .unwrap()
                    .contains("chapter-1.xhtml")
            );
            if preset == CompilePreset::EbookOutlineDocument {
                let first = fixture.read("chapter-1.xhtml").unwrap();
                assert!(first.contains("<p>ONLY-SYNOPSIS</p>") && !first.contains("<h1>"));
                let second = fixture.read("chapter-2.xhtml").unwrap();
                assert!(
                    second.contains("<h1>Heading With Synopsis</h1>")
                        && second.contains("<p>SECOND-SYNOPSIS</p>")
                );
                let third = fixture.read("chapter-3.xhtml").unwrap();
                assert!(
                    third.contains("<h1>Visible Heading</h1>")
                        && !third.contains("HIDDEN-SYNOPSIS")
                );
                assert!(
                    [first, second, third]
                        .iter()
                        .all(|chapter| !chapter.contains("OMITTED-MAIN-TEXT"))
                );
            }
        }
    }
}
