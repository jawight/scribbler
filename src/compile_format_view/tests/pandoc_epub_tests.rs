use super::*;
use crate::compile_destinations;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use scribbler::rich_text::{ImageSource, RichText};
use scribbler::{
    compile::{EbookCoverSource, MarkdownMetadataRow, PandocEpubVersion},
    project::Attachment,
};
use std::{
    io::Cursor,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
};

fn fixture() -> (Workspace, [Uuid; 2]) {
    let (mut workspace, ids, _) = rich_fixture();
    let draft = workspace
        .project
        .items
        .iter_mut()
        .find(|item| item.kind == Kind::Draft)
        .unwrap();
    draft.children.swap(0, 1);
    draft.children[2].included = false;
    let settings = &mut workspace.compile_settings;
    settings.switch_output(CompileFormat::PandocEpub);
    settings.set_preset(CompilePreset::BasicPandoc);
    settings.set_item_layout(ids[0], Some(SectionLayout::TitleAndText));
    settings.set_item_layout(ids[1], Some(SectionLayout::TitleAndText));
    settings.markdown_project_metadata.0 = vec![MarkdownMetadataRow {
        key: "Title".into(),
        value: "Authored Title".into(),
    }];
    let selected = workspace.default_compile_selection();
    assert_eq!(selected, [ids[1], ids[0]]);
    (workspace, selected.try_into().unwrap())
}

