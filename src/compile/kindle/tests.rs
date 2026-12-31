use super::*;
use crate::{
    compile::{
        CompilePreset, CompileSection, CompileSectionRole, CompileSettings, CustomFormat,
        CustomFormatScope, EbookCoverSource, PandocEpubVersion, SectionLayout,
    },
    organization::ReferenceTarget,
    project::{Attachment, Item, Kind, Project},
    rich_text::RichText,
};
use std::os::unix::fs::PermissionsExt;

fn test_directory() -> converter::Staging {
    converter::Staging::create(&std::env::temp_dir(), "kindle-test").unwrap()
}

fn witness(path: &Path, conversion: &str) -> KindleConverter {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        path,
        format!(
            "#!/bin/sh\nif [ \"$1\" = -help ]; then\n echo 'Amazon KindleGen V2.999 fixture'\n exit 0\nfi\n[ \"$1:$2:$3:$4\" = 'package.opf:-o:generated.mobi:-dont_append_source' ] || exit 92\n[ -f package.opf ] || exit 93\nprintf 'witness stdout\\n'\nprintf 'witness stderr\\n' >&2\n{conversion}\n"
        ),
    )
    .unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    KindleConverter::check(path).unwrap()
}

fn hybrid_container() -> Vec<u8> {
    let mut book = vec![0; 320];
    book[60..68].copy_from_slice(b"BOOKMOBI");
    book[76..78].copy_from_slice(&4u16.to_be_bytes());
    for (idx, offset) in [120u32, 255, 280, 288].into_iter().enumerate() {
        book[78 + idx * 8..82 + idx * 8].copy_from_slice(&offset.to_be_bytes());
    }
    book[136..140].copy_from_slice(b"MOBI");
    book[140..144].copy_from_slice(&80u32.to_be_bytes());
    book[156..160].copy_from_slice(&6u32.to_be_bytes());
    book[216..220].copy_from_slice(b"EXTH");
    for (offset, value) in [(220, 24u32), (224, 1), (228, 121), (232, 12), (236, 3)] {
        book[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }
    book[280..288].copy_from_slice(b"BOUNDARY");
    book
}

fn prepare_source(path: &Path) -> io::Result<()> {
    fs::write(
        path.join("package.opf"),
        r#"<manifest><item href="image.png"/></manifest>"#,
    )?;
    fs::write(path.join("image.png"), b"witness image")
}

#[test]
fn kindle_t01_catalog_legacy_eligibility_and_fallback() {
    assert!(CompileFormat::ALL.contains(&CompileFormat::Kindle));
    for format in [CompileFormat::Kindle, CompileFormat::LegacyMobi] {
        assert_eq!(format.extension(), "mobi");
        assert_eq!(
            &format.presets()[1..],
            &[
                CompilePreset::Ebook,
                CompilePreset::EbookScreenplay,
                CompilePreset::EbookOutlineDocument,
            ]
        );
    }
    let saved = CompileSettings {
        format: CompileFormat::LegacyMobi,
        ..Default::default()
    };
    for scope in [CustomFormatScope::Project, CustomFormatScope::Shared] {
        for declaration in [CompileFormat::LegacyMobi, CompileFormat::PandocEpub] {
            let mut settings = saved.clone();
            settings.set_preset(CompilePreset::EbookScreenplay);
            assert!(
                !settings.legacy_mobi_eligible(),
                "remembered destination alone"
            );
            let mut custom = CustomFormat::new("Declared".into(), CompilePreset::Ebook, &settings);
            custom.outputs = [declaration].into_iter().collect();
            if declaration == CompileFormat::PandocEpub {
                custom.design.pandoc_epub_design.version = PandocEpubVersion::Epub2;
            }
            let key = settings.store_custom_format(None, scope, custom).unwrap();
            assert!(settings.legacy_mobi_eligible());
            settings.normalize_kindle_destination();
            assert_eq!(settings.format, CompileFormat::LegacyMobi);
            settings.delete_custom_format(key);
            settings.normalize_kindle_destination();
            assert_eq!(settings.format, CompileFormat::Kindle);
            assert_eq!(settings.preset(), CompilePreset::EbookScreenplay);
        }
    }
    let mut history = saved;
    history.normalize_kindle_destination();
    assert_eq!(history.format, CompileFormat::Kindle);
    assert!(KindleConverter::discover_at(&[], None).is_err());
}

#[test]
fn kindle_t02_discovery_manual_selection_and_reset() {
    let directory = test_directory();
    let path = directory.0.join("manual");
    let invalid = directory.0.join("invalid");
    fs::write(&invalid, "#!/bin/sh\necho other tool\n").unwrap();
    fs::set_permissions(&invalid, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(KindleConverter::discover_at(&[], None).is_err());
    assert!(KindleConverter::discover_at(&[], Some(&path)).is_err());
    assert!(KindleConverter::discover_at(&[], Some(&invalid)).is_err());
    let manual = witness(&path, "exit 0");
    assert_eq!(
        KindleConverter::discover_at(&[], Some(&path)).unwrap().path,
        manual.path
    );
    let mut saved = crate::preferences::Preferences::default();
    saved.kindle_converter = Some(path.clone());
    let mut reopened: crate::preferences::Preferences =
        serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert_eq!(
        KindleConverter::discover_at(&[], reopened.kindle_converter.as_deref())
            .unwrap()
            .path,
        path
    );
    reopened.kindle_converter = None;
    assert!(KindleConverter::discover_at(&[], reopened.kindle_converter.as_deref()).is_err());
    let previewer = directory.0.join("Kindle Previewer 3.app");
    let automatic = witness(
        &previewer.join("Contents/MacOS/lib/fc/bin/kindlegen"),
        "exit 0",
    );
    assert_eq!(
        KindleConverter::discover_at(
            std::slice::from_ref(&previewer),
            reopened.kindle_converter.as_deref()
        )
        .unwrap()
        .path,
        automatic.path
    );
    assert_eq!(
        KindleConverter::discover_at(std::slice::from_ref(&previewer), Some(&path))
            .unwrap()
            .path,
        automatic.path
    );
    fs::remove_file(automatic.path).unwrap();
    assert_eq!(
        KindleConverter::discover_at(&[previewer], Some(&path))
            .unwrap()
            .path,
        manual.path
    );
}

#[test]
fn kindle_t03_source_and_container_witness() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let directory = test_directory();
    fs::write(directory.0.join("hybrid.mobi"), hybrid_container()).unwrap();
    let converter = witness(
        &directory.0.join("kindlegen"),
        r#"cp "${0%/*}/hybrid.mobi" generated.mobi"#,
    );
    let mut project = Project::new("Fixture");
    let mut first = Item::new("First Heading", Kind::Text);
    first.text = "First Body link".into();
    let mut second = Item::new("Second Heading", Kind::Text);
    second.text = "Second Body".into();
    let mut excluded = Item::new("Excluded", Kind::Text);
    excluded.text = "UNIQUE_EXCLUDED_MARKER".into();
    excluded.included = false;
    let mut cover = Item::new("Cover", Kind::Text);
    cover.included = false;
    let mut png = io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(1, 1)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    cover.attachments.push(Attachment {
        name: "art.png".into(),
        data_base64: STANDARD.encode(png.get_ref()),
    });
    let mut rich = RichText::default();
    assert!(rich.set_link(&first.text, 11..15, ReferenceTarget::Item(second.id)));
    first.rich_text = Some(rich);
    let mut settings = CompileSettings {
        format: CompileFormat::Kindle,
        kindle: KindleOptions {
            keep_source: true,
            keep_log: true,
        },
        book_title: "Authored Title".into(),
        book_author: "Ada Lovelace".into(),
        ebook_cover: EbookCoverSource::Item(cover.id),
        convert_ebook_links: true,
        ..Default::default()
    };
    settings.set_item_layout(first.id, Some(SectionLayout::TitleAndText));
    settings.set_item_layout(second.id, Some(SectionLayout::Text));
    project.items[0].children = vec![first, excluded, second, cover];
    for (format, filename) in [
        (CompileFormat::Kindle, "current.mobi"),
        (CompileFormat::LegacyMobi, "legacy.mobi"),
    ] {
        if format == CompileFormat::LegacyMobi {
            let mut declaration =
                CustomFormat::new("Legacy".into(), CompilePreset::Ebook, &settings);
            declaration.outputs = [format].into_iter().collect();
            settings
                .store_custom_format(None, CustomFormatScope::Project, declaration)
                .unwrap();
            assert!(settings.legacy_mobi_eligible());
        }
        settings.switch_output(format);
        let destination = directory.0.join(filename);
        let items = project.items[0]
            .children
            .iter()
            .filter(|item| item.included)
            .map(|item| CompileSection {
                item,
                role: CompileSectionRole::MainText,
            });
        settings
            .export_kindle(&project, items, "Fixture", None, &converter, &destination)
            .unwrap();
        let source = destination.with_extension("source");
        let read = |name| fs::read_to_string(source.join(name)).unwrap();
        let package = read("package.opf");
        assert!(package.contains("Authored Title"));
        assert!(package.contains("Ada Lovelace"));
        for resource in package.split("href=\"").skip(1) {
            assert!(source.join(resource.split('"').next().unwrap()).is_file());
        }
        assert!(
            package.find("idref=\"chapter-1\"").unwrap()
                < package.find("idref=\"chapter-2\"").unwrap()
        );
        assert_eq!(fs::read(source.join("cover.png")).unwrap(), *png.get_ref());
        let first = read("chapter-1.xhtml");
        let second = read("chapter-2.xhtml");
        let (_, first_body) = first.split_once("<body").unwrap();
        let (_, second_body) = second.split_once("<body").unwrap();
        assert!(first_body.contains("First Heading") && first_body.contains("First Body"));
        assert!(second_body.contains("Second Body") && !second_body.contains("Second Heading"));
        assert!(first.contains("href=\"chapter-2.xhtml#"));
        assert!(
            !first.contains("UNIQUE_EXCLUDED_MARKER") && !second.contains("UNIQUE_EXCLUDED_MARKER")
        );
        assert!(read("navigation.ncx").contains("chapter-2.xhtml"));
        let output = fs::read(destination).unwrap();
        if format == CompileFormat::Kindle {
            assert_eq!(output, hybrid_container());
        } else {
            assert_eq!(output.len(), 280);
            assert_eq!(&output[76..78], &2u16.to_be_bytes());
            assert_eq!(&output[236..240], &[0xff; 4]);
        }
    }
}

#[test]
fn kindle_t04_independent_source_and_log_artifacts() {
    let directory = test_directory();
    fs::write(directory.0.join("hybrid.mobi"), hybrid_container()).unwrap();
    let converter = witness(
        &directory.0.join("kindlegen"),
        r#"cp "${0%/*}/hybrid.mobi" generated.mobi; touch extra-converter-output"#,
    );
    for format in [CompileFormat::Kindle, CompileFormat::LegacyMobi] {
        for (keep_log, keep_source) in [(false, false), (true, false), (false, true), (true, true)]
        {
            let destination = directory
                .0
                .join(format!("book-{format:?}-{keep_log}-{keep_source}.mobi"));
            let options = KindleOptions {
                keep_log,
                keep_source,
            };
            publish(format, options, &converter, &destination, prepare_source).unwrap();
            assert_eq!(&fs::read(&destination).unwrap()[60..68], b"BOOKMOBI");
            assert_eq!(destination.with_extension("source").is_dir(), keep_source);
            let log = destination.with_extension("log");
            assert_eq!(log.is_file(), keep_log);
            if keep_log {
                let log = fs::read_to_string(log).unwrap();
                assert!(log.contains("witness stdout") && log.contains("witness stderr"));
            }
            if keep_source {
                let source = destination.with_extension("source");
                let manifest = fs::read_to_string(source.join("package.opf")).unwrap();
                assert!(
                    manifest.contains("href=\"image.png\"") && source.join("image.png").is_file()
                );
                assert_eq!(fs::read_dir(source).unwrap().count(), 2);
            }
        }
    }
}

#[test]
fn kindle_t05_failure_preserves_destination_and_retry_works() {
    let directory = test_directory();
    let destination = directory.0.join("protected.mobi");
    let path = directory.0.join("kindlegen");
    let options = KindleOptions {
        keep_log: true,
        keep_source: true,
    };
    fs::write(&destination, b"sentinel ebook").unwrap();
    let sentinel = directory.0.join("user.txt");
    fs::write(&sentinel, b"user file").unwrap();
    let publish_to = |converter, destination| {
        publish(
            CompileFormat::Kindle,
            options,
            converter,
            destination,
            prepare_source,
        )
    };
    let converter = witness(&path, "exit 0");
    fs::remove_file(&path).unwrap();
    assert!(
        publish_to(&converter, &destination)
            .unwrap_err()
            .to_string()
            .contains("Unavailable")
    );
    let converter = witness(&path, "printf 'partial' > generated.mobi; exit 2");
    assert!(
        publish_to(&converter, &destination)
            .unwrap_err()
            .to_string()
            .contains("conversion failed")
    );
    assert!(
        fs::read_to_string(destination.with_extension("failed.log"))
            .unwrap()
            .contains("witness stderr")
    );
    let converter = witness(&path, "exit 0");
    assert!(
        publish_to(&converter, &destination)
            .unwrap_err()
            .to_string()
            .contains("did not generate")
    );
    fs::write(directory.0.join("hybrid.mobi"), hybrid_container()).unwrap();
    let converter = witness(&path, r#"cp "${0%/*}/hybrid.mobi" generated.mobi"#);
    let denied_parent = directory.0.join("denied");
    fs::create_dir(&denied_parent).unwrap();
    fs::set_permissions(&denied_parent, fs::Permissions::from_mode(0o500)).unwrap();
    let denied = denied_parent.join("denied.mobi");
    let denied_result = publish_to(&converter, &denied);
    fs::set_permissions(&denied_parent, fs::Permissions::from_mode(0o700)).unwrap();
    let denied_error = denied_result.unwrap_err();
    assert_eq!(denied_error.kind(), io::ErrorKind::PermissionDenied);
    assert!(denied_error.to_string().contains("Could not publish"));
    let blocked_name = directory.0.join("directory.mobi");
    fs::create_dir(&blocked_name).unwrap();
    assert!(
        publish_to(&converter, &blocked_name)
            .unwrap_err()
            .to_string()
            .contains("Could not publish")
    );
    assert!(!blocked_name.with_extension("source").exists());
    assert!(!blocked_name.with_extension("log").exists());
    assert_eq!(fs::read(&sentinel).unwrap(), b"user file");
    assert_eq!(fs::read(&destination).unwrap(), b"sentinel ebook");
    assert!(!destination.with_extension("source").exists());
    assert!(!destination.with_extension("log").exists());
    publish_to(&converter, &destination).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), hybrid_container());
}
