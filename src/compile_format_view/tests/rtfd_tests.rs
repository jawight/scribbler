use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use scribbler::{
    compile::RtfdEndnotePlacement,
    rich_text::{AnnotationKind, FormatChange, ImageSource, RichText},
};
use std::{cell::Cell, io::Cursor, path::Path};

fn readback(artifacts: &Artifacts, package: &Path) -> String {
    let probe = artifacts.file("read.swift");
    fs::write(
        &probe,
        r#"
import AppKit

let url = URL(fileURLWithPath: CommandLine.arguments[1])
let files = try FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: nil)
let members = try Dictionary(uniqueKeysWithValues: files.map {
    ($0.lastPathComponent, FileWrapper(regularFileWithContents: try Data(contentsOf: $0)))
})
var properties: NSDictionary?
let document = NSAttributedString(
    rtfdFileWrapper: FileWrapper(directoryWithFileWrappers: members),
    documentAttributes: &properties
)!
print(document.string)
for name in ["Title", "Author", "Keywords", "Subject"] {
    let value = properties?["NS\(name)DocumentAttribute"] ?? ""
    if let values = value as? [String] {
        print("\(name):\(values.joined(separator: ", "))")
    } else {
        print("\(name):\(value)")
    }
}
let range = NSRange(location: 0, length: document.length)
document.enumerateAttribute(.font, in: range) { value, span, _ in
    if let font = value as? NSFont, NSFontManager.shared.traits(of: font).contains(.boldFontMask) {
        print("Bold:\((document.string as NSString).substring(with: span))")
    }
}
document.enumerateAttribute(.attachment, in: range) { value, _, _ in
    if let attachment = value as? NSTextAttachment,
       let data = attachment.fileWrapper?.regularFileContents,
       let bitmap = NSBitmapImageRep(data: data),
       let color = bitmap.colorAt(x: 0, y: 0) {
        print("Pixel:\(Int((color.redComponent * 255).rounded())),\(Int((color.greenComponent * 255).rounded())),\(Int((color.blueComponent * 255).rounded()))")
    }
}
"#,
    )
    .unwrap();
    let output = std::process::Command::new("/usr/bin/swift")
        .env("CLANG_MODULE_CACHE_PATH", artifacts.file("swift-cache"))
        .arg(probe)
        .arg(package)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn png(color: [u8; 3]) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(4, 4, image::Rgb(color))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn rtfd_t01_destination_scope_and_text_readback() {
    let (mut workspace, ids, types) = rich_fixture();
    let item = workspace.project.get_mut(ids[0]).unwrap();
    item.text = "Café 😀 AlphaBody".into();
    let mut rich = RichText::default();
    assert!(rich.apply(&item.text, 0.."Café".len(), FormatChange::Bold(true)));
    item.rich_text = Some(rich);
    workspace.project.get_mut(ids[2]).unwrap().included = false;
    workspace.open_compile();
    let settings = &mut workspace.compile_settings;
    settings.switch_output(CompileFormat::Rtfd);
    assert_ne!(settings.format.name(), CompileFormat::Rtf.name());
    assert_eq!(settings.format.extension(), "rtfd");
    assert_eq!(settings.preset(), CompilePreset::Default);
    assert_eq!(
        settings.format.presets(),
        &[
            CompilePreset::Default,
            CompilePreset::EnumeratedOutline,
            CompilePreset::FullIndentedOutline,
            CompilePreset::ManuscriptCourier,
            CompilePreset::ManuscriptTimes,
            CompilePreset::Modern,
            CompilePreset::OutlineDocument,
            CompilePreset::PaperbackFiveByEight,
            CompilePreset::PaperbackSixByNine,
            CompilePreset::ProofCopy,
            CompilePreset::ScriptOrScreenplay,
        ]
    );
    let mut custom = CustomFormat::from_preset(
        "RTFD design".into(),
        CompilePreset::ManuscriptCourier,
        settings,
    );
    assert!(custom.outputs.contains(&CompileFormat::Rtfd));
    assert!(custom.set_output_supported(CompileFormat::Rtfd, false));
    assert!(custom.set_output_supported(CompileFormat::Rtfd, true));
    settings.set_section_type_layout(types[0], Some(SectionLayout::TitleAndText));
    settings.set_section_type_layout(types[1], Some(SectionLayout::TitleAndSynopsis));
    let selected = workspace.default_compile_selection();
    assert_eq!(selected, ids[..2]);

    let artifacts = Artifacts::new();
    workspace.finish_compile_export(
        &selected,
        Some(artifacts.file("Draft")),
        |_| panic!("unexpected replacement"),
        |_, _| panic!("unexpected opening"),
    );
    let path = artifacts.file("Draft.rtfd");
    assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
    assert!(path.join("TXT.rtf").is_file());
    let text = readback(&artifacts, &path);
    assert!(text.contains("Café 😀 AlphaBody"), "{text}");
    assert!(text.contains("Bold:Café"), "{text}");
    assert!(text.contains("BravoSynopsis"), "{text}");
    assert!(text.find("AlphaBinderTitle").unwrap() < text.find("BravoBinderTitle").unwrap());
    for excluded in ["AlphaSynopsis", "BravoBody", "Charlie"] {
        assert!(!text.contains(excluded), "{text}");
    }
}

