use std::{
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use egui::{Context, Event, Pos2, RawInput, Rect, Shape};
use scribbler::{organization::ReferenceTarget, project::Item};
use url::Url;

use super::*;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("scribbler-copyholder-external-{}", Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn file_address(path: &Path) -> String {
    Url::from_file_path(path).unwrap().into()
}

fn add_bookmark(workspace: &mut Workspace, title: &str, address: String) -> Uuid {
    workspace
        .project
        .organization_state
        .get_or_insert_with(Default::default)
        .add_bookmark(
            workspace.selected,
            title,
            ReferenceTarget::External(address),
        )
        .unwrap()
}

fn external_target(workspace: &Workspace, index: usize) -> Option<&str> {
    match &workspace.copyholders.panes[index].as_ref()?.target {
        Target::External(address) => Some(address),
        Target::Binder(_) | Target::Snapshot(_) => None,
    }
}

fn draw(
    context: &Context,
    mut input: RawInput,
    mut contents: impl FnMut(&mut egui::Ui),
) -> Vec<String> {
    input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 640.0)));
    let output = context.run_ui(input, |ui| contents(ui));
    let mut text = Vec::new();
    for shape in output.shapes {
        collect_text(shape.shape, &mut text);
    }
    text
}

fn collect_text(shape: Shape, text: &mut Vec<String>) {
    match shape {
        Shape::Text(shape) => text.push(shape.galley.text().into()),
        Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text(shape, text);
            }
        }
        _ => {}
    }
}

fn draw_pane(context: &Context, workspace: &mut Workspace, secondary: bool) -> Vec<String> {
    draw(context, RawInput::default(), |ui| {
        workspace.draw_copyholder(ui, secondary)
    })
}

#[test]
fn cet_t01_inspector_eligible_file_commands_target_each_editor() {
    let fixture = Fixture::new();
    let png = fixture.0.join("fixture image.png");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 130, 210, 255]))
        .save(&png)
        .unwrap();
    let html = fixture.write("fixture.html", b"<p>Local preview content</p>");
    let png_url = bookmark_url(&file_address(&png)).unwrap();
    let html_url = bookmark_url(&file_address(&html)).unwrap();
    let web_url = "https://example.test/";
    assert!(bookmark_url(web_url).is_none());
    assert_eq!(bookmark_commands(false), &[(false, "View on Copyholder")]);
    assert_eq!(
        bookmark_commands(true),
        &[
            (false, "View on Current Editor’s Copyholder"),
            (true, "View on Other Editor’s Copyholder"),
        ]
    );

    let mut workspace = Workspace::blank();
    let primary = workspace.selected.unwrap();
    let other = Item::new("Other editor document", Kind::Text);
    let secondary = other.id;
    assert!(
        workspace
            .project
            .insert(other, workspace.project.items[0].id, None)
    );
    workspace.secondary = Some(secondary);
    let image = add_bookmark(&mut workspace, "PNG", file_address(&png));
    let html = add_bookmark(&mut workspace, "HTML", file_address(&html));
    add_bookmark(&mut workspace, "Web", web_url.into());
    let before = serde_json::to_string(&workspace.project).unwrap();

    workspace.open_copyholder_bookmark(&[image, html], false);
    assert!(workspace.copyholders.panes[0].is_none());
    workspace.open_copyholder_bookmark(&[image], false);
    workspace.open_copyholder_bookmark(&[html], true);
    assert_eq!(external_target(&workspace, 0), Some(png_url.as_str()));
    assert_eq!(external_target(&workspace, 1), Some(html_url.as_str()));
    let context = Context::default();
    let html_preview = draw_pane(&context, &mut workspace, true).join(" ");
    assert!(
        html_preview.contains("Local preview content"),
        "{html_preview}"
    );
    assert!(html_preview.contains(html_url.as_str()), "{html_preview}");

    workspace.open_copyholder_bookmark(&[image], true);
    workspace.open_copyholder_bookmark(&[html], false);
    assert_eq!(external_target(&workspace, 0), Some(html_url.as_str()));
    assert_eq!(external_target(&workspace, 1), Some(png_url.as_str()));
    assert_eq!(workspace.selected, Some(primary));
    assert_eq!(workspace.secondary, Some(secondary));
    assert_eq!(serde_json::to_string(&workspace.project).unwrap(), before);
    workspace.secondary = None;
    workspace.copyholders.discard_secondary();
    workspace.open_copyholder_bookmark(&[image], false);
    assert_eq!(external_target(&workspace, 0), Some(png_url.as_str()));
}