fn output(path: &Path, options: &[&str]) -> Vec<u8> {
    let output = Command::new("/usr/bin/unzip")
        .args(options)
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn entries(path: &Path) -> Vec<String> {
    String::from_utf8(output(path, &["-Z1"]))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn entry(path: &Path, name: &str) -> Vec<u8> {
    let output = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(path)
        .arg(name)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn xml(path: &Path, name: &str) -> String {
    String::from_utf8(entry(path, name)).unwrap()
}

fn chapters(path: &Path) -> Vec<String> {
    entries(path)
        .into_iter()
        .filter(|name| name.starts_with("EPUB/text/ch"))
        .map(|name| xml(path, &name))
        .collect()
}

fn package(path: &Path) -> String {
    assert_eq!(entry(path, "mimetype"), b"application/epub+zip");
    xml(path, "EPUB/content.opf")
}

fn version() {
    let result = Command::new("pandoc").arg("--version").output().unwrap();
    assert!(result.status.success());
    let version = String::from_utf8(result.stdout).unwrap();
    println!("{}", version.lines().next().unwrap());
}

#[test]
#[ignore = "requires Pandoc on PATH"]
fn pan_epub_01_destination_scope_and_versions() {
    version();
    let (mut workspace, ids) = fixture();
    workspace.open_compile();
    assert!(
        compile_destinations(workspace.pandoc_word_available)
            .any(|format| format == CompileFormat::PandocEpub)
    );
    workspace
        .compile_settings
        .switch_output(CompileFormat::PandocEpub);
    let options = CompileFormat::PandocEpub.presets();
    assert!(options.contains(&CompilePreset::BasicPandoc));
    assert!(options.contains(&CompilePreset::MarkdownOutline));
    let artifacts = Artifacts::new();
    for (version, package_version, preset) in [
        (PandocEpubVersion::Epub2, "2.0", CompilePreset::BasicPandoc),
        (
            PandocEpubVersion::Epub3,
            "3.0",
            CompilePreset::MarkdownOutline,
        ),
    ] {
        let settings = &mut workspace.compile_settings;
        settings.set_preset(preset);
        settings.pandoc_epub_design.version = version;
        for id in ids {
            let layout = if preset == CompilePreset::MarkdownOutline {
                SectionLayout::DecimalTitleAndSynopsis
            } else {
                SectionLayout::TitleAndText
            };
            settings.set_item_layout(id, Some(layout));
        }
        let path = artifacts.file(&format!("version-{package_version}.epub"));
        workspace.compile_to(&ids, &path).unwrap();
        let opf = package(&path);
        let opf = roxmltree::Document::parse(&opf).unwrap();
        assert_eq!(
            opf.root_element().attribute("version"),
            Some(package_version)
        );
        let body = chapters(&path).join("\n");
        assert!(body.find("BravoBinderTitle").unwrap() < body.find("AlphaBinderTitle").unwrap());
        assert!(!body.contains("Charlie"));
        assert_eq!(
            body.contains("BravoBody"),
            preset == CompilePreset::BasicPandoc
        );
        assert_eq!(
            body.contains("BravoSynopsis"),
            preset == CompilePreset::MarkdownOutline
        );
        println!("{preset:?} → OPF {package_version}");
    }
}

#[test]
#[ignore = "requires Pandoc on PATH"]
fn pan_epub_02_heading_split_and_contents() {
    version();
    let (mut workspace, ids) = fixture();
    let draft = workspace
        .project
        .items
        .iter_mut()
        .find(|item| item.kind == Kind::Draft)
        .unwrap();
    draft.children[0]
        .text
        .push_str("\n\n## SectionHeading\n\nSectionBody\n\n### DetailHeading\n\nDetailBody");
    let artifacts = Artifacts::new();
    let mut export = |name: &str, shift, split, contents, depth| {
        let settings = &mut workspace.compile_settings.pandoc_epub;
        settings.heading_shift = shift;
        settings.split_level = split;
        settings.contents = contents;
        settings.contents_depth = depth;
        let path = artifacts.file(&format!("{name}.epub"));
        workspace.compile_to(&ids, &path).unwrap();
        (
            chapters(&path),
            xml(&path, "EPUB/nav.xhtml"),
            xml(&path, "EPUB/toc.ncx"),
            package(&path),
        )
    };
    let default = export("default", 0, 1, false, 1);
    let disabled_depth_three = export("disabled-three", 0, 1, false, 3);
    assert_eq!(default.0, disabled_depth_three.0);
    assert_eq!(default.1, disabled_depth_three.1);
    assert!(default.2.contains("BravoBinderTitle"));
    assert!(disabled_depth_three.2.contains("BravoBinderTitle"));
    assert!(!default.3.contains("<itemref idref=\"nav\""));
    let split = export("split", 0, 2, false, 1);
    assert!(split.0.len() > default.0.len());
    assert!(
        default
            .0
            .iter()
            .any(|chapter| chapter.contains("BravoBinderTitle</h1>")
                && chapter.contains("SectionHeading</h2>"))
    );
    assert!(
        split
            .0
            .iter()
            .any(|chapter| chapter.contains("SectionHeading")
                && !chapter.contains("BravoBinderTitle"))
    );
    let shifted = export("shifted", 1, 1, false, 1);
    assert!(shifted.0.join("\n").contains("SectionHeading</h3>"));
    assert!(shifted.0.join("\n").contains("BravoBinderTitle</h2>"));
    let shallow = export("shallow", 0, 1, true, 1);
    let deep = export("deep", 0, 1, true, 3);
    assert!(shallow.1.contains("BravoBinderTitle"));
    assert!(!shallow.1.contains("DetailHeading"));
    assert!(deep.1.contains("DetailHeading"));
    assert!(deep.3.contains("<itemref idref=\"nav\""));
    println!(
        "Split level 1: {} content documents. Split level 2: {}. Contents disabled retains nav.xhtml and toc.ncx outside the reading-order TOC.",
        default.0.len(),
        split.0.len()
    );
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut result = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(width, height)
        .write_to(&mut result, image::ImageFormat::Png)
        .unwrap();
    result.into_inner()
}

fn add_images(workspace: &mut Workspace) -> (Vec<u8>, Vec<u8>) {
    let cover = png(2, 3);
    let body = png(3, 2);
    let mut art = Item::new("Cover Artwork", Kind::Text);
    art.attachments.push(Attachment {
        name: "cover.png".into(),
        data_base64: STANDARD.encode(&cover),
    });
    workspace.compile_settings.pandoc_epub.cover = EbookCoverSource::Item(art.id);
    workspace.project.items.push(art);
    let draft = workspace
        .project
        .items
        .iter_mut()
        .find(|item| item.kind == Kind::Draft)
        .unwrap();
    let item = &mut draft.children[0];
    let mut rich = RichText::default();
    item.text.push_str("\n\n");
    let offset = item.text.len();
    rich.insert_image(
        &mut item.text,
        offset,
        "Body Illustration".into(),
        ImageSource::Embedded(STANDARD.encode(&body).into()),
    )
    .unwrap();
    item.rich_text = Some(rich);
    (cover, body)
}

const CSS: &str = "p { color: #123abc; }";

#[test]
#[ignore = "requires Pandoc on PATH"]
fn pan_epub_03_metadata_and_portable_resources() {
    version();
    let (mut workspace, ids) = fixture();
    let (cover, body) = add_images(&mut workspace);
    let artifacts = Artifacts::new();
    workspace.compile_settings.pandoc_epub_design.css = CSS.into();
    workspace.compile_settings.pandoc_epub.custom_identifier = true;
    workspace.compile_settings.pandoc_epub.identifier = "urn:test:one&two".into();
    workspace.compile_settings.pandoc_epub.language = "fr-CA".into();
    for customized in [true, false] {
        if !customized {
            workspace.compile_settings.pandoc_epub.cover = EbookCoverSource::None;
            workspace.compile_settings.pandoc_epub_design.css.clear();
            workspace.compile_settings.pandoc_epub.identifier = "  ".into();
            workspace.compile_settings.pandoc_epub.language.clear();
        }
        let path = artifacts.file("publication.epub");
        workspace.compile_to(&ids, &path).unwrap();
        let moved = Artifacts::new();
        let moved_path = moved.file("moved.epub");
        fs::rename(path, &moved_path).unwrap();
        let opf = package(&moved_path);
        let document = roxmltree::Document::parse(&opf).unwrap();
        let metadata = |name| {
            document
                .descendants()
                .find(|node| node.has_tag_name(("http://purl.org/dc/elements/1.1/", name)))
                .unwrap()
                .text()
                .unwrap()
        };
        assert_eq!(metadata("title"), "Authored Title");
        let manifest = document
            .descendants()
            .filter(|node| node.has_tag_name(("http://www.idpf.org/2007/opf", "item")))
            .collect::<Vec<_>>();
        let cover_item = manifest
            .iter()
            .find(|node| node.attribute("properties") == Some("cover-image"));
        assert_eq!(cover_item.is_some(), customized);
        if customized {
            assert_eq!(metadata("identifier"), "urn:test:one&two");
            assert_eq!(metadata("language"), "fr-CA");
            let href = cover_item.unwrap().attribute("href").unwrap();
            assert_eq!(entry(&moved_path, &format!("EPUB/{href}")), cover);
        } else {
            Uuid::parse_str(metadata("identifier").strip_prefix("urn:uuid:").unwrap()).unwrap();
            assert_eq!(metadata("language"), "en");
        }
        let chapters = chapters(&moved_path);
        let chapter = chapters
            .iter()
            .find(|chapter| chapter.contains("<img "))
            .unwrap();
        let chapter = roxmltree::Document::parse_with_options(
            chapter,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap();
        let src = chapter
            .descendants()
            .find_map(|node| node.attribute("src"))
            .unwrap();
        let src = src.strip_prefix("../").unwrap();
        assert_eq!(entry(&moved_path, &format!("EPUB/{src}")), body);
        let has_css = manifest
            .iter()
            .filter(|node| node.attribute("media-type") == Some("text/css"))
            .any(|node| {
                let href = node.attribute("href").unwrap();
                let linked = chapter.descendants().any(|node| {
                    node.attribute("rel") == Some("stylesheet")
                        && node
                            .attribute("href")
                            .and_then(|value| value.strip_prefix("../"))
                            == Some(href)
                });
                linked && xml(&moved_path, &format!("EPUB/{href}")).contains(CSS)
            });
        assert_eq!(has_css, customized);
    }
}

#[test]
#[ignore = "requires Pandoc on PATH"]
fn pan_epub_04_source_retention() {
    version();
    let (mut workspace, ids) = fixture();
    let (_, body) = add_images(&mut workspace);
    workspace.compile_settings.pandoc_epub.cover = EbookCoverSource::None;
    workspace.compile_settings.pandoc_epub_design.css = CSS.into();
    let artifacts = Artifacts::new();
    let standalone = artifacts.file("standalone.epub");
    workspace.compile_to(&ids, &standalone).unwrap();
    package(&standalone);
    assert_eq!(fs::read_dir(&artifacts.0).unwrap().count(), 1);
    workspace.compile_settings.pandoc_epub.retain_source = true;
    let destination = artifacts.file("retained.epub");
    workspace.compile_to(&ids, &destination).unwrap();
    assert!(!destination.exists());
    let folder = destination.with_extension("");
    package(&folder.join("retained.epub"));
    let markdown = fs::read_to_string(folder.join("manuscript.md")).unwrap();
    assert!(markdown.contains("BravoBody"));
    let image = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .find(|name| name.ends_with(".png"))
        .unwrap();
    assert!(markdown.contains(&format!("]({image})")));
    assert_eq!(fs::read(folder.join(&image)).unwrap(), body);
    assert_eq!(
        fs::read_to_string(folder.join("stylesheet.css")).unwrap(),
        CSS
    );
    assert!(folder.join("staged-resources.lua").is_file());
}

#[test]
#[ignore = "requires SCRIBBLER_PANDOC_EPUB_TEST pointing to Pandoc"]
fn pan_epub_05_unavailability_cancellation_failure_and_retry() {
    const CHILD: &str = "SCRIBBLER_PANDOC_EPUB_CHILD";
    let pandoc = PathBuf::from(std::env::var_os("SCRIBBLER_PANDOC_EPUB_TEST").unwrap());
    let Some(root) = std::env::var_os(CHILD) else {
        let artifacts = Artifacts::new();
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "compile_format_view::tests::pandoc_epub_tests::pan_epub_05_unavailability_cancellation_failure_and_retry", "--ignored", "--nocapture"])
            .env(CHILD, &artifacts.0)
            .env("PATH", &artifacts.0)
            .output().unwrap();
        println!("{}", String::from_utf8_lossy(&result.stdout));
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    };
    let root = PathBuf::from(root);
    let (mut workspace, ids) = fixture();
    workspace.open_compile();
    assert!(
        !compile_destinations(workspace.pandoc_word_available)
            .any(|format| format == CompileFormat::PandocEpub)
    );
    assert!(
        compile_destinations(workspace.pandoc_word_available)
            .any(|format| format == CompileFormat::Ebook)
    );
    let converter = root.join("pandoc");
    std::os::unix::fs::symlink(&pandoc, &converter).unwrap();
    version();
    workspace.open_compile();
    assert!(workspace.pandoc_word_available);
    workspace
        .compile_settings
        .switch_output(CompileFormat::PandocEpub);
    let prior = root.join("existing.epub");
    fs::write(&prior, b"prior publication").unwrap();
    let count = fs::read_dir(&root).unwrap().count();
    workspace.finish_compile_export(
        &ids,
        None,
        |_| panic!("confirmed canceled export"),
        |_, _| panic!("opened canceled export"),
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), count);
    assert_eq!(fs::read(&prior).unwrap(), b"prior publication");
    fs::remove_file(&converter).unwrap();
    workspace.finish_compile_export(
        &ids,
        Some(prior.clone()),
        |_| true,
        |_, _| panic!("opened unavailable export"),
    );
    let problem = workspace.problem.take().unwrap();
    assert!(problem.contains("Pandoc is unavailable"));
    println!("{problem}");
    assert_eq!(fs::read(&prior).unwrap(), b"prior publication");
    for (status, expected) in [(1, "Pandoc exited"), (0, "Pandoc did not produce an ebook")] {
        fs::write(
            &converter,
            format!("#!/bin/sh\nprintf 'fixture diagnostic' >&2\nexit {status}\n"),
        )
        .unwrap();
        fs::set_permissions(&converter, fs::Permissions::from_mode(0o700)).unwrap();
        workspace.finish_compile_export(
            &ids,
            Some(prior.clone()),
            |_| true,
            |_, _| panic!("opened failed export"),
        );
        let problem = workspace.problem.take().unwrap();
        assert!(problem.contains(expected) && problem.contains("fixture diagnostic"));
        println!("{problem}");
        assert_eq!(fs::read(&prior).unwrap(), b"prior publication");
        assert!(workspace.compile_selection.is_some());
    }
    fs::remove_file(&converter).unwrap();
    std::os::unix::fs::symlink(&pandoc, &converter).unwrap();
    let locked = root.join("locked");
    fs::create_dir(&locked).unwrap();
    let protected = locked.join("protected.epub");
    fs::write(&protected, b"protected publication").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    workspace.finish_compile_export(
        &ids,
        Some(protected.clone()),
        |_| true,
        |_, _| panic!("opened denied export"),
    );
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    let problem = workspace.problem.take().unwrap();
    assert!(problem.contains("Could not publish Pandoc EPUB"));
    println!("{problem}");
    assert_eq!(fs::read(&protected).unwrap(), b"protected publication");
    assert_eq!(fs::read(&prior).unwrap(), b"prior publication");
    assert!(workspace.compile_selection.is_some());
    workspace.finish_compile_export(&ids, Some(prior.clone()), |_| true, |_, _| Ok(()));
    package(&prior);
    assert!(workspace.compile_selection.is_none());
}
