use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use scribbler::{
    compile::{CustomFormat, CustomFormatScope},
    organization::ReferenceTarget,
    rich_text::{AnnotationKind, ImageSource, RichText as DocumentRichText},
    scriptwriting::{Element, ScriptDocument},
};
use std::{fs, io::Cursor, path::Path, process::Command};

struct FixtureDirectory(PathBuf);

impl FixtureDirectory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-native-epub2-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for FixtureDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn install_format(
    settings: &mut CompileSettings,
    scope: CustomFormatScope,
    output: CompileFormat,
    preset: CompilePreset,
) -> scribbler::compile::CustomFormatKey {
    let mut format = CustomFormat::from_preset("Legacy ebook fixture".into(), preset, settings);
    format.outputs = [output].into_iter().collect();
    settings.store_custom_format(None, scope, format).unwrap()
}

fn start_epub2(workspace: &mut Workspace, preset: CompilePreset) {
    workspace.open_compile();
    workspace
        .compile_settings
        .switch_output(CompileFormat::Epub2);
    let key = install_format(
        &mut workspace.compile_settings,
        CustomFormatScope::Project,
        CompileFormat::Epub2,
        preset,
    );
    assert!(workspace.compile_settings.select_custom_format(key));
}

fn bytes(path: &Path, name: &str) -> Option<Vec<u8>> {
    let output = Command::new("/usr/bin/unzip")
        .args(["-p"])
        .arg(path)
        .arg(name)
        .output()
        .unwrap();
    output.status.success().then_some(output.stdout)
}

fn entry(path: &Path, name: &str) -> String {
    String::from_utf8(bytes(path, &format!("EPUB/{name}")).unwrap()).unwrap()
}

fn xml(text: &str) -> roxmltree::Document<'_> {
    roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap()
}

fn png() -> Vec<u8> {
    let mut data = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(8, 8)
        .write_to(&mut data, image::ImageFormat::Png)
        .unwrap();
    data.into_inner()
}

fn text_item(title: &str, body: &str) -> Item {
    let mut item = Item::new(title, Kind::Text);
    item.text = body.into();
    item
}

#[test]
fn epub2_t01_eligibility_and_format_selection() {
    let directory = FixtureDirectory::new();
    let mut workspace = Workspace::blank();
    workspace.preferences_path = Some(directory.0.join("preferences.json"));
    workspace.open_compile();
    assert!(!workspace.compile_settings.epub2_eligible());
    assert_eq!(CompileFormat::Epub2.name(), "EPUB 2");
    assert_eq!(CompileFormat::Ebook.name(), "EPUB 3");
    assert_eq!(
        CompileFormat::Epub2.extension(),
        CompileFormat::Ebook.extension()
    );
    assert_ne!(CompileFormat::Epub2, CompileFormat::PandocEpub);

    let section = Uuid::new_v4();
    for (scope, declaration) in [
        (CustomFormatScope::Project, CompileFormat::Epub2),
        (CustomFormatScope::Shared, CompileFormat::Epub2),
        (CustomFormatScope::Project, CompileFormat::LegacyMobi),
    ] {
        workspace.compile_settings.switch_output(declaration);
        workspace.compile_settings.set_preset(CompilePreset::Ebook);
        workspace
            .compile_settings
            .set_section_type_layout(section, Some(SectionLayout::EbookNumberedSection));
        let key = install_format(
            &mut workspace.compile_settings,
            scope,
            declaration,
            CompilePreset::Ebook,
        );
        if scope == CustomFormatScope::Shared {
            workspace
                .compile_settings
                .write_shared_formats(&workspace.shared_compile_formats_path().unwrap())
                .unwrap();
        }
        assert!(workspace.compile_settings.epub2_eligible());
        workspace
            .compile_settings
            .switch_output(CompileFormat::Epub2);
        assert!(workspace.compile_settings.select_custom_format(key));
        assert_eq!(
            workspace.compile_settings.section_type_layout(section),
            Some(SectionLayout::EbookNumberedSection)
        );
        assert!(
            workspace
                .compile_settings
                .ebook_layouts()
                .unwrap()
                .contains(&SectionLayout::EbookNumberedSection)
        );
        workspace.save_compile_settings();
        workspace.open_compile();
        assert_eq!(workspace.compile_settings.format, CompileFormat::Epub2);
        assert_eq!(workspace.compile_settings.custom_format(), Some(key));
        if declaration == CompileFormat::LegacyMobi {
            assert_eq!(
                CompileFormat::Epub2.presets(),
                [
                    CompilePreset::Default,
                    CompilePreset::Ebook,
                    CompilePreset::EbookScreenplay,
                    CompilePreset::EbookOutlineDocument,
                ]
            );
        }
        workspace.compile_settings.delete_custom_format(key);
        if scope == CustomFormatScope::Shared {
            workspace
                .compile_settings
                .write_shared_formats(&workspace.shared_compile_formats_path().unwrap())
                .unwrap();
        }
        workspace
            .compile_settings
            .save_new_format(&format!("Historical EPUB 2 ({scope:?}, {declaration:?})"))
            .unwrap();
        assert!(!workspace.compile_settings.epub2_eligible());
        workspace.save_compile_settings();
        workspace.open_compile();
        assert_eq!(workspace.compile_settings.format, CompileFormat::Ebook);
    }
}

