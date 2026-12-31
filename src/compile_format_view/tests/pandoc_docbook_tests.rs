use super::*;
use scribbler::compile::MarkdownMetadataRow;
use std::{io::Cursor, os::unix::fs::PermissionsExt as _, path::PathBuf, process::Command};

const DOCBOOK_NS: &str = "http://docbook.org/ns/docbook";

fn fixture() -> (Workspace, [Uuid; 2]) {
    let (mut workspace, ids, _) = rich_fixture();
    let draft = workspace
        .project
        .items
        .iter_mut()
        .find(|item| item.kind == Kind::Draft)
        .unwrap();
    draft.children[2].included = false;
    let settings = &mut workspace.compile_settings;
    settings.switch_output(CompileFormat::PandocDocBook);
    settings.set_preset(CompilePreset::BasicPandoc);
    settings.set_item_layout(ids[0], Some(SectionLayout::Title));
    settings.set_item_layout(ids[1], Some(SectionLayout::TitleAndText));
    let selected = workspace.default_compile_selection();
    assert_eq!(selected, ids[..2]);
    (workspace, selected.try_into().unwrap())
}

#[test]
#[ignore = "requires Pandoc on PATH"]
fn pdb_t01_catalog_layout_and_heading_shift() {
    use CompileFormat::{Markdown, PandocDocBook};
    use CompilePreset::{BasicPandoc, MarkdownOutline};

    let (mut workspace, ids) = fixture();
    let artifacts = Artifacts::new();
    let settings = &mut workspace.compile_settings;
    assert!(CompileFormat::ALL.contains(&PandocDocBook));
    assert_eq!(PandocDocBook.extension(), "xml");
    assert!(PandocDocBook.presets().contains(&BasicPandoc));
    assert!(PandocDocBook.presets().contains(&MarkdownOutline));
    settings.switch_output(Markdown);
    settings.set_preset(MarkdownOutline);
    settings.switch_output(PandocDocBook);
    assert_eq!(settings.preset(), BasicPandoc);
    for scope in [CustomFormatScope::Project, CustomFormatScope::Shared] {
        let mut format = CustomFormat::new("DocBook custom".into(), BasicPandoc, settings);
        format.outputs = [PandocDocBook].into_iter().collect();
        let key = settings.store_custom_format(None, scope, format).unwrap();
        assert!(settings.select_custom_format(key));
        settings.switch_output(Markdown);
        assert!(!settings.select_custom_format(key));
        settings.switch_output(PandocDocBook);
        assert_eq!(settings.custom_format(), Some(key));
    }
    settings.set_preset(BasicPandoc);
    settings.markdown_project_metadata.0 = vec![MarkdownMetadataRow {
        key: "Title".into(),
        value: "MetadataTitle".into(),
    }];
    let draft = workspace
        .project
        .items
        .iter_mut()
        .find(|item| item.kind == Kind::Draft)
        .unwrap();
    draft.children[1].text =
        "BravoBody\n\n## NestedHeading\n\n*Emphasized* [LinkLabel](https://example.com).[^note]\n\n[^note]: FootnoteBody".into();
    let export = |workspace: &Workspace, name: &str| {
        let path = artifacts.file(name);
        workspace.compile_to(&ids, &path).unwrap();
        fs::read_to_string(path).unwrap()
    };
    let xml = export(&workspace, "unshifted.xml");
    let parse = |text| {
        roxmltree::Document::parse_with_options(
            text,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let document = parse(&xml);
    let root = document.root_element();
    assert_eq!(root.tag_name().name(), "article");
    assert_eq!(root.tag_name().namespace(), Some(DOCBOOK_NS));
    assert_eq!(root.attribute("version"), Some("5.0"));
    let find = |name| {
        root.descendants()
            .find(|node| node.has_tag_name((DOCBOOK_NS, name)))
            .unwrap()
    };
    assert_eq!(find("title").text(), Some("MetadataTitle"));
    assert_eq!(find("emphasis").text(), Some("Emphasized"));
    assert_eq!(
        find("link").attribute(("http://www.w3.org/1999/xlink", "href")),
        Some("https://example.com")
    );
    assert!(find("footnote").descendants().any(|node| {
        node.text()
            .is_some_and(|text| text.contains("FootnoteBody"))
    }));
    assert!(xml.find("AlphaBinderTitle").unwrap() < xml.find("BravoBinderTitle").unwrap());
    assert!(xml.find("BravoBinderTitle").unwrap() < xml.find("BravoBody").unwrap());
    assert!(!xml.contains("AlphaBody"));
    assert!(!xml.contains("Charlie"));
    let hierarchy = |document: &roxmltree::Document<'_>| {
        document
            .descendants()
            .filter(|node| node.has_tag_name((DOCBOOK_NS, "section")))
            .map(|node| {
                node.ancestors()
                    .filter(|node| node.has_tag_name((DOCBOOK_NS, "section")))
                    .count()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(hierarchy(&document), [1, 1, 2]);
    workspace.compile_settings.pandoc_docbook.heading_shift = -1;
    let shifted = export(&workspace, "shifted.xml");
    assert_eq!(hierarchy(&parse(&shifted)), [1]);
    workspace.compile_settings.pandoc_docbook.heading_shift = 0;
    workspace.compile_settings.set_preset(MarkdownOutline);
    workspace
        .compile_settings
        .set_item_layout(ids[0], Some(SectionLayout::TitleAndSynopsis));
    workspace
        .compile_settings
        .set_item_layout(ids[1], Some(SectionLayout::TitleAndSynopsis));
    let outline = export(&workspace, "outline.xml");
    assert_eq!(hierarchy(&parse(&outline)), [1, 1]);
    for marker in [
        "AlphaBinderTitle",
        "AlphaSynopsis",
        "BravoBinderTitle",
        "BravoSynopsis",
    ] {
        assert!(outline.contains(marker));
    }
    assert!(!outline.contains("Body"));
    assert!(!outline.contains("Charlie"));
    println!(
        "DocBook 5.0 article with info/title, emphasis, xlink:href and footnote. Section depth [1, 1, 2] at shift 0, [1] at shift -1."
    );
}

#[test]
#[ignore = "requires Pandoc on PATH"]
fn pdb_t02_retained_sources_and_images() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use scribbler::rich_text::{ImageSource, RichText};

    let (mut workspace, ids) = fixture();
    let artifacts = Artifacts::new();
    let item = &mut workspace
        .project
        .items
        .iter_mut()
        .find(|item| item.kind == Kind::Draft)
        .unwrap()
        .children[1];
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2, 3)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut rich = RichText::default();
    let offset = item.text.len();
    rich.insert_image(
        &mut item.text,
        offset,
        "Chart".into(),
        ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
    )
    .unwrap();
    item.rich_text = Some(rich);
    let reference = |path| {
        let xml = fs::read_to_string(path).unwrap();
        let document = roxmltree::Document::parse_with_options(
            &xml,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap();
        document
            .descendants()
            .find_map(|node| node.attribute("fileref"))
            .unwrap()
            .to_owned()
    };
    let xml_only = artifacts.file("single.xml");
    workspace.compile_to(&ids, &xml_only).unwrap();
    let image = reference(&xml_only);
    assert!(std::path::Path::new(&image).is_relative());
    assert!(!artifacts.file(&image).exists());
    assert_eq!(fs::read_dir(&artifacts.0).unwrap().count(), 1);

    workspace.compile_settings.pandoc_docbook.retain_source = true;
    let destination = artifacts.file("package.xml");
    workspace.compile_to(&ids, &destination).unwrap();
    let folder = destination.with_extension("");
    let xml = folder.join("package.xml");
    assert_eq!(reference(&xml), image);
    assert_eq!(fs::read(folder.join(&image)).unwrap(), *png.get_ref());
    let markdown = fs::read_to_string(folder.join("manuscript.md")).unwrap();
    assert!(markdown.contains(&format!("]({image})")));
    assert!(markdown.contains("BravoBody"));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
    println!(
        "XML-only output single.xml references {image}. Retained output contains package.xml, manuscript.md, {image}."
    );

    let existing = artifacts.file("existing");
    fs::create_dir(&existing).unwrap();
    let sentinel = existing.join("sentinel");
    fs::write(&sentinel, b"keep me").unwrap();
    workspace.compile_selection = Some(ids.to_vec());
    workspace.finish_compile_export(
        &ids,
        Some(existing.with_extension("xml")),
        |path| {
            assert_eq!(path, existing);
            false
        },
        |_, _| panic!("declined export was opened"),
    );
    assert_eq!(fs::read(&sentinel).unwrap(), b"keep me");
    assert_eq!(fs::read_dir(&existing).unwrap().count(), 1);
    assert!(workspace.compile_selection.is_some());
}

#[test]
#[ignore = "requires SCRIBBLER_PDB_PANDOC pointing to Pandoc"]
fn pdb_t03_unavailable_converter_and_failed_export_recovery() {
    const CHILD: &str = "SCRIBBLER_PDB_T03_CHILD";
    let pandoc = PathBuf::from(std::env::var_os("SCRIBBLER_PDB_PANDOC").unwrap());
    let Some(root) = std::env::var_os(CHILD) else {
        let artifacts = Artifacts::new();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "compile_format_view::tests::pandoc_docbook_tests::pdb_t03_unavailable_converter_and_failed_export_recovery", "--ignored", "--nocapture"])
            .env(CHILD, &artifacts.0)
            .env("PATH", &artifacts.0)
            .output()
            .unwrap();
        println!("{}", String::from_utf8_lossy(&output.stdout));
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    };

    let root = PathBuf::from(root);
    let (mut workspace, ids) = fixture();
    let existing = root.join("existing.xml");
    fs::write(&existing, b"original").unwrap();
    assert!(!CompileSettings::pandoc_word_available());
    assert!(
        workspace
            .compile_to(&ids, &existing)
            .unwrap_err()
            .to_string()
            .contains("Install Pandoc")
    );
    assert_eq!(fs::read(&existing).unwrap(), b"original");
    workspace
        .compile_settings
        .switch_output(CompileFormat::Markdown);
    let standalone = root.join("standalone.md");
    workspace.compile_to(&ids, &standalone).unwrap();
    assert!(
        fs::read_to_string(standalone)
            .unwrap()
            .contains("BravoBody")
    );
    workspace
        .compile_settings
        .switch_output(CompileFormat::PandocDocBook);

    let converter = root.join("pandoc");
    std::os::unix::fs::symlink(&pandoc, &converter).unwrap();
    assert!(CompileSettings::pandoc_word_available());
    workspace.compile_selection = Some(ids.to_vec());
    let before = fs::read_dir(&root).unwrap().count();
    workspace.finish_compile_export(
        &ids,
        None,
        |_| panic!("confirmation on cancel"),
        |_, _| panic!("open on cancel"),
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), before);
    assert_eq!(fs::read(&existing).unwrap(), b"original");

    fs::remove_file(&converter).unwrap();
    for (exit, expected) in [
        (1, "Pandoc exited"),
        (0, "did not produce a DocBook document"),
    ] {
        fs::write(
            &converter,
            format!("#!/bin/sh\nprintf 'fixture diagnostic' >&2\nexit {exit}\n"),
        )
        .unwrap();
        fs::set_permissions(&converter, fs::Permissions::from_mode(0o700)).unwrap();
        workspace.finish_compile_export(
            &ids,
            Some(existing.clone()),
            |_| true,
            |_, _| panic!("open on failure"),
        );
        let problem = workspace.problem.take().unwrap();
        println!("{problem}");
        for detail in ["Could not convert", expected, "fixture diagnostic"] {
            assert!(problem.contains(detail));
        }
        assert_eq!(fs::read(&existing).unwrap(), b"original");
        assert!(workspace.compile_selection.is_some());
    }
    fs::remove_file(&converter).unwrap();
    std::os::unix::fs::symlink(&pandoc, &converter).unwrap();
    let unwritable = root.join("unwritable");
    fs::create_dir(&unwritable).unwrap();
    let protected = unwritable.join("protected.xml");
    fs::write(&protected, b"protected contents").unwrap();
    fs::set_permissions(&unwritable, fs::Permissions::from_mode(0o500)).unwrap();
    workspace.finish_compile_export(
        &ids,
        Some(protected.clone()),
        |_| true,
        |_, _| panic!("open on failed publication"),
    );
    fs::set_permissions(&unwritable, fs::Permissions::from_mode(0o700)).unwrap();
    let problem = workspace.problem.take().unwrap();
    println!("{problem}");
    assert!(problem.contains("Could not publish Pandoc DocBook"));
    assert_eq!(fs::read(&protected).unwrap(), b"protected contents");
    assert_eq!(fs::read(&existing).unwrap(), b"original");
    assert!(workspace.compile_selection.is_some());
    let retry = root.join("retry.xml");
    workspace.finish_compile_export(
        &ids,
        Some(retry.clone()),
        |_| panic!("unexpected replacement"),
        |_, _| Ok(()),
    );
    let xml = fs::read_to_string(&retry).unwrap();
    let document = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        document
            .root_element()
            .has_tag_name((DOCBOOK_NS, "article"))
    );
    assert!(xml.contains("BravoBody"));
    assert!(!xml.contains("Charlie"));
    assert!(workspace.compile_selection.is_none());
}
