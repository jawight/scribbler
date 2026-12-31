use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use scribbler::{
    compile::MarkdownMetadataRow,
    rich_text::{CharacterFormat, FormatChange, ImageSource, RichText, StyleKind},
};
use std::{
    io::Cursor,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
};

const ODT: CompileFormat = CompileFormat::MultiMarkdownOdt;
const FODT: CompileFormat = CompileFormat::MultiMarkdownFodt;
const FORMATS: [CompileFormat; 2] = [ODT, FODT];
const MEDIA_TYPE: &str = "application/vnd.oasis.opendocument.text";
const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const LINK: &str = "http://www.w3.org/1999/xlink";

fn isolated_case(case: &str, test: impl FnOnce(&Path, &Path)) {
    const FIXTURE: &str = "SCRIBBLER_MOD_FIXTURE";
    let upstream = std::env::var_os("SCRIBBLER_TEST_MMD")
        .expect("Set SCRIBBLER_TEST_MMD to a compatible MultiMarkdown executable.");
    let upstream = Path::new(&upstream);
    if let Some(root) = std::env::var_os(FIXTURE) {
        test(Path::new(&root), upstream);
        return;
    }
    let artifacts = Artifacts::new();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", case, "--ignored", "--nocapture"])
        .env(FIXTURE, &artifacts.0)
        .env("PATH", &artifacts.0)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    println!("{stdout}");
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stderr}"
    );
}

fn install(root: &Path, converter: &Path) {
    fs::copy(converter, root.join("multimarkdown")).unwrap();
}

fn fixture() -> (Workspace, [Uuid; 3]) {
    let (mut workspace, ids, _) = rich_fixture();
    workspace
        .compile_settings
        .markdown_project_metadata
        .0
        .clear();
    (workspace, ids)
}

fn destination(root: &Path, stem: &str, format: CompileFormat) -> PathBuf {
    root.join(stem).with_extension(format.extension())
}

fn select(workspace: &mut Workspace, format: CompileFormat, preset: CompilePreset) {
    workspace.compile_settings.switch_output(format);
    workspace.compile_settings.set_preset(preset);
}

fn member(path: &Path, name: &str) -> Vec<u8> {
    let result = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(path)
        .arg(name)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "could not read package member {name}"
    );
    result.stdout
}

fn read_content(path: &Path, format: CompileFormat) -> String {
    if format == ODT {
        assert_eq!(member(path, "mimetype"), MEDIA_TYPE.as_bytes());
        String::from_utf8(member(path, "content.xml")).unwrap()
    } else {
        fs::read_to_string(path).unwrap()
    }
}

fn body(document: &roxmltree::Document<'_>) -> String {
    let body = document
        .descendants()
        .find(|node| node.has_tag_name((OFFICE, "body")))
        .unwrap();
    body.descendants()
        .filter(|node| node.is_text())
        .filter_map(|node| node.text())
        .collect()
}

fn add_image(workspace: &mut Workspace, id: Uuid) -> Vec<u8> {
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2, 3)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    let item = workspace.project.get_mut(id).unwrap();
    item.text.push_str("\n\n");
    let offset = item.text.len();
    let mut rich = RichText::default();
    rich.insert_image(
        &mut item.text,
        offset,
        "Diagram".into(),
        ImageSource::Embedded(STANDARD.encode(&png).into()),
    )
    .unwrap();
    item.rich_text = Some(rich);
    png
}

fn image_href<'a>(document: &'a roxmltree::Document<'a>) -> &'a str {
    document
        .descendants()
        .find(|node| node.has_tag_name((DRAW, "image")))
        .unwrap()
        .attribute((LINK, "href"))
        .unwrap()
}

