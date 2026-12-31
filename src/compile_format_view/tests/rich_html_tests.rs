use crate::{Workspace, compile_destinations};
use scribbler::{
    compile::{CompileFormat, CompilePreset, SectionLayout, WebPageCss, WebPageDocumentType},
    organization::ReferenceTarget,
    project::{Item, Kind},
    rich_text::{
        AnnotationKind, CharacterFormat, FormatChange, ImageSource, ListKind, ListPrefix,
        NamedStyle, RichText, StyleKind,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-web-page-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workspace() -> (Workspace, Uuid) {
    let mut workspace = Workspace::blank();
    let first = workspace.selected.unwrap();
    workspace
        .compile_settings
        .switch_output(CompileFormat::WebPage);
    (workspace, first)
}

fn append(workspace: &mut Workspace, after: Uuid, title: &str, body: &str) -> Uuid {
    let mut item = Item::new(title, Kind::Text);
    item.text = body.into();
    item.synopsis = Some(format!("Synopsis for {title}"));
    workspace.project.add_relative(item, Some(after)).unwrap()
}

fn publish(workspace: &Workspace, ids: &[Uuid], output: &Path) -> String {
    workspace.compile_to(ids, output).unwrap();
    fs::read_to_string(output).unwrap()
}

fn xml_without_doctype(html: &str) -> roxmltree::Document<'_> {
    roxmltree::Document::parse(html.split_once('\n').unwrap().1).unwrap()
}

#[test]
fn rhtml_t01_scope_formats_and_text_only_output() {
    let directory = TempDirectory::new();
    let (mut workspace, first) = workspace();
    let first_item = workspace.project.get_mut(first).unwrap();
    first_item.title = "First title".into();
    first_item.synopsis = Some("Unused first synopsis".into());
    first_item.text = "First body café <tag> & 茶".into();
    let second = append(&mut workspace, first, "Second title", "Second body");
    let third = append(&mut workspace, second, "Excluded title", "Excluded body");
    workspace.project.get_mut(third).unwrap().included = false;
    workspace.open_compile();
    workspace
        .compile_settings
        .switch_output(CompileFormat::WebPage);
    assert_eq!(
        workspace.compile_selection.as_deref(),
        Some([first, second].as_slice())
    );
    let options = compile_destinations(true).collect::<Vec<_>>();
    assert!(options.contains(&CompileFormat::MultiMarkdownWebPage));
    assert!(options.contains(&CompileFormat::WebPage));
    assert_eq!(workspace.compile_settings.preset(), CompilePreset::Default);
    assert_eq!(
        CompileFormat::WebPage.presets(),
        [
            CompilePreset::Default,
            CompilePreset::EnumeratedOutline,
            CompilePreset::FullIndentedOutline,
            CompilePreset::ManuscriptCourier,
            CompilePreset::ManuscriptTimes,
            CompilePreset::Modern,
            CompilePreset::OutlineDocument,
            CompilePreset::ProofCopy,
            CompilePreset::ScriptOrScreenplay,
        ]
    );
    workspace
        .compile_settings
        .set_item_layout(first, Some(SectionLayout::TitleAndText));
    workspace
        .compile_settings
        .set_item_layout(second, Some(SectionLayout::Text));
    workspace.finish_compile_export(
        &[first, second],
        Some(directory.0.join("Manuscript")),
        |_| panic!("new file should require no replacement"),
        |_, _| panic!("open after compile is disabled"),
    );
    assert!(workspace.problem.is_none());
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    let html = fs::read_to_string(directory.0.join("Manuscript.html")).unwrap();
    let as_xml = html.replace("charset=UTF-8\">", "charset=UTF-8\" />");
    let doc = xml_without_doctype(&as_xml);
    assert!(
        doc.descendants()
            .any(|node| node.text() == Some("First body café <tag> & 茶"))
    );
    assert!(html.contains("<h1>First title</h1>"));
    assert!(html.contains("First body café &lt;tag&gt; &amp; 茶"));
    assert!(html.find("First body").unwrap() < html.find("Second body").unwrap());
    for omitted in [
        "Second title",
        "Excluded title",
        "Excluded body",
        "synopsis",
        "Synopsis",
    ] {
        assert!(!html.contains(omitted), "{omitted}");
    }
}

#[test]
fn rhtml_t02_document_framing_metadata_and_styling() {
    let directory = TempDirectory::new();
    let (mut workspace, first) = workspace();
    let item = workspace.project.get_mut(first).unwrap();
    item.text = "Bold\t <markup> & café".into();
    let mut rich = RichText::default();
    rich.apply(&item.text, 0..4, FormatChange::Bold(true));
    item.rich_text = Some(rich);
    use WebPageDocumentType::*;
    assert_eq!(
        workspace.compile_settings.web_page.document_type,
        HtmlStrict
    );
    assert_eq!(
        workspace.compile_settings.web_page.css,
        WebPageCss::Embedded
    );
    assert!(!workspace.compile_settings.web_page.preserve_whitespace);
    workspace.compile_settings.book_title = "L'été <&>".into();
    workspace.compile_settings.book_author = "Zoë & Ari".into();
    workspace.compile_settings.web_page.keywords = r#"sea, 船 & tide , "foam""#.into();
    workspace.compile_settings.web_page.subjects = "travel, 海".into();
    let path = directory.0.join("framing.html");
    for (kind, identifier, namespace, ending) in [
        (HtmlStrict, "DTD HTML 4.01//EN", "", "\">"),
        (
            HtmlTransitional,
            "DTD HTML 4.01 Transitional//EN",
            "",
            "\">",
        ),
        (XhtmlStrict, "DTD XHTML 1.0 Strict//EN", "xmlns=", "\" />"),
        (
            XhtmlTransitional,
            "DTD XHTML 1.0 Transitional//EN",
            "xmlns=",
            "\" />",
        ),
    ] {
        workspace.compile_settings.web_page.document_type = kind;
        let html = publish(&workspace, &[first], &path);
        assert!(html.lines().next().unwrap().contains(identifier));
        assert_eq!(
            html.lines().nth(1).unwrap().contains("xmlns="),
            !namespace.is_empty()
        );
        assert!(
            html.lines()
                .any(|line| line.ends_with(&format!("charset=UTF-8{ending}")))
        );
        if !namespace.is_empty() {
            let doc = xml_without_doctype(&html);
            for (tag, attribute, expected) in [
                ("title", "", "L'été <&>"),
                ("meta", "author", "Zoë & Ari"),
                ("meta", "keywords", "sea, 船 & tide, \"foam\""),
                ("meta", "subject", "travel, 海"),
            ] {
                let node = doc
                    .descendants()
                    .find(|node| {
                        node.tag_name().name() == tag
                            && (attribute.is_empty() || node.attribute("name") == Some(attribute))
                    })
                    .unwrap();
                assert_eq!(
                    node.attribute("content").or_else(|| node.text()),
                    Some(expected)
                );
                assert!(
                    node.ancestors()
                        .any(|node| node.tag_name().name() == "head")
                );
            }
        }
    }
    workspace.compile_settings.web_page.document_type = HtmlStrict;
    for css in WebPageCss::ALL {
        workspace.compile_settings.web_page.css = css;
        let off = publish(&workspace, &[first], &path);
        assert!(!off.contains("white-space:pre-wrap;"));
        workspace.compile_settings.web_page.preserve_whitespace = true;
        let on = publish(&workspace, &[first], &path);
        assert!(on.contains('<') && on.contains('\t'));
        assert!(on.contains("<strong>Bold</strong>"));
        assert_eq!(
            on.contains("<style type=\"text/css\">"),
            css == WebPageCss::Embedded
        );
        assert_eq!(on.contains(" style=\""), css == WebPageCss::Inline);
        if css == WebPageCss::None {
            assert!(on.contains("<pre><strong>Bold</strong>\t"));
        } else {
            assert!(on.contains("white-space:pre-wrap;"));
        }
        workspace.compile_settings.web_page.preserve_whitespace = false;
    }
    workspace.compile_settings.book_title.clear();
    workspace.compile_settings.book_author.clear();
    workspace.compile_settings.web_page.keywords.clear();
    workspace.compile_settings.web_page.subjects.clear();
    let html = publish(&workspace, &[first], &path);
    assert!(html.contains(&format!(
        "<title>{}</title>",
        workspace.compile_title_fallback()
    )));
    for field in ["author", "keywords", "subject"] {
        assert!(!html.contains(&format!("name=\"{field}\"")));
    }
}

#[test]
fn rhtml_t03_links_notes_and_semantics() {
    let directory = TempDirectory::new();
    let (mut workspace, first) = workspace();
    let second = append(&mut workspace, first, "Duplicate label", "Target content");
    let omitted = append(
        &mut workspace,
        second,
        "Duplicate label",
        "Excluded content",
    );
    let style = NamedStyle {
        id: Uuid::new_v4(),
        name: "Heading 2".into(),
        kind: StyleKind::Paragraph,
        format: CharacterFormat::default(),
        font: None,
        paragraph: None,
        next_style: None,
        include_font_family: true,
        include_font_size: true,
    };
    workspace.project.formatting.styles.push(style.clone());
    let item = workspace.project.get_mut(first).unwrap();
    item.text = "Heading\nIncluded Excluded External Note\n• Parent\n    • Nested".into();
    let mut rich = RichText::default();
    rich.apply(
        &item.text,
        0..7,
        FormatChange::Set(CharacterFormat {
            named_style: Some(style.id),
            ..CharacterFormat::default()
        }),
    );
    for (label, target) in [
        ("Included", ReferenceTarget::Item(second)),
        ("Excluded", ReferenceTarget::Item(omitted)),
        (
            "External",
            ReferenceTarget::External("https://example.test/?a=1&b=2".into()),
        ),
    ] {
        let start = item.text.find(label).unwrap();
        assert!(rich.set_link(&item.text, start..start + label.len(), target));
    }
    for (label, depth) in [("• Parent", 0), ("    • Nested", 1)] {
        let start = item.text.find(label).unwrap();
        let end = start + label.rfind(' ').unwrap() + 1;
        assert!(rich.set_list_prefix(
            &item.text,
            ListPrefix {
                range: start..end,
                depth,
                kind: ListKind::Bullet,
                list: None,
            }
        ));
    }
    let note = item.text.find("Note").unwrap();
    rich.add_annotation(
        &item.text,
        note..note + 4,
        AnnotationKind::Footnote,
        "Gathered footnote",
    )
    .unwrap();
    rich.add_annotation(&item.text, 0..7, AnnotationKind::Comment, "Linked comment")
        .unwrap();
    let id = rich
        .insert_table_at(&item.text, item.text.len(), 2, 2)
        .unwrap();
    rich.table_mut(id).unwrap().set_cell(0, 0, "Column <&>");
    item.rich_text = Some(rich);
    workspace.compile_settings.web_page.document_type = WebPageDocumentType::XhtmlStrict;
    let path = directory.0.join("links.html");
    let off = publish(&workspace, &[first, second], &path);
    assert!(!off.contains("href=\"#item-"));
    workspace.compile_settings.web_page.convert_document_links = true;
    for layouts in [
        [SectionLayout::TitleAndText, SectionLayout::TitleAndText],
        [SectionLayout::Text, SectionLayout::Text],
    ] {
        workspace
            .compile_settings
            .set_item_layout(first, Some(layouts[0]));
        workspace
            .compile_settings
            .set_item_layout(second, Some(layouts[1]));
        let on = publish(&workspace, &[first, second], &path);
        let doc = xml_without_doctype(&on);
        let included = doc
            .descendants()
            .find(|node| node.tag_name().name() == "a" && node.text() == Some("Included"))
            .unwrap();
        let target = included
            .attribute("href")
            .unwrap()
            .strip_prefix('#')
            .unwrap();
        assert_eq!(target, format!("item-{}", second.simple()));
        assert!(doc.descendants().any(|node| {
            node.attribute("id") == Some(target)
                && node
                    .descendants()
                    .any(|child| child.text() == Some("Target content"))
        }));
        assert!(!on.contains(&format!("#item-{}", omitted.simple())));
        assert!(on.contains("href=\"https://example.test/?a=1&amp;b=2\""));
        for text in ["Gathered footnote", "Linked comment"] {
            let note = doc
                .descendants()
                .find(|node| {
                    node.tag_name().name() == "li"
                        && node.text().is_some_and(|value| value.starts_with(text))
                })
                .unwrap();
            let id = note.attribute("id").unwrap();
            let back = note
                .children()
                .find(|child| child.tag_name().name() == "a")
                .unwrap();
            let reference = doc
                .descendants()
                .find(|node| {
                    node.attribute("id")
                        == back.attribute("href").and_then(|url| url.strip_prefix('#'))
                })
                .unwrap();
            assert_eq!(reference.attribute("href"), Some(format!("#{id}").as_str()));
        }
        assert!(
            doc.descendants()
                .any(|node| node.tag_name().name() == "h2" && node.text() == Some("Heading"))
        );
        assert!(doc.descendants().any(|node| {
            node.tag_name().name() == "ul"
                && node
                    .parent()
                    .is_some_and(|parent| parent.tag_name().name() == "li")
        }));
        assert!(
            doc.descendants()
                .any(|node| node.tag_name().name() == "th" && node.text() == Some("Column <&>"))
        );
    }
}

fn png(path: &Path, width: u32, color: u8) {
    image::RgbImage::from_pixel(width, 8, image::Rgb([color, 10, 15]))
        .save(path)
        .unwrap();
}

fn image_body(workspace: &mut Workspace, item: Uuid, images: &[&Path]) -> Vec<Uuid> {
    let item = workspace.project.get_mut(item).unwrap();
    item.text = "Image sample".into();
    let mut rich = RichText::default();
    let ids = images
        .iter()
        .map(|path| {
            let end = item.text.len();
            rich.insert_image(
                &mut item.text,
                end,
                path.file_name().unwrap().to_string_lossy().into_owned(),
                ImageSource::Linked(path.to_path_buf()),
            )
            .unwrap()
        })
        .collect();
    item.rich_text = Some(rich);
    ids
}

#[test]
fn rhtml_t04_image_portability_widths_and_overwrite() {
    let directory = TempDirectory::new();
    let small = directory.0.join("Small.png");
    let big = directory.0.join("Big.png");
    png(&small, 100, 200);
    png(&big, 300, 200);
    let (mut workspace, first) = workspace();
    image_body(&mut workspace, first, &[&small, &big]);
    for &preset in CompileFormat::WebPage.presets().iter().skip(1) {
        workspace.compile_settings.set_preset(preset);
        assert_eq!(workspace.compile_settings.web_page_widths(), (600, 600));
    }
    workspace
        .compile_settings
        .set_preset(CompilePreset::Default);
    assert_eq!(workspace.compile_settings.web_page_widths(), (0, 0));
    workspace.compile_settings.web_page.column_width = Some(480);
    workspace.compile_settings.web_page.image_threshold = Some(100);
    workspace.compile_settings.web_page.css = WebPageCss::Inline;
    workspace.compile_settings.web_page.document_type = WebPageDocumentType::XhtmlStrict;
    let destination = directory.0.join("Export.html");
    let page = workspace.prepare_web_page(&[first]).unwrap();
    let html_path = page.publish(&destination, None).unwrap();
    let export = html_path.parent().unwrap();
    assert_eq!(export, directory.0.join("Export"));
    assert!(!destination.exists());
    let html = fs::read_to_string(&html_path).unwrap();
    assert!(html.contains("max-width:480px;margin:0 auto;"));
    assert!(!html.contains('\u{fffc}'));
    let doc = xml_without_doctype(&html);
    let images = doc
        .descendants()
        .filter(|node| node.tag_name().name() == "img")
        .collect::<Vec<_>>();
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].attribute("width"), Some("100"));
    assert_eq!(images[0].attribute("style"), None);
    assert_eq!(images[1].attribute("width"), Some("300"));
    assert_eq!(
        images[1].attribute("style"),
        Some("width:100%;height:auto;")
    );
    let sidecars = images
        .iter()
        .map(|node| node.attribute("src").unwrap())
        .collect::<Vec<_>>();
    let moved = directory.0.join("Moved");
    fs::create_dir(&moved).unwrap();
    for entry in fs::read_dir(export).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), moved.join(entry.file_name())).unwrap();
    }
    assert_eq!(fs::read_to_string(moved.join("Export.html")).unwrap(), html);
    for sidecar in &sidecars {
        assert_eq!(Path::new(sidecar).components().count(), 1);
        assert!(image::open(moved.join(sidecar)).is_ok());
    }
    fs::write(export.join("keep.txt"), "sentinel").unwrap();
    fs::write(moved.join("discard.txt"), "sentinel").unwrap();
    assert!(page.publish(&destination, None).is_err());
    workspace
        .project
        .get_mut(first)
        .unwrap()
        .text
        .replace_range(0..5, "Proof");
    // Keep the image anchors stable across the same-length edit.
    png(&big, 300, 30);
    let updated = workspace.prepare_web_page(&[first]).unwrap();
    updated.publish(&destination, Some(true)).unwrap();
    assert_eq!(
        fs::read_to_string(export.join("keep.txt")).unwrap(),
        "sentinel"
    );
    assert!(
        fs::read_to_string(&html_path)
            .unwrap()
            .contains("Proof sample")
    );
    assert_eq!(
        fs::read(export.join(sidecars[1])).unwrap(),
        fs::read(&big).unwrap()
    );
    updated
        .publish(&directory.0.join("Moved.html"), Some(false))
        .unwrap();
    assert!(!moved.join("discard.txt").exists());
    assert_eq!(fs::read_dir(&moved).unwrap().count(), 3);
    assert!(moved.join("Moved.html").is_file());

    for (css, style) in [(WebPageCss::Embedded, true), (WebPageCss::None, false)] {
        workspace.compile_settings.web_page.css = css;
        let dest = directory.0.join(format!("{}.html", css.name()));
        let page = workspace.prepare_web_page(&[first]).unwrap();
        let result = page.publish(&dest, None).unwrap();
        let html = fs::read_to_string(result).unwrap();
        assert_eq!(html.contains("max-width:480px"), style);
        assert_eq!(html.contains("width:100%"), style);
    }
}

