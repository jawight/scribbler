use std::fs;

use super::*;
use plist::{Dictionary, Value};
use scribbler::organization::ReferenceTarget;

const ORIGINAL: &str = "https://offline.invalid/research/index.html";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-web-archive-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn archive(&self, name: &str, title: &str) -> PathBuf {
        let path = self.file(name);
        let mut image = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(6, 3)
            .write_to(&mut image, image::ImageFormat::Png)
            .unwrap();
        let html = format!("<h1>{title}</h1><img alt='Captured' src='../captured.png'>");
        fs::write(
            &path,
            archive(
                &html,
                vec![resource(
                    "https://offline.invalid/captured.png",
                    "image/png",
                    image.into_inner(),
                )],
            ),
        )
        .unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn resource(url: &str, mime: &str, bytes: Vec<u8>) -> Value {
    Value::Dictionary(Dictionary::from_iter([
        ("WebResourceURL", Value::String(url.into())),
        ("WebResourceMIMEType", Value::String(mime.into())),
        ("WebResourceData", Value::Data(bytes)),
    ]))
}

fn archive(html: &str, resources: Vec<Value>) -> Vec<u8> {
    let plist = Value::Dictionary(Dictionary::from_iter([
        (
            "WebMainResource",
            resource(ORIGINAL, "text/html", html.as_bytes().to_vec()),
        ),
        ("WebSubresources", Value::Array(resources)),
    ]));
    let mut bytes = Vec::new();
    if html.contains("Local resource") {
        plist.to_writer_xml(&mut bytes).unwrap();
    } else {
        plist.to_writer_binary(&mut bytes).unwrap();
    }
    bytes
}

fn import(workspace: &mut Workspace, path: &std::path::Path) -> Uuid {
    let research = workspace.project.items[1].id;
    workspace.selected = Some(research);
    workspace.import_paths(&[path.to_owned()]);
    let id = workspace.selected.unwrap();
    assert_ne!(research, id);
    assert!(
        workspace
            .project
            .get(research)
            .unwrap()
            .children
            .iter()
            .any(|item| item.id == id)
    );
    id
}

fn frame(
    ctx: &egui::Context,
    workspace: &mut Workspace,
    id: Uuid,
    modifiers: Modifiers,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            modifiers,
            events,
            ..Default::default()
        },
        |ui| {
            media_view::web_archive_link_preference(
                ctx,
                workspace.preferences.web_archive_links_open_in_browser,
            );
            editor_zoom::workspace(ui, workspace.project.id, 100);
            let pane = editor_zoom::pane(ui, false, false);
            editor_zoom::shortcuts(ui, pane);
            assert!(
                workspace
                    .media_viewer
                    .draw(ui, workspace.project.get(id).unwrap(), false)
            );
        },
    )
}

fn draw(ctx: &egui::Context, workspace: &mut Workspace, id: Uuid) -> egui::FullOutput {
    frame(ctx, workspace, id, Modifiers::NONE, Vec::new())
}

fn label(output: &egui::FullOutput, caption: &str) -> Option<egui::Rect> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text().trim() == caption => {
            Some(text.visual_bounding_rect())
        }
        _ => None,
    })
}

fn click(
    ctx: &egui::Context,
    workspace: &mut Workspace,
    id: Uuid,
    caption: &str,
    modifiers: Modifiers,
) -> egui::FullOutput {
    let output = draw(ctx, workspace, id);
    let pos = label(&output, caption)
        .unwrap_or_else(|| panic!("missing {caption}"))
        .center();
    let _ = frame(
        ctx,
        workspace,
        id,
        modifiers,
        vec![egui::Event::PointerMoved(pos)],
    );
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    let _ = frame(ctx, workspace, id, modifiers, vec![button(true)]);
    frame(ctx, workspace, id, modifiers, vec![button(false)])
}

fn opened(output: &egui::FullOutput) -> Option<&str> {
    output
        .platform_output
        .commands
        .iter()
        .find_map(|command| match command {
            egui::OutputCommand::OpenUrl(action) => Some(action.url.as_str()),
            _ => None,
        })
}