#[test]
#[ignore = "requires a compatible MultiMarkdown executable via SCRIBBLER_TEST_MMD"]
fn mod_t01_catalog_scope_and_layouts() {
    isolated_case(
        "compile_format_view::tests::multimarkdown_odt_tests::mod_t01_catalog_scope_and_layouts",
        |root, converter| {
            install(root, converter);
            let (mut workspace, ids) = fixture();
            let mut excluded = Item::new("ExcludedTitle", Kind::Text);
            excluded.included = false;
            excluded.text = "ExcludedBody".into();
            workspace
                .project
                .items
                .iter_mut()
                .find(|item| item.kind == Kind::Draft)
                .unwrap()
                .children
                .push(excluded);
            let settings = &mut workspace.compile_settings;
            settings.multimarkdown_compatibility = true;
            settings.markdown_project_metadata.0.extend([
                MarkdownMetadataRow {
                    key: "Title".into(),
                    value: "Distinctive Title".into(),
                },
                MarkdownMetadataRow {
                    key: "Author".into(),
                    value: "Distinctive Author".into(),
                },
            ]);
            let selected = workspace.default_compile_selection();
            for format in FORMATS {
                assert!(CompileFormat::ALL.contains(&format));
                assert_eq!(
                    format.presets(),
                    [
                        CompilePreset::Default,
                        CompilePreset::BasicMultiMarkdown,
                        CompilePreset::MmdOpenOfficeDocument,
                        CompilePreset::MarkdownOutline,
                    ]
                );
                let path = destination(root, "scope", format);
                for preset in [
                    CompilePreset::BasicMultiMarkdown,
                    CompilePreset::MmdOpenOfficeDocument,
                ] {
                    select(&mut workspace, format, preset);
                    for (id, layout) in ids.into_iter().zip([
                        SectionLayout::Title,
                        SectionLayout::TitleAndText,
                        SectionLayout::Text,
                    ]) {
                        workspace.compile_settings.set_item_layout(id, Some(layout));
                    }
                    workspace.compile_to(&selected, &path).unwrap();
                    let content = read_content(&path, format);
                    let document = roxmltree::Document::parse(&content).unwrap();
                    let body = body(&document);
                    let positions = [
                        "AlphaBinderTitle",
                        "BravoBinderTitle",
                        "BravoBody",
                        "CharlieBody",
                    ]
                    .map(|marker| body.find(marker).unwrap());
                    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
                    for marker in ["AlphaBody", "CharlieBinderTitle", "Synopsis", "Excluded"] {
                        assert!(!body.contains(marker), "{body}");
                    }
                    let metadata = if format == ODT {
                        String::from_utf8(member(&path, "meta.xml")).unwrap()
                    } else {
                        content
                    };
                    assert!(
                        metadata.contains("<dc:title>Distinctive Title</dc:title>"),
                        "{metadata}"
                    );
                    assert!(metadata.contains("Distinctive Author"), "{metadata}");
                    let metadata = roxmltree::Document::parse(&metadata).unwrap();
                    for node in metadata.descendants().filter(|node| node.is_element()) {
                        if node
                            .text()
                            .is_some_and(|text| text.starts_with("Distinctive"))
                        {
                            println!(
                                "{} {} = {}",
                                format.extension(),
                                node.tag_name().name(),
                                node.text().unwrap()
                            );
                        }
                    }
                }
                select(&mut workspace, format, CompilePreset::MarkdownOutline);
                for layouts in [
                    [
                        SectionLayout::Title,
                        SectionLayout::TitleAndSynopsis,
                        SectionLayout::Title,
                    ],
                    [
                        SectionLayout::DecimalTitle,
                        SectionLayout::DecimalTitleAndSynopsis,
                        SectionLayout::DecimalTitle,
                    ],
                ] {
                    for (id, layout) in ids.into_iter().zip(layouts) {
                        workspace.compile_settings.set_item_layout(id, Some(layout));
                    }
                    workspace.compile_to(&selected, &path).unwrap();
                    let content = read_content(&path, format);
                    let document = roxmltree::Document::parse(&content).unwrap();
                    let body = body(&document);
                    assert!(body.contains("BravoSynopsis"), "{body}");
                    assert!(!body.contains("AlphaSynopsis") && !body.contains("CharlieSynopsis"));
                    assert!(!body.contains("Body") && !body.contains("Excluded"));
                    if layouts[0] == SectionLayout::DecimalTitle {
                        for (ordinal, title) in
                            ["AlphaBinderTitle", "BravoBinderTitle", "CharlieBinderTitle"]
                                .into_iter()
                                .enumerate()
                        {
                            let numbered = format!("{}. {title}", ordinal + 1);
                            assert!(body.contains(&numbered), "{body}");
                            println!("{} {numbered}", format.extension());
                        }
                    }
                }
            }
        },
    );
}

