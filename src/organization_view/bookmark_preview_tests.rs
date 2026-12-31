use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};

use scribbler::{
    preferences::{CopyholderPlacement, CopyholderSession, OpenExternalCopyholder, Preferences},
    project::{Item, Kind},
};

use super::*;

struct Endpoint(TcpListener);

impl Endpoint {
    fn new() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        Self(listener)
    }

    fn url(&self) -> String {
        format!("http://{}/", self.0.local_addr().unwrap())
    }

    fn request(&self) -> TcpStream {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            match self.0.accept() {
                Ok((mut socket, _)) => {
                    socket.set_nonblocking(false).unwrap();
                    socket
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    let mut request = [0; 2048];
                    assert!(socket.read(&mut request).unwrap() > 0);
                    return socket;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "No incoming request");
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn assert_idle(&self) {
        let deadline = Instant::now() + Duration::from_millis(150);
        while Instant::now() < deadline {
            assert!(
                matches!(self.0.accept(), Err(err) if err.kind() == std::io::ErrorKind::WouldBlock)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn page(mut socket: TcpStream, marker: &str) {
    let body = format!("<html><body><p>{marker}</p></body></html>");
    write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}

#[derive(Default)]
struct Inspector {
    context: egui::Context,
    labels: Vec<(String, egui::Pos2)>,
}

impl Inspector {
    fn draw(
        &mut self,
        workspace: &mut Workspace,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) {
        let output = self.context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 640.0),
                )),
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                workspace.inspector_bookmarks(ui, workspace.selected);
            },
        );
        self.labels.clear();
        for shape in output.shapes {
            Self::collect(shape.shape, &mut self.labels);
        }
    }

    fn collect(shape: egui::Shape, labels: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(shape) => {
                labels.push((
                    shape.galley.text().into(),
                    shape.visual_bounding_rect().center(),
                ));
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    Self::collect(shape, labels);
                }
            }
            _ => {}
        }
    }

    fn frame(&mut self, workspace: &mut Workspace) {
        self.draw(workspace, Vec::new(), egui::Modifiers::NONE);
    }

    fn has(&self, text: &str) -> bool {
        self.labels.iter().any(|(label, _)| label.contains(text))
    }

    fn wait_for(&mut self, workspace: &mut Workspace, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(4);
        while !self.has(text) {
            assert!(
                Instant::now() < deadline,
                "Missing {text:?} in {:?}",
                self.labels
            );
            std::thread::sleep(Duration::from_millis(10));
            self.frame(workspace);
        }
    }

    fn click(&mut self, workspace: &mut Workspace, text: &str) {
        self.click_with(workspace, text, egui::Modifiers::NONE);
    }

    fn click_with(&mut self, workspace: &mut Workspace, text: &str, modifiers: egui::Modifiers) {
        self.frame(workspace);
        let pos = self
            .labels
            .iter()
            .find(|(label, _)| label == text)
            .unwrap_or_else(|| panic!("Missing {text:?} in {:?}", self.labels))
            .1;
        for pressed in [true, false] {
            self.draw(
                workspace,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ],
                modifiers,
            );
        }
        self.frame(workspace);
    }
}

fn add(
    workspace: &mut Workspace,
    owner: Option<Uuid>,
    label: &str,
    target: ReferenceTarget,
) -> Uuid {
    workspace
        .project
        .organization_state
        .get_or_insert_with(Default::default)
        .add_bookmark(owner, label, target)
        .unwrap()
}

fn web(workspace: &mut Workspace, owner: Option<Uuid>, label: &str, endpoint: &Endpoint) -> Uuid {
    add(
        workspace,
        owner,
        label,
        ReferenceTarget::External(endpoint.url()),
    )
}

#[test]
fn bwa_t01_manual_gate_is_per_selection_in_both_scopes() {
    let mut workspace = Workspace::blank();
    let owner = workspace.selected;
    let delayed = Endpoint::new();
    let other = Endpoint::new();
    let project = Endpoint::new();
    web(&mut workspace, owner, "Delayed document", &delayed);
    web(&mut workspace, owner, "Other document", &other);
    web(&mut workspace, None, "Project web row", &project);

    let mut ui = Inspector::default();
    ui.frame(&mut workspace);
    assert!(ui.has("Load Web Page"));
    delayed.assert_idle();
    ui.click(&mut workspace, "Load Web Page");
    let request = delayed.request();
    assert!(ui.has("Loading…"));
    page(request, "Delayed document response");
    ui.wait_for(&mut workspace, "Delayed document response");

    ui.click(&mut workspace, "Other document");
    assert!(ui.has("Load Web Page"));
    other.assert_idle();
    ui.click_with(&mut workspace, "Other document", egui::Modifiers::COMMAND);
    assert!(ui.has("No Bookmarks Selected"));

    ui.click(&mut workspace, "Project Bookmarks");
    assert!(ui.has("Load Web Page"));
    project.assert_idle();
    ui.click(&mut workspace, "Load Web Page");
    page(project.request(), "Project web response");
    ui.wait_for(&mut workspace, "Project web response");
    assert!(!workspace.preferences.automatically_load_bookmark_web_pages);
}