#[test]
fn cet_t02_copyholder_header_routes_first_file_and_http_loading() {
    let fixture = Fixture::new();
    let first = fixture.write("first.txt", b"First file");
    let second = fixture.write("second.txt", b"Second file");
    let mut workspace = Workspace::blank();
    let primary = workspace.selected.unwrap();
    workspace.copyholders.load(false, primary, false, false);
    let instance = workspace.copyholders.panes[0].as_ref().unwrap().instance;
    let context = Context::default();
    draw_pane(&context, &mut workspace, false);
    let pointer = Pos2::new(520.0, 11.0);
    let files = [first.clone(), second].map(|path| egui::DroppedFile {
        path: Some(path),
        ..Default::default()
    });
    draw(
        &context,
        RawInput {
            events: vec![Event::PointerMoved(pointer)],
            ..Default::default()
        },
        |ui| workspace.draw_copyholder(ui, false),
    );
    draw(
        &context,
        RawInput {
            events: vec![Event::PointerMoved(pointer)],
            dropped_files: files.into(),
            ..Default::default()
        },
        |ui| workspace.draw_copyholder(ui, false),
    );
    assert_eq!(
        external_target(&workspace, 0),
        Some(file_address(&first).as_str())
    );
    assert_eq!(
        workspace.copyholders.panes[0].as_ref().unwrap().instance,
        instance
    );
    assert!(external::url_target("ordinary plain text").is_none());
    assert!(external::url_target("x-scrivener-item://invalid").is_none());
    assert!(external::url_target("x-scrivener-comment://invalid").is_none());

    workspace.secondary = Some(primary);
    workspace.copyholders.load(true, primary, true, false);
    let target = external::url_target("mailto:copyholder@example.test").unwrap();
    workspace.copyholders.load_target(true, target, true, false);
    assert!(
        draw_pane(&context, &mut workspace, true)
            .join(" ")
            .contains("External Link")
    );
    assert_eq!(
        external_target(&workspace, 0),
        Some(file_address(&first).as_str())
    );
    assert_eq!(workspace.selected, Some(primary));
    assert_eq!(workspace.secondary, Some(primary));

    let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = format!("http://{}/", server.local_addr().unwrap());
    let (allow_response, wait) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let (mut socket, _) = server.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut request = [0; 8192];
        let count = socket.read(&mut request).unwrap();
        assert!(request[..count].starts_with(b"GET / HTTP/"));
        wait.recv_timeout(Duration::from_secs(4)).unwrap();
        let body = "<p>Embedded fixture response</p>";
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    });
    workspace
        .copyholders
        .load_target(true, external::url_target(&address).unwrap(), true, false);
    assert!(
        draw_pane(&context, &mut workspace, true)
            .join(" ")
            .contains("Loading…")
    );
    allow_response.send(()).unwrap();
    worker.join().unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while !draw_pane(&context, &mut workspace, true)
        .join(" ")
        .contains("Embedded fixture response")
    {
        assert!(
            Instant::now() < deadline,
            "HTTP preview never displayed the fixture"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cet_t03_external_layout_restores_independently_with_binder_precedence() {
    let fixture = Fixture::new();
    let path = fixture.0.join("Draft.scbr");
    let preferences = fixture.0.join("preferences.json");
    let first = fixture.write("first.html", b"<p>First version</p>");
    let second = fixture.write("second.txt", b"Second copyholder");
    let project = Project::new("Draft");
    let primary = project.items[0].children[0].id;
    project.write(&path).unwrap();
    let mut workspace = Workspace::blank();
    workspace.preferences_path = Some(preferences);
    workspace.load(project, path.clone());
    workspace.secondary = Some(primary);
    workspace.preferences.reopen_reference_panels = false;
    for (index, source, side, divider) in [
        (0, &first, Placement::Above, 155),
        (1, &second, Placement::Below, 225),
    ] {
        workspace.copyholders.load_target(
            index == 1,
            Target::External(file_address(source)),
            true,
            false,
        );
        let dock = workspace.copyholders.panes[index].as_mut().unwrap();
        dock.place(side);
        dock.divider = Some((side, divider));
    }
    let context = Context::default();
    let session = workspace
        .copyholders
        .session(&workspace.project, Some(primary), false);

    workspace.request(crate::Action::CloseProject, &context);
    workspace.open_project_at(path.clone());
    assert_eq!(workspace.secondary, Some(primary));
    assert_eq!(
        workspace
            .copyholders
            .session(&workspace.project, Some(primary), false),
        session
    );
    assert!(
        draw_pane(&context, &mut workspace, false)
            .join(" ")
            .contains("First version")
    );

    workspace.request(crate::Action::CloseProject, &context);
    fixture.write("first.html", b"<p>Updated at the same URL</p>");
    workspace.open_project_at(path.clone());
    assert!(
        draw_pane(&context, &mut workspace, false)
            .join(" ")
            .contains("Updated at the same URL")
    );

    workspace.copyholders.close(0);
    assert!(workspace.copyholders.closed[0].is_none());
    assert!(!workspace.copyholders.reopen(&workspace.project, 0));
    workspace.request(crate::Action::CloseProject, &context);
    workspace.open_project_at(path.clone());
    assert!(workspace.copyholders.panes[0].is_none());
    assert_eq!(
        external_target(&workspace, 1),
        Some(file_address(&second).as_str())
    );

    workspace.copyholders.load(true, primary, true, false);
    let mut conflicting = workspace
        .copyholders
        .session(&workspace.project, Some(primary), false);
    conflicting.external[1] = session.external[1].clone();
    workspace
        .copyholders
        .restore(&workspace.project, conflicting);
    assert_eq!(
        workspace.copyholders.panes[1].as_ref().unwrap().item(),
        Some(primary)
    );
    workspace.request(crate::Action::CloseProject, &context);
    workspace.open_project_at(path);
    assert_eq!(
        workspace.copyholders.panes[1].as_ref().unwrap().item(),
        Some(primary)
    );
    assert!(external_target(&workspace, 1).is_none());
}

#[test]
fn cet_t04_missing_bookmark_retains_target_and_restored_missing_file_is_inline() {
    let fixture = Fixture::new();
    let bookmark_path = fixture.write("bookmark.html", b"<p>Bookmark</p>");
    let target_path = fixture.write("target.txt", b"Current target");
    let address = file_address(&target_path);
    let mut workspace = Workspace::blank();
    let bookmark = add_bookmark(&mut workspace, "Bookmark", file_address(&bookmark_path));
    assert!(bookmark_url(&file_address(&bookmark_path)).is_some());
    workspace
        .copyholders
        .load_target(false, Target::External(address.clone()), false, false);
    std::fs::remove_file(&bookmark_path).unwrap();
    workspace.open_copyholder_bookmark(&[bookmark], false);
    assert!(workspace.copyholders.bookmark_missing);
    assert_eq!(external_target(&workspace, 0), Some(address.as_str()));
    assert!(bookmark_url(&file_address(&bookmark_path)).is_none());
    let context = Context::default();
    draw(&context, RawInput::default(), |ui| {
        workspace.copyholder_bookmark_alert(ui.ctx());
    });
    let alert = draw(&context, RawInput::default(), |ui| {
        workspace.copyholder_bookmark_alert(ui.ctx());
    })
    .join(" ");
    assert!(alert.contains("Bookmark not found."), "{alert}");
    assert!(
        alert.contains("The linked file could not be found."),
        "{alert}"
    );
    draw(
        &context,
        RawInput {
            events: vec![Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| workspace.copyholder_bookmark_alert(ui.ctx()),
    );
    assert!(!workspace.copyholders.bookmark_missing);

    let saved = workspace
        .copyholders
        .session(&workspace.project, None, false);
    std::fs::remove_file(&target_path).unwrap();
    workspace.copyholders.restore(&workspace.project, saved);
    assert!(
        draw_pane(&context, &mut workspace, false)
            .join(" ")
            .contains("File Not Found")
    );
    workspace
        .copyholders
        .load_target(false, Target::External("not-a-url".into()), false, false);
    assert!(
        draw_pane(&context, &mut workspace, false)
            .join(" ")
            .contains("Unresolved Link")
    );
    let unsupported = fixture.write("unknown.unsupported", &[0, 1, 2]);
    workspace.copyholders.load_target(
        false,
        Target::External(file_address(&unsupported)),
        false,
        false,
    );
    assert!(
        draw_pane(&context, &mut workspace, false)
            .join(" ")
            .contains("This file has no built-in preview.")
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let unreadable = fixture.write("unreadable.txt", b"Private text");
        std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
        // A developer running the suite as root can still open mode-000 files.
        if std::fs::File::open(&unreadable).is_err() {
            workspace.copyholders.load_target(
                false,
                Target::External(file_address(&unreadable)),
                false,
                false,
            );
            let preview = draw_pane(&context, &mut workspace, false).join(" ");
            assert!(preview.contains("Permission denied"), "{preview}");
            assert!(!preview.contains("File Not Found"), "{preview}");
        }
    }

    let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = format!("http://{}/", server.local_addr().unwrap());
    drop(server);
    workspace
        .copyholders
        .load_target(false, Target::External(address), false, false);
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let preview = draw_pane(&context, &mut workspace, false).join(" ");
        if preview.contains("Failed to Load Web Archive") {
            assert!(!preview.contains("Retry Preview"));
            break;
        }
        assert!(Instant::now() < deadline, "missing network failure state");
        std::thread::sleep(Duration::from_millis(10));
    }
    workspace
        .copyholders
        .load(false, workspace.selected.unwrap(), false, false);
    assert!(workspace.copyholders.displays(workspace.selected.unwrap()));
}

fn add_document(project: &mut Project, title: &str) -> Uuid {
    let item = Item::new(title, Kind::Text);
    let id = item.id;
    assert!(project.insert(item, project.items[0].id, None));
    id
}

fn document_address(item: Uuid) -> String {
    format!("scrivlnk://{item}")
}

fn link_source(workspace: &Workspace) -> external::LinkProject {
    external::LinkProject {
        project: workspace.project.id,
        path: workspace.path.clone(),
        owner: egui::ViewportId::ROOT,
    }
}

fn drop_document_url(
    context: &Context,
    workspace: &mut Workspace,
    secondary: bool,
    source: &external::LinkProject,
    address: String,
    alt: bool,
) {
    workspace.copyholders.panes[usize::from(secondary)]
        .as_mut()
        .unwrap()
        .place(Placement::Above);
    external::register_project(
        context,
        workspace.project.id,
        workspace.path.as_deref(),
        context.viewport_id(),
    );
    let index = usize::from(secondary);
    let original = workspace.copyholders.panes[index].as_ref().unwrap().item();
    let position = Pos2::new(160.0, 11.0);
    let modifiers = egui::Modifiers {
        alt,
        ..Default::default()
    };
    draw_pane(context, workspace, secondary);
    let mut hover_cursor = egui::CursorIcon::Default;
    draw(
        context,
        RawInput {
            events: vec![Event::PointerMoved(position)],
            modifiers,
            ..Default::default()
        },
        |ui| {
            egui::DragAndDrop::set_payload(
                context,
                external::DocumentLinkDrag {
                    source: source.clone(),
                    address: address.clone(),
                },
            );
            workspace.draw_copyholder(ui, secondary);
            hover_cursor = context.output(|output| output.cursor_icon);
        },
    );
    assert_eq!(
        workspace.copyholders.panes[index].as_ref().unwrap().item(),
        original
    );
    draw(
        context,
        RawInput {
            events: vec![Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers,
            }],
            modifiers,
            ..Default::default()
        },
        |ui| workspace.draw_copyholder(ui, secondary),
    );
    let current = workspace.copyholders.panes[index].as_ref().unwrap().item();
    assert_eq!(
        hover_cursor,
        if current == original {
            egui::CursorIcon::NotAllowed
        } else {
            egui::CursorIcon::Copy
        }
    );
}

#[test]
fn cil_t01_replaces_each_copyholder_and_restores_dividers() {
    let fixture = Fixture::new();
    let path = fixture.0.join("Draft.scbr");
    let mut project = Project::new("Draft");
    let primary = project.items[0].children[0].id;
    let secondary = add_document(&mut project, "Second manuscript");
    let old_left = add_document(&mut project, "Old left");
    let old_right = add_document(&mut project, "Old right");
    let new_left = add_document(&mut project, "New left");
    let new_right = add_document(&mut project, "New right");
    project.write(&path).unwrap();
    let mut workspace = Workspace::blank();
    workspace.preferences_path = Some(fixture.0.join("preferences.json"));
    workspace.load(project, path.clone());
    let source = link_source(&workspace);
    workspace.selected = Some(primary);
    workspace.secondary = Some(secondary);
    workspace.copyholders.load(false, old_left, true, false);
    workspace.copyholders.load(true, old_right, true, false);

    let context = Context::default();
    for (index, placement, pixels) in [(0, Placement::Above, 155), (1, Placement::Above, 225)] {
        let dock = workspace.copyholders.panes[index].as_mut().unwrap();
        dock.place(placement);
        dock.divider = Some((placement, pixels));
    }
    drop_document_url(
        &context,
        &mut workspace,
        false,
        &source,
        document_address(new_left),
        false,
    );
    assert_eq!(
        workspace.copyholders.panes[0].as_ref().unwrap().item(),
        Some(new_left)
    );
    assert_eq!(
        workspace.copyholders.panes[1].as_ref().unwrap().item(),
        Some(old_right)
    );
    drop_document_url(
        &context,
        &mut workspace,
        true,
        &source,
        document_address(new_right),
        true,
    );
    assert_eq!(
        workspace.copyholders.panes[0].as_ref().unwrap().item(),
        Some(new_left)
    );
    assert_eq!(
        workspace.copyholders.panes[1].as_ref().unwrap().item(),
        Some(new_right)
    );
    assert_eq!(workspace.selected, Some(primary));
    assert_eq!(workspace.secondary, Some(secondary));

    let saved = workspace
        .copyholders
        .session(&workspace.project, Some(secondary), false);
    assert_ne!(
        workspace.copyholders.panes[0].as_ref().unwrap().divider,
        workspace.copyholders.panes[1].as_ref().unwrap().divider
    );
    workspace.request(crate::Action::CloseProject, &context);
    workspace.open_project_at(path);
    assert_eq!(
        workspace
            .copyholders
            .session(&workspace.project, Some(secondary), false),
        saved
    );
}

#[test]
fn cil_t02_rejects_foreign_identity_and_app_opening_url() {
    let mut workspace = Workspace::blank();
    let initial = workspace.selected.unwrap();
    let item = add_document(&mut workspace.project, "Linked");
    workspace.copyholders.load(false, initial, false, false);
    let context = Context::default();
    workspace.path = Some(PathBuf::from("Receiving project.scbr"));
    let local = link_source(&workspace);
    let foreign = external::LinkProject {
        project: Uuid::new_v4(),
        ..local.clone()
    };
    let copied = external::LinkProject {
        path: Some(PathBuf::from("Copied project.scbr")),
        ..local.clone()
    };
    for (source, address) in [
        (foreign, document_address(item)),
        (copied, document_address(item)),
        (
            local.clone(),
            format!("x-scrivener-item://{item}?view=copyholder"),
        ),
    ] {
        drop_document_url(&context, &mut workspace, false, &source, address, false);
        assert_eq!(
            workspace.copyholders.panes[0].as_ref().unwrap().item(),
            Some(initial)
        );
    }
    drop_document_url(
        &context,
        &mut workspace,
        false,
        &external::LinkProject {
            owner: egui::ViewportId::from_hash_of("same project quick reference"),
            ..local
        },
        document_address(item),
        false,
    );
    assert_eq!(
        workspace.copyholders.panes[0].as_ref().unwrap().item(),
        Some(item)
    );
}

#[test]
fn cil_t03_rejects_linked_note_urls_before_and_after_deletion() {
    use scribbler::rich_text::AnnotationKind;

    let mut workspace = Workspace::blank();
    let initial = workspace.selected.unwrap();
    workspace.copyholders.load(false, initial, false, false);
    let item = workspace.project.get_mut(initial).unwrap();
    item.text = "Comment footnote".into();
    let rich = item.rich_text.get_or_insert_with(Default::default);
    let comment = rich
        .add_annotation(&item.text, 0..7, AnnotationKind::Comment, "Comment")
        .unwrap();
    let footnote = rich
        .add_annotation(&item.text, 8..16, AnnotationKind::Footnote, "Footnote")
        .unwrap();
    let links = [
        format!("scrivcmt://{initial}/{comment}"),
        format!("x-scrivener-footnote://{initial}/{footnote}"),
    ];
    let source = link_source(&workspace);
    let context = Context::default();
    for deleted in [false, true] {
        if deleted {
            workspace.project.get_mut(initial).unwrap().rich_text = None;
        }
        let content = workspace.project.get(initial).unwrap().rich_text.clone();
        for address in &links {
            drop_document_url(
                &context,
                &mut workspace,
                false,
                &source,
                address.clone(),
                false,
            );
            assert_eq!(
                workspace.copyholders.panes[0].as_ref().unwrap().item(),
                Some(initial)
            );
            assert_eq!(workspace.selected, Some(initial));
            assert_eq!(workspace.project.get(initial).unwrap().rich_text, content);
        }
    }
}

#[test]
fn cil_t04_rejects_ineligible_documents_and_retains_receiving_pane() {
    let mut workspace = Workspace::blank();
    let initial = workspace.selected.unwrap();
    let item = add_document(&mut workspace.project, "Linked");
    let root = workspace.project.items[0].id;
    let collection = workspace
        .project
        .organization_state
        .get_or_insert_with(Default::default)
        .create_collection(
            "Collection",
            scribbler::organization::CollectionKind::standard(),
        );
    let source = link_source(&workspace);
    workspace.copyholders.load(false, initial, false, false);
    let instance = workspace.copyholders.panes[0].as_ref().unwrap().instance;
    let context = Context::default();
    for address in [
        document_address(Uuid::new_v4()),
        document_address(root),
        document_address(collection),
        format!("scrivlnk://{item}?collection"),
        "not a URL".into(),
    ] {
        drop_document_url(&context, &mut workspace, false, &source, address, false);
        assert_eq!(
            workspace.copyholders.panes[0].as_ref().unwrap().item(),
            Some(initial)
        );
        assert_eq!(workspace.selected, Some(initial));
        assert!(workspace.problem.is_none());
    }
    drop_document_url(
        &context,
        &mut workspace,
        false,
        &source,
        document_address(item),
        false,
    );
    let dock = workspace.copyholders.panes[0].as_ref().unwrap();
    assert_eq!(dock.item(), Some(item));
    assert_eq!(dock.instance, instance);
}

#[test]
fn cwn_t03_original_http_targets_and_layouts_restore_for_each_editor() {
    let mut workspace = Workspace::blank();
    let primary = workspace.selected.unwrap();
    let secondary = add_document(&mut workspace.project, "Second manuscript");
    workspace.secondary = Some(secondary);
    let addresses = [
        "HTTP://127.0.0.1:32100/redirect?original=1",
        "http://127.0.0.1:32101/second",
    ];
    for (index, placement, points) in [(0, Placement::Above, 150), (1, Placement::Below, 175)] {
        workspace.copyholders.load_target(
            index == 1,
            external::url_target(addresses[index]).unwrap(),
            true,
            false,
        );
        let pane = workspace.copyholders.panes[index].as_mut().unwrap();
        pane.place(placement);
        pane.divider = Some((placement, points));
    }
    let session = workspace
        .copyholders
        .session(&workspace.project, Some(secondary), false);
    let mut reopened = super::Copyholders::default();
    reopened.restore(&workspace.project, session.clone());
    assert_eq!(
        reopened.session(&workspace.project, Some(secondary), false),
        session
    );
    assert!(
        matches!(&reopened.panes[0].as_ref().unwrap().target, Target::External(url) if url == addresses[0])
    );
    assert!(
        matches!(&reopened.panes[1].as_ref().unwrap().target, Target::External(url) if url == addresses[1])
    );
    assert_eq!(workspace.selected, Some(primary));
    assert_eq!(workspace.secondary, Some(secondary));
    reopened.close(0);
    let saved = reopened.session(&workspace.project, Some(secondary), false);
    reopened.restore(&workspace.project, saved);
    assert!(reopened.panes[0].is_none());
    assert!(reopened.panes[1].is_some());
}

#[test]
fn cwn_t04_headless_failure_stops_loading_and_healthy_target_replaces_it() {
    let mut workspace = Workspace::blank();
    let context = Context::default();
    let endpoint = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let failed_address = format!("http://{}/", endpoint.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let (mut socket, _) = endpoint.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut request = [0; 8192];
        let size = socket.read(&mut request).unwrap();
        assert!(request[..size].starts_with(b"GET / HTTP/"));
        // Close without a response to simulate a transport failure.
    });
    workspace.copyholders.load_target(
        false,
        external::url_target(&failed_address).unwrap(),
        false,
        false,
    );
    assert!(
        draw_pane(&context, &mut workspace, false)
            .join(" ")
            .contains("Loading…")
    );
    worker.join().unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let rendered = draw_pane(&context, &mut workspace, false).join(" ");
        if rendered.contains("Failed to Load Web Archive") {
            assert!(!rendered.contains("Loading…"));
            assert!(!rendered.contains("Retry Preview"));
            break;
        }
        assert!(Instant::now() < deadline, "HTTP failure did not render");
        std::thread::sleep(Duration::from_millis(10));
    }

    let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let replacement = format!("http://{}/replacement", server.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let (mut socket, _) = server.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut request = [0; 8192];
        let size = socket.read(&mut request).unwrap();
        assert!(request[..size].starts_with(b"GET /replacement HTTP/"));
        let body = "<p>Replacement page</p>";
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    });
    workspace.copyholders.load_target(
        false,
        external::url_target(&replacement).unwrap(),
        false,
        false,
    );
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let rendered = draw_pane(&context, &mut workspace, false).join(" ");
        assert!(!rendered.contains("Failed to Load Web Archive"));
        if rendered.contains("Replacement page") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "replacement HTTP page did not display"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    worker.join().unwrap();
}