#[test]
#[ignore = "requires a compatible MultiMarkdown executable via SCRIBBLER_TEST_MMD"]
fn mod_t02_image_resources_and_folder_reuse() {
    isolated_case(
        "compile_format_view::tests::multimarkdown_odt_tests::mod_t02_image_resources_and_folder_reuse",
        |root, converter| {
            install(root, converter);
            let (mut workspace, ids) = fixture();
            let png = add_image(&mut workspace, ids[0]);
            for format in FORMATS {
                select(&mut workspace, format, CompilePreset::BasicMultiMarkdown);
                let path = destination(root, "images", format);
                let document = workspace
                    .prepare_multimarkdown_opendocument(&ids[..1])
                    .unwrap();
                let (published, _) = document.publish(&path, None).unwrap();
                let contents = read_content(&published, format);
                let xml = roxmltree::Document::parse(&contents).unwrap();
                let image = image_href(&xml);
                if format == ODT {
                    assert_eq!(published, path);
                    assert!(image.starts_with("Pictures/"), "{image}");
                    assert_eq!(member(&published, image), png);
                    let manifest =
                        String::from_utf8(member(&published, "META-INF/manifest.xml")).unwrap();
                    assert!(manifest.contains(&format!(
                        r#"manifest:full-path="{image}" manifest:media-type="image/png""#
                    )));
                    let moved = root.join("moved.odt");
                    fs::rename(published, &moved).unwrap();
                    assert_eq!(member(&moved, image), png);
                } else {
                    let folder = path.with_extension("");
                    assert_eq!(published, folder.join("images.fodt"));
                    assert!(!path.exists());
                    assert!(!Path::new(image).is_absolute());
                    assert_eq!(fs::read(folder.join(image)).unwrap(), png);
                    fs::write(folder.join("sentinel.txt"), b"preserved bytes").unwrap();
                    let item = workspace.project.get_mut(ids[0]).unwrap();
                    item.text = item.text.replace("AlphaBody", "NewerBody");
                    let document = workspace
                        .prepare_multimarkdown_opendocument(&ids[..1])
                        .unwrap();
                    document.publish(&path, Some(true)).unwrap();
                    assert_eq!(
                        fs::read(folder.join("sentinel.txt")).unwrap(),
                        b"preserved bytes"
                    );
                    assert!(read_content(&published, format).contains("NewerBody"));
                    let moved = root.join("moved");
                    fs::rename(folder, &moved).unwrap();
                    assert_eq!(fs::read(moved.join(image)).unwrap(), png);

                    let control = destination(root, "no-image", format);
                    workspace.compile_to(&ids[1..2], &control).unwrap();
                    assert!(control.is_file() && !control.with_extension("").exists());
                }
            }
        },
    );
}

#[test]
#[ignore = "requires a compatible MultiMarkdown executable via SCRIBBLER_TEST_MMD"]
fn mod_t03_human_readable_and_hidden_index_entries() {
    isolated_case(
        "compile_format_view::tests::multimarkdown_odt_tests::mod_t03_human_readable_and_hidden_index_entries",
        |root, converter| {
            install(root, converter);
            let (mut workspace, ids) = fixture();
            let mut rich = RichText::default();
            let visible = "Amber & Rain";
            let key = "Hidden <Keyword>";
            let text = format!("Before {visible} between {key} after");
            for (name, marker) in [("Index Term", visible), ("Index Key", key)] {
                let style = workspace.project.formatting.save_style(
                    name,
                    StyleKind::Character,
                    CharacterFormat::default(),
                );
                let start = text.find(marker).unwrap();
                assert!(rich.apply(
                    &text,
                    start..start + marker.len(),
                    FormatChange::Set(CharacterFormat {
                        named_style: Some(style),
                        ..Default::default()
                    },)
                ));
            }
            let item = workspace.project.get_mut(ids[0]).unwrap();
            item.text = text;
            item.rich_text = Some(rich);
            workspace
                .compile_settings
                .markdown
                .escape_special_characters = true;
            for format in FORMATS {
                for preset in [
                    CompilePreset::MmdOpenOfficeDocument,
                    CompilePreset::BasicMultiMarkdown,
                ] {
                    select(&mut workspace, format, preset);
                    let stem = if preset == CompilePreset::MmdOpenOfficeDocument {
                        "index"
                    } else {
                        "index-control"
                    };
                    let path = destination(root, stem, format);
                    workspace.compile_to(&ids[..1], &path).unwrap();
                    let contents = read_content(&path, format);
                    let xml = roxmltree::Document::parse(&contents).unwrap();
                    assert!(
                        !xml.descendants()
                            .any(|node| node.has_tag_name((TEXT, "alphabetical-index")))
                    );
                    let marks = xml
                        .descendants()
                        .filter(|node| node.has_tag_name((TEXT, "alphabetical-index-mark")))
                        .map(|node| node.attribute((TEXT, "string-value")).unwrap())
                        .collect::<Vec<_>>();
                    let body = body(&xml);
                    assert!(body.contains("Before Amber & Rain between"), "{body}");
                    assert!(body.contains("after"), "{body}");
                    if preset == CompilePreset::MmdOpenOfficeDocument {
                        assert_eq!(marks, [visible, key]);
                        assert!(!body.contains("Hidden"));
                    } else {
                        assert!(marks.is_empty());
                        assert!(body.contains("Hidden"), "{body}");
                        println!(
                            "{} Basic MultiMarkdown body: {}",
                            format.extension(),
                            body.trim()
                        );
                    }
                }
            }
        },
    );
}