#[test]
fn epub2_t02_package_and_manuscript_readback() {
    let directory = FixtureDirectory::new();
    let mut workspace = Workspace::blank();
    let first_id = workspace.selected.unwrap();
    let cover_bytes = png();
    let mut nested = text_item("Nested section", "Soft split — same XHTML.");
    let nested_id = nested.id;
    nested.synopsis = Some("Nested synopsis".into());
    let first = workspace.project.get_mut(first_id).unwrap();
    first.title = "Opening chapter".into();
    first.text = "Follow this link. Here is an illustration.".into();
    let mut rich = DocumentRichText::default();
    assert!(rich.set_link(&first.text, 0..16, ReferenceTarget::Item(nested_id)));
    rich.add_annotation(
        &first.text,
        18..22,
        AnnotationKind::Footnote,
        "Illustration note.",
    )
    .unwrap();
    let end = first.text.len();
    rich.insert_image(
        &mut first.text,
        end,
        "Embedded illustration".into(),
        ImageSource::Embedded(STANDARD.encode(&cover_bytes).into()),
    )
    .unwrap();
    first.rich_text = Some(rich);
    first.children.push(nested);
    let second = text_item("Closing chapter", "Final body paragraph.");
    let second_id = second.id;
    let mut excluded = text_item("Excluded", "UNIQUE EXCLUDED MARKER");
    excluded.included = false;
    workspace.project.items[0]
        .children
        .extend([excluded, second]);

    let mut front = Item::new("Front group", Kind::Folder);
    front
        .children
        .push(text_item("Opening matter", "Title-page text."));
    let front_id = front.id;
    let mut back = Item::new("Back group", Kind::Folder);
    back.children
        .push(text_item("Closing matter", "Back matter text."));
    let back_id = back.id;
    workspace.project.items[0].children.extend([front, back]);

    start_epub2(&mut workspace, CompilePreset::Ebook);
    let settings = &mut workspace.compile_settings;
    settings.front = Some(front_id);
    settings.back = Some(back_id);
    settings.convert_ebook_links = true;
    settings.set_item_layout(nested_id, Some(SectionLayout::TitleAndSynopsis));
    settings
        .ebook_separators
        .layouts
        .entry(SectionLayout::TitleAndSynopsis)
        .or_default()
        .before = Some(EbookSeparator::SingleReturn);
    let ids = workspace.default_compile_selection();
    assert!(ids.contains(&first_id) && ids.contains(&nested_id) && ids.contains(&second_id));
    let original = directory.0.join("legacy.epub");
    workspace.compile_to(&ids, &original).unwrap();
    let elsewhere = directory.0.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let moved = elsewhere.join("portable.epub");
    fs::rename(&original, &moved).unwrap();

    workspace
        .compile_settings
        .switch_output(CompileFormat::Ebook);
    workspace.compile_settings.convert_ebook_links = true;
    workspace
        .compile_settings
        .ebook_separators
        .layouts
        .entry(SectionLayout::TitleAndSynopsis)
        .or_default()
        .before = Some(EbookSeparator::SingleReturn);
    let modern = directory.0.join("modern.epub");
    workspace.compile_to(&ids, &modern).unwrap();
    for (path, version) in [(&moved, "2.0"), (&modern, "3.0")] {
        let opf = entry(path, "package.opf");
        let document = xml(&opf);
        assert_eq!(document.root_element().attribute("version"), Some(version));
        assert!(
            document
                .descendants()
                .any(|node| node.has_tag_name("spine") && node.attribute("toc") == Some("ncx"))
        );
        assert_eq!(
            document
                .descendants()
                .filter_map(|node| node.attribute("idref"))
                .collect::<Vec<_>>(),
            [
                "contents",
                "chapter-1",
                "chapter-2",
                "chapter-3",
                "chapter-4",
                "notes"
            ]
        );
        for member in document
            .descendants()
            .filter(|node| node.has_tag_name("item"))
            .map(|node| node.attribute("href").unwrap())
        {
            assert!(
                bytes(path, &format!("EPUB/{member}")).is_some(),
                "Missing {member}"
            );
        }
        assert!(entry(path, "chapter-1.xhtml").contains("Title-page text."));
        let chapter = entry(path, "chapter-2.xhtml");
        assert!(chapter.contains("Follow this link") && chapter.contains("Nested synopsis"));
        assert!(!chapter.contains("Soft split — same XHTML."));
        assert!(chapter.contains(&format!("chapter-2.xhtml#item-{nested_id}")));
        assert!(chapter.contains("Embedded illustration"));
        assert!(chapter.contains("notes.xhtml#note-1"));
        let note = entry(path, "notes.xhtml");
        assert!(note.contains("Illustration note.") && note.contains("chapter-2.xhtml#note-ref-1"));
        assert!(entry(path, "chapter-3.xhtml").contains("Final body paragraph."));
        assert!(entry(path, "chapter-4.xhtml").contains("Back matter text."));
        assert!(
            ![
                &chapter,
                &entry(path, "chapter-3.xhtml"),
                &entry(path, "navigation.ncx")
            ]
            .iter()
            .any(|text| text.contains("UNIQUE EXCLUDED MARKER"))
        );
        assert_eq!(
            xml(&chapter).root_element().tag_name().namespace(),
            Some("http://www.w3.org/1999/xhtml")
        );
        assert_eq!(chapter.contains("epub:type="), version == "3.0");
    }
    assert!(
        Command::new("/usr/bin/unzip")
            .args(["-t"])
            .arg(&moved)
            .output()
            .unwrap()
            .status
            .success()
    );
    if let Some(path) = std::env::var_os("SCRIBBLER_EPUB2_READER_FIXTURE") {
        fs::copy(moved, path).unwrap();
    }
}

