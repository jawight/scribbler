use super::*;

use base64::{Engine, engine::general_purpose::STANDARD};
use plist::{Dictionary, Value};
use scribbler::{
    interchange::HtmlImportMode, organization::ReferenceTarget, project::ResearchMediaKind,
};
use std::{fs, io::Cursor, path::Path};

const SOURCE: &str = "https://example.test/research/captured";
const FIXTURE: &str = r#"<html><head><title>Web page title</title></head>
<body><h1>Heading</h1><p><strong>Bold</strong> and <em>italic</em>
<a href="https://example.test/notes">linked phrase</a>.</p>
<ul><li>Bullet</li></ul><ol><li>Numbered</li></ol>
<img src="photo.png" alt="Image label">
<script>this should never appear</script><div hidden>hidden text</div></body></html>"#;

struct Files(PathBuf);

impl Files {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("scribbler-web-editable-{}", Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        Self(folder)
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn png() -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn archive(files: &Files, html: &str, embed_image: bool) -> PathBuf {
    let mut main = Dictionary::new();
    main.insert(
        "WebResourceData".into(),
        Value::Data(html.as_bytes().into()),
    );
    main.insert("WebResourceURL".into(), SOURCE.into());
    main.insert("WebResourceMIMEType".into(), "text/html".into());
    let mut root = Dictionary::new();
    root.insert("WebMainResource".into(), Value::Dictionary(main));
    if embed_image {
        let mut resource = Dictionary::new();
        resource.insert("WebResourceData".into(), Value::Data(png()));
        resource.insert("WebResourceMIMEType".into(), "image/png".into());
        resource.insert(
            "WebResourceURL".into(),
            "https://example.test/research/photo.png".into(),
        );
        root.insert(
            "WebSubresources".into(),
            Value::Array(vec![Value::Dictionary(resource)]),
        );
    }
    let mut bytes = Vec::new();
    Value::Dictionary(root)
        .to_writer_binary(&mut bytes)
        .unwrap();
    let file = if embed_image {
        "Embedded fixture.webarchive"
    } else {
        "Archive fixture.webarchive"
    };
    files.write(file, bytes)
}

fn in_research() -> (Workspace, Uuid) {
    let mut workspace = Workspace::blank();
    let research = workspace.project.items[1].id;
    workspace.open_in_pane(Some(research), false);
    (workspace, research)
}

fn import(workspace: &mut Workspace, path: &Path, research: Uuid) -> Uuid {
    workspace.open_in_pane(Some(research), false);
    workspace.import_paths(&[path.to_owned()]);
    assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
    let id = workspace.selected.unwrap();
    assert_eq!(
        workspace
            .project
            .get(research)
            .unwrap()
            .children
            .last()
            .unwrap()
            .id,
        id
    );
    id
}

fn assert_formatting(item: &Item) {
    let rich = item.rich_text.as_ref().unwrap();
    assert!(
        rich.spans()
            .iter()
            .any(|span| span.format.bold && &item.text[span.range.clone()] == "Heading")
    );
    assert!(
        rich.spans()
            .iter()
            .any(|span| span.format.bold && &item.text[span.range.clone()] == "Bold")
    );
    assert!(
        rich.spans()
            .iter()
            .any(|span| span.format.italic && &item.text[span.range.clone()] == "italic")
    );
    assert_eq!(rich.list_prefixes().len(), 2);
    assert_eq!(rich.links().len(), 1);
    assert_eq!(&item.text[rich.links()[0].range.clone()], "linked phrase");
    assert!(!item.text.contains("never appear"));
    assert!(!item.text.contains("hidden text"));
}

fn edit_and_reopen(workspace: &mut Workspace, id: Uuid, files: &Files) -> Project {
    workspace.open_in_pane(Some(id), false);
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| workspace.editor_content(ui, false));
    let body = Id::new(("body", id, false));
    ctx.memory_mut(|memory| memory.request_focus(body));
    let input = egui::RawInput {
        events: vec![egui::Event::Text("Edited phrase ".into())],
        ..Default::default()
    };
    let _ = ctx.run_ui(input, |ui| workspace.editor_content(ui, false));
    assert!(
        workspace
            .project
            .get(id)
            .unwrap()
            .text
            .contains("Edited phrase")
    );
    let path = files.0.join("Reopened.scribbler");
    workspace.project.write(&path).unwrap();
    let restored = Project::read(path).unwrap();
    assert!(restored.get(id).unwrap().text.contains("Edited phrase"));
    restored
}

fn click(
    ctx: &egui::Context,
    workspace: &mut Workspace,
    label: &str,
    draw: impl Fn(&mut Workspace, &mut egui::Ui),
) {
    let mut frame = |events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| draw(workspace, ui),
        )
    };
    let _ = frame(Vec::new());
    let position = frame(Vec::new())
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing {label}"));
    let _ = frame(vec![egui::Event::PointerMoved(position)]);
    for pressed in [true, false] {
        let _ = frame(vec![egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
}

#[test]
fn web_editable_import_a01_local_html_modes_and_editability() {
    let files = Files::new();
    files.write("photo.png", png());
    let html = files.write("Local HTML.html", FIXTURE);
    let htm = files.write("Local HTM.HTM", FIXTURE);
    let (mut workspace, research) = in_research();
    for path in [&html, &htm] {
        workspace.preferences.web_import.html = HtmlImportMode::WebArchives;
        let id = import(&mut workspace, path, research);
        let item = workspace.project.get(id).unwrap();
        assert_eq!(item.title, path.file_stem().unwrap().to_str().unwrap());
        assert_eq!(
            item.replaceable_media_kind(),
            Some(ResearchMediaKind::WebArchive)
        );
        let archive = scribbler::web_archive::Archive::parse(
            &STANDARD.decode(&item.attachments[0].data_base64).unwrap(),
        )
        .unwrap();
        let relative = archive
            .main
            .url
            .as_ref()
            .unwrap()
            .join("photo.png")
            .unwrap();
        assert!(archive.resource(&relative).is_none());

        workspace.preferences.web_import.html = HtmlImportMode::Text;
        let id = import(&mut workspace, path, research);
        let item = workspace.project.get(id).unwrap();
        assert_eq!(item.title, path.file_stem().unwrap().to_str().unwrap());
        assert_formatting(item);
        assert!(item.attachments.is_empty());
        assert!(item.text.contains("Image label"));
        assert!(item.rich_text.as_ref().unwrap().images().is_empty());
        edit_and_reopen(&mut workspace, id, &files);
    }
}

#[test]
fn web_editable_import_a02_independent_preferences_and_equivalent_sources() {
    let files = Files::new();
    let matching = FIXTURE.replace("photo.png", "missing.png");
    let html = files.write("Matching page.html", &matching);
    let capture = archive(&files, &matching, false);
    let embedded = archive(&files, FIXTURE, true);
    let (mut workspace, research) = in_research();
    let archived = import(&mut workspace, &embedded, research);
    assert_eq!(
        workspace
            .project
            .get(archived)
            .unwrap()
            .replaceable_media_kind(),
        Some(ResearchMediaKind::WebArchive)
    );

    workspace.preferences.web_import.convert_archives_to_text = true;
    let embedded_id = import(&mut workspace, &embedded, research);
    let embedded_item = workspace.project.get(embedded_id).unwrap();
    assert_formatting(embedded_item);
    assert_eq!(
        embedded_item.rich_text.as_ref().unwrap().images()[0]
            .read_bytes()
            .unwrap(),
        png()
    );

    let imported_archive = import(&mut workspace, &capture, research);
    let overlapping = import(&mut workspace, &html, research);
    assert_eq!(
        workspace
            .project
            .get(overlapping)
            .unwrap()
            .replaceable_media_kind(),
        Some(ResearchMediaKind::WebArchive)
    );

    workspace.preferences.web_import.html = HtmlImportMode::Text;
    let direct = import(&mut workspace, &html, research);
    let direct = workspace.project.get(direct).unwrap();
    assert_formatting(direct);
    let imported_archive = workspace.project.get(imported_archive).unwrap();
    assert_eq!(direct.text, imported_archive.text);
    assert_eq!(direct.rich_text, imported_archive.rich_text);

    workspace.preferences.web_import.plain_text_extensions = ".HTML, .log".into();
    let preferences = serde_json::to_string(&workspace.preferences).unwrap();
    let restored: scribbler::preferences::Preferences = serde_json::from_str(&preferences).unwrap();
    assert_eq!(restored.web_import, workspace.preferences.web_import);
    let literal = import(&mut workspace, &html, research);
    assert_eq!(workspace.project.get(literal).unwrap().text, matching);
    assert!(workspace.project.get(literal).unwrap().rich_text.is_none());
}

#[test]
fn web_editable_import_a03_convert_an_existing_managed_archive() {
    let files = Files::new();
    let path = archive(&files, FIXTURE, false);
    let (mut workspace, research) = in_research();
    let id = import(&mut workspace, &path, research);
    let item = workspace.project.get_mut(id).unwrap();
    item.title = "Custom title".into();
    item.synopsis = Some("Custom synopsis".into());
    item.notes = Some("Custom note".into());
    item.label = Some("Custom label".into());
    let original = item.clone();
    let linker = workspace.project.items[0].children[0].id;
    let source = workspace.project.get_mut(linker).unwrap();
    source.text = "Incoming link".into();
    assert!(
        source
            .rich_text
            .get_or_insert_with(Default::default)
            .set_link(
                &source.text,
                0..source.text.len(),
                ReferenceTarget::Item(id)
            )
    );

    let ctx = egui::Context::default();
    let editor = |workspace: &mut Workspace, ui: &mut egui::Ui| workspace.editor_content(ui, false);
    let dialog =
        |workspace: &mut Workspace, ui: &mut egui::Ui| workspace.web_conversion_dialog(ui.ctx());
    click(&ctx, &mut workspace, "Web and PDF Files to Text…", editor);
    assert_eq!(workspace.confirm_web_conversion, Some(id));
    let _ = ctx.run_ui(Default::default(), |ui| dialog(&mut workspace, ui));
    let escape = egui::RawInput {
        events: vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        ..Default::default()
    };
    let _ = ctx.run_ui(escape, |ui| workspace.web_conversion_dialog(ui.ctx()));
    assert_eq!(workspace.confirm_web_conversion, None);
    assert_eq!(workspace.project.get(id), Some(&original));

    click(&ctx, &mut workspace, "Web and PDF Files to Text…", editor);
    click(&ctx, &mut workspace, "Convert", dialog);
    assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
    let item = workspace.project.get(id).unwrap();
    assert_formatting(item);
    assert!(item.attachments.is_empty());
    assert_eq!(workspace.project.get(research).unwrap().children[0].id, id);

    workspace.preferences.web_import.convert_archives_to_text = true;
    let direct = import(&mut workspace, &path, research);
    let direct = workspace.project.get(direct).unwrap();
    let converted = workspace.project.get(id).unwrap();
    assert_eq!(direct.text, converted.text);
    assert_eq!(direct.rich_text, converted.rich_text);

    let saved = edit_and_reopen(&mut workspace, id, &files);
    let converted = saved.get(id).unwrap();
    assert_eq!(converted.title, original.title);
    assert_eq!(converted.synopsis, original.synopsis);
    assert_eq!(converted.notes, original.notes);
    assert_eq!(converted.label, original.label);
    let target = &saved
        .get(linker)
        .unwrap()
        .rich_text
        .as_ref()
        .unwrap()
        .links()[0]
        .target;
    assert_eq!(target, &ReferenceTarget::Item(converted.id));
    workspace.project = saved.clone();
    workspace.open_in_pane(Some(linker), false);
    assert!(workspace.open_editor_link(&ctx, target.clone(), false));
    assert_eq!(workspace.selected, Some(id));
    assert_eq!(
        saved
            .organization_state
            .unwrap()
            .bookmarks_for(Some(id))
            .next()
            .unwrap()
            .target,
        ReferenceTarget::External(SOURCE.into())
    );
}

#[test]
fn web_editable_import_a04_missing_resources_malformed_input_and_destinations() {
    let files = Files::new();
    let html = files.write("Missing resource.html", FIXTURE);
    let empty = files.write("Empty body.htm", "<html><body></body></html>");
    let corrupt = files.write("Corrupt.webarchive", b"invalid archive");
    let (mut workspace, research) = in_research();

    let archived = import(&mut workspace, &html, research);
    assert_eq!(
        workspace
            .project
            .get(archived)
            .unwrap()
            .replaceable_media_kind(),
        Some(ResearchMediaKind::WebArchive)
    );
    let corrupt_id = import(&mut workspace, &corrupt, research);
    workspace.project.get_mut(corrupt_id).unwrap().synopsis = Some("Keep this".into());
    let corrupt_item = workspace.project.get(corrupt_id).unwrap().clone();
    workspace.finish_web_conversion(corrupt_id);
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .starts_with("Could not convert")
    );
    workspace.preferences.web_import.convert_archives_to_text = true;
    workspace.open_in_pane(Some(research), false);
    workspace.import_paths(&[corrupt]);
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .starts_with("Could not import")
    );
    workspace.preferences.web_import.convert_archives_to_text = false;
    let empty_archive = import(&mut workspace, &empty, research);
    let original = workspace.project.get(empty_archive).unwrap().clone();
    workspace.finish_web_conversion(empty_archive);
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .contains("no editable content")
    );
    assert_eq!(workspace.project.get(empty_archive), Some(&original));

    workspace.preferences.web_import.html = HtmlImportMode::Text;
    let missing_resource = import(&mut workspace, &html, research);
    assert!(
        workspace
            .project
            .get(missing_resource)
            .unwrap()
            .text
            .contains("Image label")
    );
    workspace.open_in_pane(Some(research), false);
    workspace.import_paths(&[empty]);
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .contains("no editable content")
    );

    let draft = workspace.project.items[0].id;
    import(&mut workspace, &html, draft);
    workspace.preferences.web_import.html = HtmlImportMode::WebArchives;
    workspace.open_in_pane(Some(draft), false);
    workspace.import_paths(&[html]);
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .contains("cannot be imported into Draft")
    );

    let destination = files.0.join("Failures.scribbler");
    workspace.project.write(&destination).unwrap();
    let saved = Project::read(destination).unwrap();
    assert_eq!(saved.get(empty_archive), Some(&original));
    assert_eq!(saved.get(corrupt_id), Some(&corrupt_item));
    assert_eq!(saved.get(research).unwrap().children.len(), 4);
}