#[test]
fn rtfd_t02_moved_graphics_and_current_link_source() {
    let (mut workspace, ids, _) = rich_fixture();
    let artifacts = Artifacts::new();
    let disk = artifacts.file("Disk");
    let project = artifacts.file("Project");
    for directory in [&disk, &project] {
        fs::create_dir(directory).unwrap();
    }
    let disk_source = disk.join("Same.png");
    let project_source = project.join("Same.png");
    fs::write(&disk_source, png([255, 255, 0])).unwrap();
    fs::write(&project_source, png([0, 0, 255])).unwrap();
    workspace.path = Some(project.join("Draft.scbr"));
    let item = workspace.project.get_mut(ids[0]).unwrap();
    let mut rich = RichText::default();
    let source = [
        ImageSource::Embedded(STANDARD.encode(png([255, 0, 0])).into()),
        ImageSource::Linked(disk_source.clone()),
        ImageSource::Linked("Same.png".into()),
    ];
    for (index, source) in source.into_iter().enumerate() {
        let anchor = item.text.len();
        rich.insert_image(
            &mut item.text,
            anchor,
            if index == 0 {
                "Embedded.png"
            } else {
                "Same.png"
            }
            .into(),
            source,
        )
        .unwrap();
    }
    item.rich_text = Some(rich);
    fs::write(&disk_source, png([0, 255, 0])).unwrap();
    workspace
        .compile_settings
        .switch_output(CompileFormat::Rtfd);
    let mut moved = Vec::new();
    for embed in [true, false] {
        workspace.compile_settings.rtfd_embed_linked_images = embed;
        let path = artifacts.file(&format!("images-{embed}.rtfd"));
        workspace.compile_to(&ids[..1], &path).unwrap();
        let moved_path = artifacts.file(&format!("moved-{embed}.rtfd"));
        fs::rename(path, &moved_path).unwrap();
        moved.push(moved_path);
    }
    fs::remove_file(disk_source).unwrap();
    fs::remove_file(project_source).unwrap();

    let portable = readback(&artifacts, &moved[0]);
    for pixel in ["255,0,0", "0,255,0", "0,0,255"] {
        assert!(portable.contains(&format!("Pixel:{pixel}")), "{portable}");
    }
    assert!(!portable.contains("Pixel:255,255,0"), "{portable}");
    let embedded_only = readback(&artifacts, &moved[1]);
    assert!(embedded_only.contains("Pixel:255,0,0"), "{embedded_only}");
    assert_eq!(embedded_only.matches("Pixel:").count(), 1);
    println!(
        "Linked images use the current resources when enabled. Disabled links have no external dependency or visible placeholder."
    );
}