#[test]
fn epub2_t03_metadata_navigation_and_cover() {
    let directory = FixtureDirectory::new();
    let mut workspace = Workspace::blank();
    let first_id = workspace.selected.unwrap();
    let artwork = png();
    let first = workspace.project.get_mut(first_id).unwrap();
    first.title = "Chapter with child".into();
    first.text = "First body".into();
    first
        .children
        .push(text_item("Nested chapter", "Child body"));
    let mut cover = text_item("Cover artwork", "");
    cover.attachments.push(scribbler::project::Attachment {
        name: "cover.png".into(),
        data_base64: STANDARD.encode(&artwork),
    });
    let cover_id = cover.id;
    workspace.project.items.push(cover);

    start_epub2(&mut workspace, CompilePreset::Ebook);
    let ids = workspace.default_compile_selection();
    let settings = &mut workspace.compile_settings;
    settings.ebook_cover = EbookCoverSource::Item(cover_id);
    settings.book_title = "Title & subtitle".into();
    settings.book_author = "A. Author; B. Author".into();
    settings.book_language = "fr-CA".into();
    settings.ebook_metadata = scribbler::ebook::EbookMetadata {
        contributors: "C. Contributor; D. Contributor".into(),
        subjects: "Sea, Stars".into(),
        description: "A description <here>".into(),
        publisher: "Print house".into(),
        rights: "Rights © 2026".into(),
        date: "2026-11-25".into(),
        identifier: "urn:scribbler:fixture".into(),
    };

    for (visible, cover_page, flat) in [
        (true, true, false),
        (true, false, false),
        (false, true, true),
        (false, false, true),
    ] {
        let settings = &mut workspace.compile_settings;
        settings.ebook_contents.visible = visible;
        settings.ebook_contents.flat = flat;
        settings.ebook_cover_page = cover_page;
        let path = directory
            .0
            .join(format!("variants-{visible}-{cover_page}-{flat}.epub"));
        workspace.compile_to(&ids, &path).unwrap();
        let opf = entry(&path, "package.opf");
        let package = xml(&opf);
        for (tag, expected) in [
            ("title", vec!["Title & subtitle"]),
            ("identifier", vec!["urn:scribbler:fixture"]),
            ("language", vec!["fr-CA"]),
            ("creator", vec!["A. Author", "B. Author"]),
            ("contributor", vec!["C. Contributor", "D. Contributor"]),
            ("subject", vec!["Sea", "Stars"]),
            ("description", vec!["A description <here>"]),
            ("publisher", vec!["Print house"]),
            ("rights", vec!["Rights © 2026"]),
            ("date", vec!["2026-11-25"]),
        ] {
            assert_eq!(
                package
                    .descendants()
                    .filter(|node| node.has_tag_name(tag))
                    .filter_map(|node| node.text())
                    .collect::<Vec<_>>(),
                expected
            );
        }
        assert!(opf.contains("<meta name=\"cover\" content=\"cover-image\"/>"));
        assert_eq!(bytes(&path, "EPUB/cover.png").unwrap(), artwork);
        let spine = package
            .descendants()
            .filter_map(|node| node.attribute("idref"))
            .collect::<Vec<_>>();
        assert_eq!(spine.contains(&"cover"), cover_page);
        assert_eq!(spine.contains(&"contents"), visible);
        let guide = package
            .descendants()
            .filter(|node| node.has_tag_name("reference"))
            .map(|node| {
                (
                    node.attribute("type").unwrap(),
                    node.attribute("href").unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert!(guide.contains(&("text", "chapter-1.xhtml")));
        assert_eq!(guide.contains(&("cover", "cover.xhtml")), cover_page);
        assert_eq!(guide.contains(&("toc", "contents.xhtml#toc")), visible);
        let ncx_text = entry(&path, "navigation.ncx");
        let ncx = xml(&ncx_text);
        let nested = ncx
            .descendants()
            .find(|node| node.has_tag_name("navPoint") && node.attribute("id") == Some("chapter-2"))
            .unwrap();
        assert_eq!(
            nested.parent_element().unwrap().has_tag_name("navPoint"),
            !flat
        );
        assert_eq!(bytes(&path, "EPUB/cover.xhtml").is_some(), cover_page);
        assert_eq!(bytes(&path, "EPUB/contents.xhtml").is_some(), visible);
        if visible {
            assert!(entry(&path, "contents.xhtml").contains("href=\"chapter-2.xhtml\""));
        }
    }
}

#[test]
fn epub2_t04_page_template_screenplay_and_retained_source() {
    let directory = FixtureDirectory::new();
    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    let item = workspace.project.get_mut(id).unwrap();
    item.text = "INT. OFFICE - DAY\nCASEY\nHello".into();
    let mut script = ScriptDocument::from_body(&item.text);
    assert!(script.set_kind(0, Element::Scene, &item.text));
    assert!(script.set_kind(1, Element::Character, &item.text));
    assert!(script.set_kind(2, Element::Dialogue, &item.text));
    item.script = Some(script);
    let image = png();
    let mut rich = DocumentRichText::default();
    rich.insert_image(
        &mut item.text,
        0,
        "Inline image".into(),
        ImageSource::Embedded(STANDARD.encode(&image).into()),
    )
    .unwrap();
    item.rich_text = Some(rich);
    start_epub2(&mut workspace, CompilePreset::EbookScreenplay);

    for (template, screenplay, retain_source) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, true),
    ] {
        let css = "p.character { margin-left: 37%; }";
        workspace.compile_settings.epub2 = scribbler::ebook::Epub2Options {
            adobe_page_template: template,
            screenplay_style: screenplay,
            screenplay_css: css.into(),
            retain_source,
        };
        let path = directory
            .0
            .join(format!("script-{template}-{screenplay}.epub"));
        workspace.compile_to(&[id], &path).unwrap();
        let opf = entry(&path, "package.opf");
        let chapter = entry(&path, "chapter-1.xhtml");
        assert!(chapter.contains("class=\"script scene\""));
        assert!(chapter.contains("class=\"script character\""));
        assert!(chapter.contains("class=\"script dialogue\""));
        assert_eq!(opf.contains("page-template.xpgt"), template);
        assert_eq!(opf.contains("fallback=\"style\""), template);
        assert_eq!(chapter.contains("page-template.xpgt"), template);
        assert_eq!(chapter.contains("screenplay.css"), screenplay);
        assert_eq!(opf.contains("screenplay.css"), screenplay);
        assert_eq!(bytes(&path, "EPUB/page-template.xpgt").is_some(), template);
        if screenplay {
            assert_eq!(entry(&path, "screenplay.css"), css);
        }
        let retained = path.with_extension("source");
        assert_eq!(retained.is_dir(), retain_source);
        if retain_source {
            for name in [
                "mimetype",
                "META-INF/container.xml",
                "EPUB/chapter-1.xhtml",
                "EPUB/contents.xhtml",
                "EPUB/package.opf",
                "EPUB/navigation.ncx",
                "EPUB/style.css",
                "EPUB/page-template.xpgt",
                "EPUB/screenplay.css",
                "EPUB/image-1-1.png",
            ] {
                assert_eq!(
                    fs::read(retained.join(name)).unwrap(),
                    bytes(&path, name).unwrap()
                );
            }
            let away = directory.0.join("moved-script.epub");
            fs::rename(path, &away).unwrap();
            assert_eq!(bytes(&away, "EPUB/image-1-1.png"), Some(image.clone()));
            assert_eq!(entry(&away, "package.opf"), opf);
            if let Some(path) = std::env::var_os("SCRIBBLER_EPUB2_SCREENPLAY_FIXTURE") {
                fs::copy(away, path).unwrap();
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn epub2_t05_cancel_failure_and_retry() {
    use std::os::unix::fs::PermissionsExt as _;

    let directory = FixtureDirectory::new();
    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    workspace.project.get_mut(id).unwrap().text = "Retry reads on its own.".into();
    start_epub2(&mut workspace, CompilePreset::Ebook);
    workspace.compile_settings.epub2.retain_source = true;
    let target = directory.0.join("book.epub");
    fs::write(&target, b"sentinel").unwrap();

    let unopened = |_: &Path, _: Option<&Path>| panic!("unexpected open");
    workspace.finish_compile_export(&[id], None, |_| panic!("unexpected confirmation"), unopened);
    workspace.finish_compile_export(
        &[id],
        Some(target.clone()),
        |path| {
            assert_eq!(path, target);
            false
        },
        unopened,
    );
    assert_eq!(fs::read(&target).unwrap(), b"sentinel");
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    assert_eq!(workspace.compile_selection.as_deref(), Some(&[id][..]));

    let denied = directory.0.join("denied");
    fs::create_dir(&denied).unwrap();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o500)).unwrap();
    workspace.finish_compile_export(
        &[id],
        Some(denied.join("attempt.epub")),
        |_| panic!("unexpected confirmation"),
        unopened,
    );
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .contains("Could not export")
    );
    assert_eq!(fs::read_dir(denied).unwrap().count(), 0);

    let conflict = target.with_extension("source");
    fs::create_dir(&conflict).unwrap();
    fs::write(conflict.join("prior.txt"), b"prior source").unwrap();
    workspace.finish_compile_export(&[id], Some(target.clone()), |_| true, unopened);
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .contains("Could not export")
    );
    assert_eq!(fs::read(&target).unwrap(), b"sentinel");
    assert_eq!(
        fs::read(conflict.join("prior.txt")).unwrap(),
        b"prior source"
    );

    let blocked_file = directory.0.join("blocked.epub");
    fs::create_dir(&blocked_file).unwrap();
    fs::write(blocked_file.join("prior.txt"), b"prior contents").unwrap();
    workspace.finish_compile_export(&[id], Some(blocked_file.clone()), |_| true, unopened);
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .contains("Could not export")
    );
    assert!(!blocked_file.with_extension("source").exists());
    assert_eq!(
        fs::read(blocked_file.join("prior.txt")).unwrap(),
        b"prior contents"
    );
    assert!(!fs::read_dir(&directory.0).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".scribbler-epub-")
    }));

    let retry = directory.0.join("retry.epub");
    workspace.finish_compile_export(
        &[id],
        Some(retry.clone()),
        |_| panic!("unexpected confirmation"),
        unopened,
    );
    assert!(workspace.problem.is_none());
    assert!(workspace.compile_selection.is_none());
    assert!(retry.with_extension("source").is_dir());
    assert!(entry(&retry, "chapter-1.xhtml").contains("Retry reads on its own."));
}