#[test]
fn bwa_t02_auto_load_respects_scope_and_preview_target_type() {
    let mut workspace = Workspace::blank();
    let owner = workspace.selected;
    let doc = Endpoint::new();
    let project = Endpoint::new();
    let tls = Endpoint::new();
    web(&mut workspace, owner, "Document web", &doc);
    add(
        &mut workspace,
        owner,
        "HTTPS row",
        ReferenceTarget::External(tls.url().replacen("http:", "https:", 1)),
    );
    web(&mut workspace, None, "Project web", &project);
    let mut item = Item::new("Fixture item", Kind::Text);
    item.text = "Internal bookmark body".into();
    let item_id = item.id;
    assert!(
        workspace
            .project
            .insert(item, workspace.project.items[0].id, None)
    );
    add(
        &mut workspace,
        owner,
        "Internal row",
        ReferenceTarget::Item(item_id),
    );

    let dir = std::env::temp_dir().join(format!("scribbler-bookmark-preview-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("preview.txt");
    std::fs::write(&file, "Local bookmark body").unwrap();
    add(
        &mut workspace,
        owner,
        "Local row",
        ReferenceTarget::External(url::Url::from_file_path(&file).unwrap().into()),
    );
    let organization = workspace.project.organization_state.as_mut().unwrap();
    let external = organization
        .add_bookmark(
            owner,
            "External row",
            ReferenceTarget::External("https://example.test/external-placeholder".into()),
        )
        .unwrap();
    let unresolved = organization
        .add_bookmark(
            owner,
            "Unresolved row",
            ReferenceTarget::External("https://example.test/unresolved-placeholder".into()),
        )
        .unwrap();
    let json = serde_json::to_string(organization)
        .unwrap()
        .replace(
            "https://example.test/external-placeholder",
            "mailto:fixture@example.test",
        )
        .replace("https://example.test/unresolved-placeholder", "not a URL");
    *organization = serde_json::from_str(&json).unwrap();

    let mut ui = Inspector::default();
    ui.frame(&mut workspace);
    assert!(ui.has("Load Web Page"));
    workspace.preferences.automatically_load_bookmark_web_pages = true;
    doc.assert_idle();
    ui.frame(&mut workspace);
    page(doc.request(), "Document loaded automatically");
    ui.wait_for(&mut workspace, "Document loaded automatically");
    assert!(!ui.has("Load Web Page"));

    ui.click(&mut workspace, "HTTPS row");
    drop(tls.request());
    ui.wait_for(&mut workspace, "Failed to Load Web Archive");

    ui.click(&mut workspace, "Project Bookmarks");
    page(project.request(), "Project loaded automatically");
    ui.wait_for(&mut workspace, "Project loaded automatically");

    ui.click(&mut workspace, "Document Bookmarks");
    drop(tls.request());
    ui.click(&mut workspace, "Internal row");
    assert!(ui.has("Internal bookmark body"));
    ui.click_with(&mut workspace, "Local row", egui::Modifiers::COMMAND);
    assert!(ui.has("Internal bookmark body"));
    ui.click(&mut workspace, "Local row");
    assert!(ui.has("Local bookmark body"));
    ui.click(&mut workspace, "External row");
    assert!(ui.has("External Link"));
    assert!(workspace.organization_view.inspector_selection[&owner].contains(&external));
    ui.click(&mut workspace, "Unresolved row");
    assert!(ui.has("Unresolved Link"));
    assert!(workspace.organization_view.inspector_selection[&owner].contains(&unresolved));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bwa_t03_async_failure_and_superseded_preview_are_isolated() {
    let mut workspace = Workspace::blank();
    let owner = workspace.selected;
    let unavailable = Endpoint::new();
    let slow = Endpoint::new();
    let healthy = Endpoint::new();
    let address = unavailable.url();
    let socket = unavailable.0.local_addr().unwrap();
    web(&mut workspace, owner, "Unavailable row", &unavailable);
    web(&mut workspace, owner, "Slow row", &slow);
    web(&mut workspace, owner, "Healthy row", &healthy);
    drop(unavailable);

    let mut ui = Inspector::default();
    ui.click(&mut workspace, "Load Web Page");
    ui.wait_for(&mut workspace, "Failed to Load Web Archive");
    assert!(!ui.has("Loading…"));
    assert!(!ui.has("Reload") && !ui.has("Retry") && !ui.has("Load Web Page"));

    workspace.organization_view = Default::default();
    workspace.preferences.automatically_load_bookmark_web_pages = true;
    ui.frame(&mut workspace);
    ui.wait_for(&mut workspace, "Failed to Load Web Archive");
    assert!(!ui.has("Loading…"));

    let recovered = Endpoint(TcpListener::bind(socket).unwrap());
    recovered.0.set_nonblocking(true).unwrap();
    assert_eq!(recovered.url(), address);
    ui.click(&mut workspace, "Unavailable row");
    recovered.assert_idle();
    ui.click(&mut workspace, "Slow row");
    let late = slow.request();
    ui.click(&mut workspace, "Healthy row");
    page(healthy.request(), "Healthy response");
    ui.wait_for(&mut workspace, "Healthy response");
    drop(late);
    ui.frame(&mut workspace);
    assert!(ui.has("Healthy response"));

    ui.click(&mut workspace, "Unavailable row");
    page(recovered.request(), "Recovered response");
    ui.wait_for(&mut workspace, "Recovered response");
}

#[test]
fn bwa_t04_selection_restores_per_document_scope_and_profile() {
    let mut workspace = Workspace::blank();
    let dir = std::env::temp_dir().join(format!("scribbler-bookmark-session-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let project_path = dir.join("one.scbr");
    let duplicate_path = dir.join("duplicate.scbr");
    let profile = dir.join("preferences.json");
    let owner = workspace.selected.unwrap();
    let other_item = Item::new("Another document", Kind::Text);
    let other = other_item.id;
    assert!(
        workspace
            .project
            .insert(other_item, workspace.project.items[0].id, None)
    );
    let doc = Endpoint::new();
    let project = Endpoint::new();
    let copyholder = Endpoint::new();
    for (owner, title) in [
        (Some(owner), "First document row"),
        (Some(other), "Other first row"),
        (None, "First project row"),
    ] {
        add(&mut workspace, owner, title, ReferenceTarget::Item(other));
    }
    let doc_id = web(&mut workspace, Some(owner), "Saved document row", &doc);
    let other_id = web(
        &mut workspace,
        Some(other),
        "Saved other document row",
        &doc,
    );
    let project_id = web(&mut workspace, None, "Saved project row", &project);
    let saved = workspace.project.clone();
    saved.write(&project_path).unwrap();
    saved.write(&duplicate_path).unwrap();
    workspace.load(saved.clone(), project_path.clone());
    workspace.preferences_path = Some(profile.clone());
    let was_dirty = workspace.dirty();

    let mut ui = Inspector::default();
    ui.click(&mut workspace, "Saved document row");
    ui.click(&mut workspace, "Load Web Page");
    page(doc.request(), "Manually loaded response");
    ui.wait_for(&mut workspace, "Manually loaded response");
    workspace.selected = Some(other);
    ui.click(&mut workspace, "Saved other document row");
    ui.click(&mut workspace, "Project Bookmarks");
    ui.click(&mut workspace, "Saved project row");
    assert_eq!(workspace.dirty(), was_dirty);

    let mut reopened = Workspace::blank();
    reopened.preferences = Preferences::read(&profile).unwrap();
    reopened.preferences_path = Some(profile.clone());
    reopened.load(saved.clone(), project_path.clone());
    ui.frame(&mut reopened);
    assert_eq!(
        reopened.organization_view.inspector_selection[&None],
        HashSet::from([project_id])
    );
    assert!(ui.has("Load Web Page"));
    ui.click(&mut reopened, "Document Bookmarks");
    assert_eq!(
        reopened.organization_view.inspector_selection[&Some(owner)],
        HashSet::from([doc_id])
    );
    assert!(ui.has("Load Web Page"));
    reopened.selected = Some(other);
    ui.frame(&mut reopened);
    assert_eq!(
        reopened.organization_view.inspector_selection[&Some(other)],
        HashSet::from([other_id])
    );
    assert!(ui.has("Load Web Page"));
    doc.assert_idle();
    project.assert_idle();

    reopened.copyholders.restore(
        &reopened.project,
        CopyholderSession {
            external: [
                Some(OpenExternalCopyholder {
                    url: copyholder.url(),
                    placement: CopyholderPlacement::Above,
                    divider_points: None,
                }),
                None,
            ],
            ..Default::default()
        },
    );
    let _ = ui.context.run_ui(egui::RawInput::default(), |ui| {
        reopened.draw_copyholder(ui, false)
    });
    page(copyholder.request(), "Copyholder response");
    ui.frame(&mut reopened);
    assert!(ui.has("Load Web Page"));
    doc.assert_idle();

    reopened.preferences.automatically_load_bookmark_web_pages = true;
    reopened.persist_preferences();
    let mut relaunched = Workspace::blank();
    relaunched.preferences = Preferences::read(&profile).unwrap();
    relaunched.load(saved.clone(), project_path);
    ui.frame(&mut relaunched);
    page(doc.request(), "Restored automatically");
    ui.wait_for(&mut relaunched, "Restored automatically");

    let mut duplicate = Workspace::blank();
    duplicate.preferences = Preferences::read(&profile).unwrap();
    duplicate.load(saved, duplicate_path);
    ui.frame(&mut duplicate);
    let primary_selection = &duplicate.organization_view.inspector_selection[&Some(owner)];
    assert!(!primary_selection.contains(&doc_id));
    assert!(duplicate.preferences.automatically_load_bookmark_web_pages);
    std::fs::remove_dir_all(dir).unwrap();
}