#[test]
fn rtfd_t03_properties_markup_and_endnotes() {
    use RtfdEndnotePlacement::*;
    let (mut workspace, ids, types) = rich_fixture();
    let artifacts = Artifacts::new();
    for (index, id) in ids.into_iter().enumerate() {
        let item = workspace.project.get_mut(id).unwrap();
        let mut rich = RichText::default();
        let end = item.text.len();
        rich.add_annotation(
            &item.text,
            0..end,
            AnnotationKind::Footnote,
            format!("Note{index}"),
        )
        .unwrap();
        if index == 0 {
            let start = item.text.len();
            item.text.push_str("InlineFootnote");
            rich.add_annotation(
                &item.text,
                start..item.text.len(),
                AnnotationKind::InlineFootnote,
                "",
            )
            .unwrap();
            let start = item.text.len();
            item.text.push_str("InlineMarkup");
            rich.add_annotation(
                &item.text,
                start..item.text.len(),
                AnnotationKind::InlineAnnotation,
                "",
            )
            .unwrap();
            rich.add_annotation(&item.text, 0..end, AnnotationKind::Comment, "LinkedComment")
                .unwrap();
        }
        item.rich_text = Some(rich);
    }
    let settings = &mut workspace.compile_settings;
    settings.switch_output(CompileFormat::Rtfd);
    for (index, ty) in types.into_iter().enumerate() {
        settings.set_section_type_layout(
            ty,
            Some(if index == 0 {
                SectionLayout::Text
            } else {
                SectionLayout::TextOnNewPage
            }),
        );
    }
    settings.book_title = "Export Properties".into();
    settings.book_author = "Author Name".into();
    settings.rtfd_metadata.keywords = "First, Second".into();
    settings.rtfd_metadata.subjects = "Topic One, Topic Two".into();
    settings.rtfd_endnotes.single_spacing = true;
    settings.rtfd_endnotes.section_headings = true;
    settings.rtfd_endnotes.separator = true;
    settings.omit_footnotes = true;
    settings.omit_comments = true;
    settings.include_inline_annotations = false;
    let excluded = artifacts.file("excluded.rtfd");
    workspace.compile_to(&ids, &excluded).unwrap();
    let rtf = fs::read_to_string(excluded.join("TXT.rtf")).unwrap();
    for omitted in ["Note0", "InlineFootnote", "LinkedComment", "InlineMarkup"] {
        assert!(!rtf.contains(omitted), "{rtf}");
    }
    let settings = &mut workspace.compile_settings;
    settings.omit_footnotes = false;
    settings.omit_comments = false;
    settings.include_inline_annotations = true;
    settings.inline_annotation_markers = Some(["[".into(), "]".into()]);
    for (placement, before, after) in [
        (DocumentEnd, "CharlieBody", "Note0"),
        (BeforePageBreaks, "Note0", "BravoBody"),
        (BeforeLastPageBreak, "Note2", "CharlieBody"),
    ] {
        workspace.compile_settings.rtfd_endnotes.placement = placement;
        let path = artifacts.file(&format!("{placement:?}.rtfd"));
        workspace.compile_to(&ids, &path).unwrap();
        let rtf = fs::read_to_string(path.join("TXT.rtf")).unwrap();
        for expected in [
            "\\title Export Properties",
            "\\author Author Name",
            "\\keywords First, Second",
            "\\subject Topic One, Topic Two",
            "InlineFootnote",
            "LinkedComment",
            "[InlineMarkup]",
            "AlphaBinderTitle",
            "\\sl240\\slmult1",
            "\\u9472?",
        ] {
            assert!(rtf.contains(expected), "{expected} missing from {rtf}");
        }
        let text = readback(&artifacts, &path);
        assert!(
            text.find(before).unwrap() < text.find(after).unwrap(),
            "{text}"
        );
        assert!(text.contains("Title:Export Properties"), "{text}");
        assert!(text.contains("Author:Author Name"), "{text}");
        assert!(text.contains("Topic One, Topic Two"), "{text}");
        assert!(text.contains("First, Second"), "{text}");
        assert!(text.contains("[InlineMarkup]"), "{text}");
        assert!(text.contains("────────"), "{text}");
        println!("{placement:?} native readback\n{text}");
    }

    workspace
        .project
        .get_mut(ids[0])
        .unwrap()
        .text
        .push_str("\n<$--ENDNOTES--> MarkerTail");
    let path = artifacts.file("marker.rtfd");
    workspace.compile_to(&ids, &path).unwrap();
    let text = readback(&artifacts, &path);
    assert!(
        text.find("Note2").unwrap() < text.find("MarkerTail").unwrap(),
        "{text}"
    );
    assert!(
        text.find("MarkerTail").unwrap() < text.find("BravoBody").unwrap(),
        "{text}"
    );
}