#[test]
fn web_archive_research_a01_managed_copy_offline_zoom_and_url_copy() {
    let files = Fixture::new();
    let source = files.archive("first.webarchive", "Captured field notes");
    let mut workspace = Workspace::blank();
    let id = import(&mut workspace, &source);
    let item = workspace.project.get(id).unwrap();
    assert!(item.external_media.is_none());
    assert!(item.text.is_empty());
    assert_eq!(item.attachments.len(), 1);

    let ctx = egui::Context::default();
    let output = draw(&ctx, &mut workspace, id);
    let before = label(&output, "Captured field notes").unwrap();
    assert!(
        output
            .textures_delta
            .set
            .iter()
            .any(|(_, texture)| texture.image.size() == [6, 3])
    );
    assert!(opened(&output).is_none());

    let zoom = frame(
        &ctx,
        &mut workspace,
        id,
        Modifiers::COMMAND | Modifiers::SHIFT,
        vec![egui::Event::Key {
            key: egui::Key::Period,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND | Modifiers::SHIFT,
        }],
    );
    assert!(label(&zoom, "Captured field notes").unwrap().height() > before.height());
    let copy = click(
        &ctx,
        &mut workspace,
        id,
        "Copy Original URL",
        Modifiers::NONE,
    );
    assert!(
        copy.platform_output.commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(url) if url == ORIGINAL),
        )
    );

    let project_file = files.file("Project.scribbler");
    workspace.project.write(&project_file).unwrap();
    fs::rename(source, files.file("moved.webarchive")).unwrap();
    let mut reopened = Workspace::blank();
    reopened.project = Project::read(project_file).unwrap();
    let output = draw(&egui::Context::default(), &mut reopened, id);
    assert!(label(&output, "Captured field notes").is_some());
    assert!(
        output
            .textures_delta
            .set
            .iter()
            .any(|(_, texture)| texture.image.size() == [6, 3])
    );
    assert!(opened(&output).is_none());
}

#[test]
fn web_archive_research_a02_linked_refresh_missing_source_and_relink() {
    let files = Fixture::new();
    let source = files.archive("first.webarchive", "Initial captured view");
    let replacement = files.archive("second.webarchive", "Updated captured view");
    let mut workspace = Workspace::blank();
    workspace.finish_link_research_file(source.clone());
    let id = workspace.selected.unwrap();
    let item = workspace.project.get_mut(id).unwrap();
    item.synopsis = Some("Archive synopsis".into());
    assert!(item.attachments.is_empty());
    assert_eq!(item.linked_media(), Some(source.as_path()));

    let ctx = egui::Context::default();
    assert!(label(&draw(&ctx, &mut workspace, id), "Initial captured view").is_some());
    fs::copy(&replacement, &source).unwrap();
    let output = click(&ctx, &mut workspace, id, "Refresh Archive", Modifiers::NONE);
    assert!(label(&output, "Updated captured view").is_some());
    fs::rename(&source, files.file("moved.webarchive")).unwrap();
    let output = draw(&ctx, &mut workspace, id);
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().starts_with("Linked source unavailable"))
    }));
    assert_eq!(
        workspace.project.get(id).unwrap().linked_media(),
        Some(source.as_path())
    );

    workspace.finish_relink_research_file(id, replacement.clone());
    assert_eq!(
        workspace.project.get(id).unwrap().linked_media(),
        Some(replacement.as_path())
    );
    assert_eq!(
        workspace.project.get(id).unwrap().synopsis.as_deref(),
        Some("Archive synopsis")
    );
    assert!(label(&draw(&ctx, &mut workspace, id), "Updated captured view").is_some());
}

#[test]
fn web_archive_research_a03_managed_replacement_preserves_incoming_item_link() {
    let files = Fixture::new();
    let source = files.archive("first.webarchive", "Before replacement");
    let replacement = files.archive("second.webarchive", "After replacement");
    let invalid = files.file("invalid.webarchive");
    fs::write(&invalid, b"not a property list").unwrap();
    let mut workspace = Workspace::blank();
    let link_id = workspace.selected.unwrap();
    let id = import(&mut workspace, &source);
    let item = workspace.project.get_mut(id).unwrap();
    item.synopsis = Some("Keep this synopsis".into());
    let before = item.clone();
    let target = ReferenceTarget::Item(id);
    let link = workspace.project.get_mut(link_id).unwrap();
    link.text = "Research archive".into();
    let mut rich = scribbler::rich_text::RichText::default();
    assert!(rich.set_link(&link.text, 0..link.text.len(), target.clone()));
    link.rich_text = Some(rich);
    let ctx = egui::Context::default();
    assert!(label(&draw(&ctx, &mut workspace, id), "Before replacement").is_some());
    workspace.finish_research_replacement(id, None);
    assert_eq!(workspace.project.get(id), Some(&before));

    workspace.finish_research_replacement(id, Some(&replacement));
    assert!(label(&draw(&ctx, &mut workspace, id), "After replacement").is_some());
    let after = workspace.project.get(id).unwrap().clone();
    assert_eq!(after.title, before.title);
    assert_eq!(after.synopsis, before.synopsis);

    let path = files.file("Project.scribbler");
    workspace.project.write(&path).unwrap();
    workspace.project = Project::read(path).unwrap();
    workspace.media_viewer.clear();
    let stored_link = workspace
        .project
        .get(link_id)
        .unwrap()
        .rich_text
        .as_ref()
        .unwrap();
    assert_eq!(stored_link.links()[0].target, target);
    workspace.open_in_pane(Some(link_id), false);
    assert!(workspace.open_editor_link(&ctx, target, false));
    assert_eq!(workspace.selected, Some(id));
    assert!(label(&draw(&ctx, &mut workspace, id), "After replacement").is_some());

    for rejected in [
        files.file("incompatible.png"),
        files.file("missing.webarchive"),
        invalid,
    ] {
        workspace.finish_research_replacement(id, Some(&rejected));
        assert!(
            workspace
                .problem
                .take()
                .unwrap()
                .starts_with("Could not replace")
        );
        assert_eq!(workspace.project.get(id), Some(&after));
    }
}