#[test]
#[ignore = "requires a compatible MultiMarkdown executable via SCRIBBLER_TEST_MMD"]
fn mod_t04_cancellation_failure_and_retry() {
    isolated_case(
        "compile_format_view::tests::multimarkdown_odt_tests::mod_t04_cancellation_failure_and_retry",
        |root, converter| {
            let (mut workspace, ids) = fixture();
            add_image(&mut workspace, ids[0]);
            for format in FORMATS {
                let installed = root.join("multimarkdown");
                if installed.exists() {
                    fs::remove_file(&installed).unwrap();
                }
                select(&mut workspace, format, CompilePreset::MmdOpenOfficeDocument);
                workspace.compile_selection = Some(ids[..1].to_vec());
                let path = destination(root, "previous", format);
                let existing = if format == ODT {
                    path.clone()
                } else {
                    let folder = path.with_extension("");
                    fs::create_dir(&folder).unwrap();
                    fs::write(folder.join("sentinel"), b"unrelated").unwrap();
                    folder.join(path.file_name().unwrap())
                };
                fs::write(&existing, b"previous document").unwrap();
                let document = workspace
                    .prepare_multimarkdown_opendocument(&ids[..1])
                    .unwrap();
                workspace.finish_compile_export(
                    &ids[..1],
                    None,
                    |_| panic!("canceled export requested replacement"),
                    |_, _| panic!("canceled export opened output"),
                );
                assert_eq!(fs::read(&existing).unwrap(), b"previous document");
                let unavailable = document.publish(&path, Some(true)).unwrap_err();
                assert!(unavailable.to_string().contains("Install MultiMarkdown"));
                assert_eq!(fs::read(&existing).unwrap(), b"previous document");
                workspace
                    .compile_settings
                    .switch_output(CompileFormat::Markdown);
                let source = destination(root, "standalone", CompileFormat::Markdown);
                workspace.compile_to(&ids[1..2], &source).unwrap();
                assert!(fs::read_to_string(source).unwrap().contains("BravoBody"));
                workspace.compile_settings.switch_output(format);

                fs::write(
                    &installed,
                    "#!/bin/sh\nprintf 'converter diagnostic' >&2\nexit 12\n",
                )
                .unwrap();
                fs::set_permissions(&installed, fs::Permissions::from_mode(0o700)).unwrap();
                let failed = document.publish(&path, Some(true)).unwrap_err();
                assert!(failed.to_string().contains("converter diagnostic"));
                assert_eq!(fs::read(&existing).unwrap(), b"previous document");
                fs::remove_file(&installed).unwrap();
                install(root, converter);

                let conflict = if format == ODT {
                    destination(root, "blocked", format)
                } else {
                    let source = destination(root, "probe", format);
                    let (published, _) = document.publish(&source, None).unwrap();
                    let contents = read_content(&published, format);
                    let xml = roxmltree::Document::parse(&contents).unwrap();
                    existing.parent().unwrap().join(image_href(&xml))
                };
                fs::create_dir(&conflict).unwrap();
                fs::write(conflict.join("sentinel"), b"conflict bytes").unwrap();
                let blocked_path = if format == ODT { &conflict } else { &path };
                let blocked = document.publish(blocked_path, Some(true)).unwrap_err();
                assert!(
                    blocked
                        .to_string()
                        .contains("Could not publish OpenDocument")
                );
                assert_eq!(fs::read(&existing).unwrap(), b"previous document");
                assert_eq!(
                    fs::read(conflict.join("sentinel")).unwrap(),
                    b"conflict bytes"
                );
                fs::remove_dir_all(conflict).unwrap();

                assert_eq!(
                    workspace.compile_settings.preset(),
                    CompilePreset::MmdOpenOfficeDocument
                );
                assert!(workspace.compile_selection.is_some());
                let (published, _) = workspace
                    .prepare_multimarkdown_opendocument(&ids[..1])
                    .unwrap()
                    .publish(&path, Some(true))
                    .unwrap();
                assert_eq!(published, existing);
                assert!(read_content(&published, format).contains("AlphaBody"));
                if format == FODT {
                    assert_eq!(
                        fs::read(published.parent().unwrap().join("sentinel")).unwrap(),
                        b"unrelated"
                    );
                }
            }
        },
    );
}