#[test]
fn rtfd_t04_cancel_replace_failure_missing_source_and_retry() {
    let (mut workspace, ids, _) = rich_fixture();
    workspace
        .compile_settings
        .switch_output(CompileFormat::Rtfd);
    workspace.save_compile_settings();
    workspace.preferences.compile_open_rtfd = true;
    workspace.open_compile();
    assert!(workspace.compile_open_after_export);
    let artifacts = Artifacts::new();
    let path = artifacts.file("prior.rtfd");
    workspace.compile_to(&ids, &path).unwrap();
    fs::write(path.join("extra"), b"old extra").unwrap();
    let old = fs::read(path.join("TXT.rtf")).unwrap();
    workspace.project.get_mut(ids[0]).unwrap().text = "Replacement body".into();
    workspace.finish_compile_export(&ids, None, |_| panic!(), |_, _| panic!());
    assert_eq!(fs::read(path.join("TXT.rtf")).unwrap(), old);
    assert!(path.join("extra").exists());

    use std::os::unix::fs::PermissionsExt;
    let deny_write = fs::Permissions::from_mode(0o555);
    let restore_write = fs::metadata(&artifacts.0).unwrap().permissions();
    fs::set_permissions(&artifacts.0, deny_write).unwrap();
    workspace.finish_compile_export(&ids, Some(path.clone()), |_| panic!(), |_, _| panic!());
    fs::set_permissions(&artifacts.0, restore_write).unwrap();
    assert!(
        workspace
            .problem
            .as_deref()
            .unwrap()
            .contains(path.to_str().unwrap())
    );
    assert_eq!(fs::read(path.join("TXT.rtf")).unwrap(), old);
    assert!(path.join("extra").exists());
    assert!(readback(&artifacts, &path).contains("AlphaBody"));

    let source = artifacts.file("missing.png");
    let item = workspace.project.get_mut(ids[0]).unwrap();
    let mut rich = RichText::default();
    rich.insert_image(
        &mut item.text,
        0,
        "missing.png".into(),
        ImageSource::Linked(source.clone()),
    )
    .unwrap();
    item.rich_text = Some(rich);
    workspace.compile_settings.rtfd_embed_linked_images = true;
    let error = workspace.compile_to(&ids, &path).unwrap_err();
    assert!(error.to_string().contains("missing.png"));
    assert_eq!(fs::read(path.join("TXT.rtf")).unwrap(), old);
    assert!(path.join("extra").exists());

    fs::write(source, png([255, 0, 0])).unwrap();
    let opened = Cell::new(false);
    workspace.finish_compile_export(
        &ids,
        Some(artifacts.file("prior")),
        |confirmed| confirmed == path,
        |result, _| {
            assert_eq!(result, path);
            assert!(readback(&artifacts, result).contains("Replacement body"));
            opened.set(true);
            Ok(())
        },
    );
    assert!(opened.get());
    assert!(!path.join("extra").exists());
    let custom = artifacts.file("Draft.custom-extension");
    workspace.finish_compile_export(
        &ids,
        Some(custom.clone()),
        |_| panic!(),
        |result, _| {
            assert_eq!(result, custom);
            Ok(())
        },
    );
    assert!(custom.join("TXT.rtf").exists());
    assert!(fs::read_dir(&artifacts.0).unwrap().all(|path| {
        !path
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".scribbler-compile-")
    }));
}