#[test]
fn rhtml_t05_cancel_failures_and_retry() {
    let directory = TempDirectory::new();
    let (mut workspace, first) = workspace();
    workspace.project.get_mut(first).unwrap().text = "Retry content".into();
    workspace.finish_compile_export(
        &[first],
        None,
        |_| panic!("cancel cannot request replacement"),
        |_, _| panic!("cancel cannot open an output"),
    );
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 0);

    let blocked = directory.0.join("Not a directory");
    fs::write(&blocked, "blocked").unwrap();
    workspace.finish_compile_export(
        &[first],
        Some(blocked.join("Retry.html")),
        |_| panic!("destination cannot exist inside a file"),
        |_, _| panic!("failed export cannot be opened"),
    );
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .contains("Could not export the document")
    );
    assert_eq!(fs::read_to_string(&blocked).unwrap(), "blocked");
    let retry = directory.0.join("Retry.html");
    assert!(publish(&workspace, &[first], &retry).contains("Retry content"));
    assert!(
        workspace
            .compile_to(&[], &directory.0.join("Empty.html"))
            .is_err()
    );
    assert!(!directory.0.join("Empty.html").exists());

    let resource = directory.0.join("Image.png");
    png(&resource, 120, 200);
    let image_id = image_body(&mut workspace, first, &[&resource])[0];
    let output = directory.0.join("Existing.html");
    let export = directory.0.join("Existing");
    fs::create_dir(&export).unwrap();
    let collision = export.join(format!("image-{}.png", image_id.simple()));
    fs::create_dir(&collision).unwrap();
    fs::write(collision.join("sentinel"), "keep image directory").unwrap();
    let old = export.join("Existing.html");
    fs::write(&old, "keep prior HTML").unwrap();
    let page = workspace.prepare_web_page(&[first]).unwrap();
    let failure = page.publish(&output, Some(true)).unwrap_err();
    assert_eq!(failure.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&old).unwrap(), "keep prior HTML");
    assert_eq!(
        fs::read_to_string(collision.join("sentinel")).unwrap(),
        "keep image directory"
    );
    assert_eq!(fs::read_dir(&export).unwrap().count(), 2);
    let retry_with_image = directory.0.join("Retry with image.html");
    assert!(page.publish(&retry_with_image, None).unwrap().is_file());

    fs::remove_file(&resource).unwrap();
    let error = workspace.prepare_web_page(&[first]).err().unwrap();
    assert!(
        error
            .to_string()
            .contains("Could not include image Image.png")
    );
    assert_eq!(fs::read_to_string(old).unwrap(), "keep prior HTML");
}