#[test]
fn web_archive_research_a04_invalid_missing_and_explicit_navigation() {
    let files = Fixture::new();
    let path = files.file("incomplete.webarchive");
    fs::write(&path, archive(
        "<h1>Archived page</h1><img src='file:///etc/passwd' alt='Local resource'><script>Script text</script><iframe src='https://offline.invalid/frame'></iframe><a href='captured.html'>Captured article</a> <a href='missing.html'>Missing article</a> <a href='javascript:alert(1)'>Inert link</a>",
        vec![resource("https://offline.invalid/research/captured.html", "text/html", b"<h1>Offline article</h1>".to_vec())],
    )).unwrap();
    let invalid = files.file("invalid.webarchive");
    fs::write(&invalid, b"not a plist").unwrap();
    let valid = files.archive("control.webarchive", "Valid control page");
    let mut workspace = Workspace::blank();
    let id = import(&mut workspace, &path);
    let invalid_id = import(&mut workspace, &invalid);
    let control_id = import(&mut workspace, &valid);
    let ctx = egui::Context::default();
    assert!(
        label(
            &draw(&ctx, &mut workspace, control_id),
            "Valid control page"
        )
        .is_some()
    );

    let saved_invalid = workspace.project.get(invalid_id).unwrap().clone();
    let output = draw(&ctx, &mut workspace, invalid_id);
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().starts_with("Could not display WebArchive"))
    }));
    assert_eq!(workspace.project.get(invalid_id), Some(&saved_invalid));

    workspace.open_in_pane(Some(id), false);
    let output = draw(&ctx, &mut workspace, id);
    assert!(label(&output, "Local resource (image unavailable in archive)").is_some());
    assert!(label(&output, "Script text").is_none());
    assert!(opened(&output).is_none());
    assert_eq!(
        opened(&click(
            &ctx,
            &mut workspace,
            id,
            "Open Original",
            Modifiers::NONE
        )),
        Some(ORIGINAL)
    );
    assert_eq!(
        opened(&click(
            &ctx,
            &mut workspace,
            id,
            "Captured article",
            Modifiers::NONE
        )),
        Some("https://offline.invalid/research/captured.html")
    );
    assert!(
        opened(&click(
            &ctx,
            &mut workspace,
            id,
            "Captured article",
            Modifiers::ALT
        ))
        .is_none()
    );
    assert!(label(&draw(&ctx, &mut workspace, id), "Offline article").is_some());
    let _ = click(&ctx, &mut workspace, id, "Back", Modifiers::NONE);
    assert!(label(&draw(&ctx, &mut workspace, id), "Archived page").is_some());
    let _ = click(&ctx, &mut workspace, id, "Forward", Modifiers::NONE);
    assert!(label(&draw(&ctx, &mut workspace, id), "Offline article").is_some());
    let _ = click(&ctx, &mut workspace, id, "Back", Modifiers::NONE);
    workspace.preferences.web_archive_links_open_in_browser = false;
    assert!(
        opened(&click(
            &ctx,
            &mut workspace,
            id,
            "Inert link",
            Modifiers::NONE
        ))
        .is_none()
    );
    assert!(
        opened(&click(
            &ctx,
            &mut workspace,
            id,
            "Missing article",
            Modifiers::NONE
        ))
        .is_none()
    );
    assert!(
        label(
            &draw(&ctx, &mut workspace, id),
            "This page was not captured in the archive."
        )
        .is_some()
    );
    assert_eq!(
        opened(&click(
            &ctx,
            &mut workspace,
            id,
            "Missing article",
            Modifiers::ALT
        )),
        Some("https://offline.invalid/research/missing.html")
    );
    assert_eq!(workspace.selected, Some(id));
}
