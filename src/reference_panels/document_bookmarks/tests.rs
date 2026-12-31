use super::*;
use crate::reference_panels::{ReferencePanels, project_bookmarks};
use scribbler::{
    preferences::{
        ReferencePanelLayout, ReferencePanelMode, ReferencePanelOrientation, ReferencePanelSession,
    },
    project::{Item, Kind, Project},
};

fn fixture() -> (Workspace, [Uuid; 3]) {
    let mut workspace = Workspace::blank();
    let a = workspace.selected.unwrap();
    let mut add = |title, media| {
        let mut item = Item::new(title, Kind::Text);
        item.external_media = media;
        let id = item.id;
        assert!(
            workspace
                .project
                .insert(item, workspace.project.items[1].id, None)
        );
        id
    };
    let b = add("Document B", None);
    let pdf = add("PDF", Some("/tmp/scribbler-qrb-fixture.pdf".into()));
    (workspace, [a, b, pdf])
}

fn add(
    workspace: &mut Workspace,
    owner: Option<Uuid>,
    title: &str,
    target: ReferenceTarget,
) -> Uuid {
    workspace
        .project
        .organization_state
        .get_or_insert_with(Default::default)
        .add_bookmark(owner, title, target)
        .unwrap()
}

fn titles(project: &Project, owner: Option<Uuid>) -> Vec<&str> {
    project
        .organization_state
        .iter()
        .flat_map(|organization| organization.bookmarks_for(owner))
        .map(|row| row.title.as_str())
        .collect()
}

fn draw(
    ctx: &egui::Context,
    panels: &mut ReferencePanels,
    workspace: &mut Workspace,
    events: Vec<egui::Event>,
    time: f64,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            events,
            time: Some(time),
            ..Default::default()
        },
        |ui| {
            panels.draw(ui.ctx(), workspace, true);
        },
    )
}

fn label_center(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|clipped| {
        let egui::Shape::Text(text) = &clipped.shape else {
            return None;
        };
        (text.galley.job.text == label).then(|| text.pos + text.galley.rect.center().to_vec2())
    })
}

fn click_events(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn show_bookmarks(panels: &mut ReferencePanels, workspace: &Workspace, id: Uuid) {
    assert!(panels.open(&workspace.project, &[id]));
    panels.panels.last_mut().unwrap().layout = Some(ReferencePanelLayout {
        mode: ReferencePanelMode::Bookmarks,
        ..Default::default()
    });
}

#[test]
fn qrb_t01_document_scope_pdf_and_pending_edit_on_sidebar_switch() {
    let (mut workspace, [a, b, pdf]) = fixture();
    add(
        &mut workspace,
        Some(a),
        "Document bookmark A",
        ReferenceTarget::Item(b),
    );
    add(
        &mut workspace,
        Some(a),
        "File bookmark",
        ReferenceTarget::External("file:///tmp/bookmark.pdf".into()),
    );
    add(
        &mut workspace,
        Some(b),
        "Document bookmark B",
        ReferenceTarget::Item(a),
    );
    for (id, title) in [(a, "Sidebar A"), (b, "Sidebar B"), (pdf, "Sidebar PDF")] {
        add(&mut workspace, None, title, ReferenceTarget::Item(id));
    }
    let mut panels = ReferencePanels::default();
    show_bookmarks(&mut panels, &workspace, a);
    panels.panels[0].layout.as_mut().unwrap().bookmarks = true;
    let ctx = egui::Context::default();
    let mut time = 1.0;
    let _ = draw(&ctx, &mut panels, &mut workspace, vec![], time);
    let output = draw(&ctx, &mut panels, &mut workspace, vec![], time + 0.01);
    assert!(label_center(&output, "Document bookmark A").is_some());
    assert!(label_center(&output, "File bookmark").is_some());
    let row = workspace
        .project
        .organization_state
        .as_ref()
        .unwrap()
        .bookmarks_for(Some(a))
        .next()
        .unwrap()
        .clone();
    let pane = &mut panels.panels[0].document_bookmarks;
    pane.start_edit(&row);
    pane.draft.as_mut().unwrap().title = "Renamed bookmark A".into();
    for (id, sidebar, expected) in [
        (b, "Sidebar B", "Document bookmark B"),
        (
            pdf,
            "Sidebar PDF",
            "Drop documents or external files here to add bookmarks.",
        ),
        (a, "Sidebar A", "Renamed bookmark A"),
    ] {
        time += 1.0;
        let output = draw(&ctx, &mut panels, &mut workspace, vec![], time);
        let pos = label_center(&output, sidebar).unwrap();
        let _ = draw(
            &ctx,
            &mut panels,
            &mut workspace,
            click_events(pos, true),
            time + 0.01,
        );
        let output = draw(
            &ctx,
            &mut panels,
            &mut workspace,
            click_events(pos, false),
            time + 0.02,
        );
        assert_eq!(panels.open_items().collect::<Vec<_>>(), [id]);
        assert!(label_center(&output, expected).is_some(), "{expected}");
    }
    assert_eq!(
        titles(&workspace.project, Some(a)),
        ["Renamed bookmark A", "File bookmark"]
    );
    assert_eq!(
        titles(&workspace.project, None),
        ["Sidebar A", "Sidebar B", "Sidebar PDF"]
    );
    panels.panels[0].layout.as_mut().unwrap().mode = ReferencePanelMode::EditorOnly;
    let output = draw(&ctx, &mut panels, &mut workspace, vec![], time + 0.1);
    assert!(label_center(&output, "Renamed bookmark A").is_none());
    let mut empty = ReferencePanels::default();
    empty.show_target(None);
    let output = draw(
        &egui::Context::default(),
        &mut empty,
        &mut workspace,
        vec![],
        1.0,
    );
    assert!(label_center(&output, "Editor Only").is_none());
}

#[test]
fn qrb_t02_selection_double_click_reuses_target_and_preserves_source() {
    let (mut workspace, [a, b, _]) = fixture();
    let row = add(
        &mut workspace,
        Some(a),
        "Open document B",
        ReferenceTarget::Item(b),
    );
    let ctx = egui::Context::default();
    let mut panels = ReferencePanels::default();
    show_bookmarks(&mut panels, &workspace, a);
    let source = panels.panels[0].viewport;
    let _ = draw(&ctx, &mut panels, &mut workspace, vec![], 1.0);
    let output = draw(&ctx, &mut panels, &mut workspace, vec![], 1.01);
    let pos = label_center(&output, "Open document B").unwrap();
    for (time, pressed) in [(1.1, true), (1.11, false)] {
        let _ = draw(
            &ctx,
            &mut panels,
            &mut workspace,
            click_events(pos, pressed),
            time,
        );
    }
    assert_eq!(panels.panels[0].document_bookmarks.selected, Some(row));
    assert_eq!(panels.open_items().collect::<Vec<_>>(), [a]);
    for (time, pressed) in [(1.2, true), (1.21, false)] {
        let _ = draw(
            &ctx,
            &mut panels,
            &mut workspace,
            click_events(pos, pressed),
            time,
        );
    }
    assert_eq!(panels.open_items().collect::<Vec<_>>(), [a, b]);
    let target = panels.panels[1].viewport;
    for (time, pressed) in [(2.0, true), (2.01, false), (2.1, true), (2.11, false)] {
        let _ = draw(
            &ctx,
            &mut panels,
            &mut workspace,
            click_events(pos, pressed),
            time,
        );
    }
    assert_eq!(panels.panels[0].viewport, source);
    assert_eq!(panels.panels[1].viewport, target);

    let path = std::env::temp_dir().join(format!("scribbler-qrb-{}", Uuid::new_v4()));
    std::fs::write(&path, b"fixture").unwrap();
    let url = url::Url::from_file_path(&path).unwrap();
    assert!(
        open_external_with(url.as_str(), |target| {
            assert_eq!(target, &path);
            Ok(())
        })
        .is_none()
    );
    std::fs::remove_file(&path).unwrap();
    assert!(
        open_external_with("https://example.com", |target| {
            assert_eq!(target, Path::new("https://example.com"));
            Ok(())
        })
        .is_none()
    );
}

#[test]
fn qrb_t03_sort_scope_reorder_copy_and_persistence() {
    let (mut workspace, [a, b, pdf]) = fixture();
    let z = add(&mut workspace, Some(a), "Zebra", ReferenceTarget::Item(b));
    let apple = add(
        &mut workspace,
        Some(a),
        "apple",
        ReferenceTarget::External("https://example.com".into()),
    );
    add(
        &mut workspace,
        Some(b),
        "B original",
        ReferenceTarget::Item(a),
    );
    add(
        &mut workspace,
        None,
        "Project row",
        ReferenceTarget::Item(a),
    );
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        sort(ui, &mut workspace, a);
    });
    assert_eq!(titles(&workspace.project, Some(a)), ["apple", "Zebra"]);
    let organization = workspace.project.organization_state.as_mut().unwrap();
    assert!(organization.rename_bookmark(apple, "Apple edited".into()));
    let bookmark = organization
        .bookmarks_for(Some(a))
        .find(|row| row.id == z)
        .unwrap()
        .clone();
    assert!(organization.remove_bookmark(apple));
    let project = workspace.project.id;
    let mut pane = DocumentBookmarks {
        native_drop: Some((
            egui::pos2(40.0, 60.0),
            BookmarkDrop::Bookmark(std::sync::Arc::new(BookmarkDrag {
                project,
                owner: egui::ViewportId::ROOT,
                row: bookmark,
            })),
        )),
        ..Default::default()
    };
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        pane.accept_drops(ui, &mut workspace, b, egui::Rect::EVERYTHING, &[]);
    });
    assert_eq!(titles(&workspace.project, Some(a)), ["Zebra"]);
    assert_eq!(titles(&workspace.project, Some(b)), ["B original", "Zebra"]);
    assert_eq!(project_bookmarks(&workspace.project).count(), 1);

    add(&mut workspace, Some(a), "A PDF", ReferenceTarget::Item(pdf));
    let organization = workspace.project.organization_state.as_mut().unwrap();
    organization.move_bookmark(z, 1).unwrap();
    let reopened: Project =
        serde_json::from_str(&serde_json::to_string(&workspace.project).unwrap()).unwrap();
    assert_eq!(titles(&reopened, Some(a)), ["A PDF", "Zebra"]);
    assert_eq!(titles(&reopened, Some(b)), ["B original", "Zebra"]);
    assert_eq!(titles(&reopened, None), ["Project row"]);
}

#[test]
fn qrb_t04_stale_targets_and_opener_refusal() {
    let path = std::env::temp_dir().join(format!("scribbler-qrb-{}", Uuid::new_v4()));
    std::fs::write(&path, b"fixture").unwrap();
    let url = url::Url::from_file_path(&path).unwrap();
    let path_display = path.display().to_string();
    std::fs::remove_file(&path).unwrap();
    let error = open_external_with(url.as_str(), |_| {
        panic!("missing file reached system opener")
    })
    .unwrap();
    assert_eq!(error.title, "Bookmark not found.");
    assert!(error.details.contains(&path_display));
    let (mut workspace, [a, b, _]) = fixture();
    add(
        &mut workspace,
        Some(a),
        "Deleted item",
        ReferenceTarget::Item(b),
    );
    assert!(workspace.project.trash(&[b]));
    assert!(workspace.project.purge_trash_items(&[b]));
    let ctx = egui::Context::default();
    let mut panels = ReferencePanels::default();
    show_bookmarks(&mut panels, &workspace, a);
    let _ = draw(&ctx, &mut panels, &mut workspace, vec![], 1.0);
    let output = draw(&ctx, &mut panels, &mut workspace, vec![], 1.01);
    let pos = label_center(&output, "Deleted item").unwrap();
    for (time, pressed) in [(1.1, true), (1.11, false), (1.2, true), (1.21, false)] {
        let _ = draw(
            &ctx,
            &mut panels,
            &mut workspace,
            click_events(pos, pressed),
            time,
        );
    }
    let error = panels.panels[0].document_bookmarks.error.as_ref().unwrap();
    assert_eq!(error.title, "Bookmark not found.");
    assert!(error.details.contains("Deleted item"));
    assert_eq!(panels.open_items().collect::<Vec<_>>(), [a]);
    let error = open_external_with("https://example.com", |_| Err("declined".into())).unwrap();
    assert_eq!(error.title, "Could not open bookmark URL.");
    assert!(error.details.contains("declined"));
}

#[test]
fn qrb_t05_bookmark_layout_close_reopen_and_session_round_trip() {
    let (mut workspace, [a, _, _]) = fixture();
    let ctx = egui::Context::default();
    let mut panels = ReferencePanels::default();
    show_bookmarks(&mut panels, &workspace, a);
    let layout = ReferencePanelLayout {
        mode: ReferencePanelMode::Bookmarks,
        orientation: ReferencePanelOrientation::Stacked,
        divider_percent: 42,
        ..Default::default()
    };
    panels.panels[0].layout = Some(layout);
    let _ = draw(&ctx, &mut panels, &mut workspace, vec![], 1.0);
    panels.panels.clear();
    assert!(panels.open(&workspace.project, &[a]));
    assert_eq!(panels.panels[0].layout, Some(layout));
    let session = panels.session(&workspace.project, true);
    let decoded: ReferencePanelSession =
        serde_json::from_str(&serde_json::to_string(&session).unwrap()).unwrap();
    panels.load(&workspace.project, decoded, true);
    assert_eq!(panels.open_items().collect::<Vec<_>>(), [a]);
    assert_eq!(panels.panels[0].layout, Some(layout));
    assert_eq!(panels.panels[0].document_bookmarks.selected, None);
}

fn click_label(
    ctx: &egui::Context,
    panels: &mut ReferencePanels,
    workspace: &mut Workspace,
    label: &str,
    time: f64,
) -> egui::FullOutput {
    let output = draw(ctx, panels, workspace, vec![], time);
    let pos = label_center(&output, label).unwrap_or_else(|| panic!("Missing {label:?}"));
    draw(ctx, panels, workspace, click_events(pos, true), time + 0.01);
    draw(
        ctx,
        panels,
        workspace,
        click_events(pos, false),
        time + 0.02,
    )
}

struct Loopback(std::net::TcpListener);

impl Loopback {
    fn new() -> Self {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        Self(listener)
    }

    fn address(&self) -> String {
        format!("http://{}/", self.0.local_addr().unwrap())
    }

    fn assert_idle(&self) {
        std::thread::sleep(std::time::Duration::from_millis(120));
        assert_eq!(
            self.0.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "Unexpected request for {}",
            self.address()
        );
    }

    fn respond(&self) {
        use std::{
            io::{Read, Write},
            time::{Duration, Instant},
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match self.0.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        Instant::now() < deadline,
                        "No request for {}",
                        self.address()
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("{error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert!(socket.read(&mut [0; 2048]).unwrap() > 0);
        let body = "<html><body>Quick Reference fixture</body></html>";
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }
}

#[test]
fn qbp_t01_document_bookmark_single_click_selects_without_loading() {
    let (mut workspace, [a, b, _]) = fixture();
    let endpoint = Loopback::new();
    let mut rows = Vec::new();
    for (label, target) in [
        (
            "Web bookmark",
            ReferenceTarget::External(endpoint.address()),
        ),
        (
            "Local bookmark",
            ReferenceTarget::External("file:///tmp/reference.txt".into()),
        ),
        ("Document bookmark", ReferenceTarget::Item(b)),
    ] {
        rows.push((label, add(&mut workspace, Some(a), label, target)));
    }
    for automatic in [false, true] {
        workspace.preferences.automatically_load_bookmark_web_pages = automatic;
        let ctx = egui::Context::default();
        let mut panels = ReferencePanels::default();
        show_bookmarks(&mut panels, &workspace, a);
        draw(&ctx, &mut panels, &mut workspace, vec![], 0.1);
        for (index, &(label, id)) in rows.iter().enumerate() {
            let output = click_label(&ctx, &mut panels, &mut workspace, label, 1.0 + index as f64);
            assert_eq!(panels.panels[0].document_bookmarks.selected, Some(id));
            assert_eq!(panels.open_items().collect::<Vec<_>>(), [a]);
            assert!(label_center(&output, "Load Web Page").is_none());
            assert!(label_center(&output, "Loading…").is_none());
        }
        endpoint.assert_idle();
    }
}

#[test]
fn qbp_t02_space_uses_quick_look_route() {
    let (mut workspace, [a, b, _]) = fixture();
    add(
        &mut workspace,
        Some(a),
        "Space bookmark",
        ReferenceTarget::Item(b),
    );
    let ctx = egui::Context::default();
    let mut panels = ReferencePanels::default();
    show_bookmarks(&mut panels, &workspace, a);
    draw(&ctx, &mut panels, &mut workspace, vec![], 0.1);
    click_label(&ctx, &mut panels, &mut workspace, "Space bookmark", 1.0);
    let key = egui::Event::Key {
        key: egui::Key::Space,
        physical_key: Some(egui::Key::Space),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    draw(&ctx, &mut panels, &mut workspace, vec![key], 1.1);
    assert_eq!(panels.open_items().collect::<Vec<_>>(), [a, b]);
    assert_eq!(
        quick_look_target(
            &workspace.project,
            &ReferenceTarget::External("https://example.com".into())
        ),
        None
    );

    let path = std::env::temp_dir().join(format!("scribbler-qbp-{}.txt", Uuid::new_v4()));
    let target = ReferenceTarget::External(url::Url::from_file_path(&path).unwrap().into());
    assert_eq!(quick_look_target(&workspace.project, &target), None);
    #[cfg(target_os = "macos")]
    {
        std::fs::write(&path, "Quick Look fixture").unwrap();
        assert_eq!(
            quick_look_target(&workspace.project, &target),
            Some(QuickLookTarget::File(path.clone()))
        );
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn qbp_t03_sidebar_retargets_body_and_gates_each_web_target() {
    let (mut workspace, [a, _, _]) = fixture();
    let first = Loopback::new();
    let second = Loopback::new();
    let first_target = ReferenceTarget::External(first.address());
    let second_target = ReferenceTarget::External(second.address());
    add(&mut workspace, None, "Web one", first_target.clone());
    add(&mut workspace, None, "Web two", second_target.clone());
    let file = std::env::temp_dir().join(format!("scribbler-qbp-{}.txt", Uuid::new_v4()));
    std::fs::write(&file, "Local preview marker").unwrap();
    add(
        &mut workspace,
        None,
        "Local text",
        ReferenceTarget::External(url::Url::from_file_path(&file).unwrap().into()),
    );
    add(
        &mut workspace,
        None,
        "Sidebar draft",
        ReferenceTarget::Item(a),
    );

    let ctx = egui::Context::default();
    let mut panels = ReferencePanels::default();
    panels.show_target(Some(first_target.clone()));
    show_bookmarks(&mut panels, &workspace, a);
    panels.panels[1].layout.as_mut().unwrap().bookmarks = true;
    let receiving = panels.panels[1].viewport;
    draw(&ctx, &mut panels, &mut workspace, vec![], 0.1);
    click_label(&ctx, &mut panels, &mut workspace, "Web one", 1.0);
    assert_eq!(panels.panels.len(), 1);
    assert_eq!(panels.panels[0].viewport, receiving);
    assert_eq!(panels.panels[0].target, Some(first_target.clone()));
    let output = click_label(&ctx, &mut panels, &mut workspace, "Web two", 2.0);
    assert_eq!(panels.panels[0].target, Some(second_target));
    assert_eq!(panels.panels[0].external_title, "Web two");
    assert!(label_center(&output, "Load Web Page").is_some());
    first.assert_idle();
    second.assert_idle();
    click_label(&ctx, &mut panels, &mut workspace, "Load Web Page", 3.0);
    second.respond();
    assert!(!workspace.preferences.automatically_load_bookmark_web_pages);
    first.assert_idle();

    workspace.preferences.automatically_load_bookmark_web_pages = true;
    click_label(&ctx, &mut panels, &mut workspace, "Web one", 4.0);
    first.respond();
    let output = click_label(&ctx, &mut panels, &mut workspace, "Local text", 5.0);
    assert!(label_center(&output, "Local preview marker").is_some());
    #[cfg(target_os = "macos")]
    assert!(label_center(&output, "Quick Look").is_some());
    click_label(&ctx, &mut panels, &mut workspace, "Sidebar draft", 6.0);
    assert_eq!(panels.open_items().collect::<Vec<_>>(), [a]);
    assert_eq!(panels.panels[0].viewport, receiving);
    assert_eq!(
        panels.panels[0].layout.unwrap().mode,
        ReferencePanelMode::Bookmarks
    );
    std::fs::remove_file(file).unwrap();
}

#[test]
fn qbp_t04_restored_external_uses_current_preference_and_saved_geometry() {
    use scribbler::preferences::ReferencePanelGeometry;

    let (mut workspace, _) = fixture();
    let endpoint = Loopback::new();
    let address = endpoint.address();
    let row = add(
        &mut workspace,
        None,
        "Restored web",
        ReferenceTarget::External(address.clone()),
    );
    let missing = std::env::temp_dir().join(format!("scribbler-qbp-missing-{}.txt", Uuid::new_v4()));
    add(
        &mut workspace,
        None,
        "Missing file",
        ReferenceTarget::External(url::Url::from_file_path(missing).unwrap().into()),
    );
    let unavailable = Loopback::new();
    let unavailable_address = unavailable.address();
    drop(unavailable);
    add(
        &mut workspace,
        None,
        "Unavailable web",
        ReferenceTarget::External(unavailable_address),
    );
    let mut panels = ReferencePanels::default();
    panels.open_project_bookmarks(&workspace.project, ReferencePanelOrientation::SideBySide);
    let geometry = ReferencePanelGeometry {
        position: [10, 40],
        size: [700, 520],
    };
    panels.panels[0].observed_geometry = Some(geometry);
    let saved = panels.session(&workspace.project, true);
    assert!(
        panels
            .session(&workspace.project, false)
            .external
            .is_empty()
    );
    assert_eq!(saved.external[0].address, address);
    let saved = serde_json::to_string(&saved).unwrap();
    for automatic in [false, true] {
        workspace.preferences.automatically_load_bookmark_web_pages = automatic;
        panels.load(
            &workspace.project,
            serde_json::from_str(&saved).unwrap(),
            true,
        );
        assert_eq!(panels.panels[0].observed_geometry, Some(geometry));
        assert_eq!(panels.panels[0].external_title, "Restored web");
        assert_eq!(panels.panels[0].bookmark, Some(row));
        assert!(!panels.panels[0].focus_requested);
        let ctx = egui::Context::default();
        draw(&ctx, &mut panels, &mut workspace, vec![], 0.1);
        let output = draw(&ctx, &mut panels, &mut workspace, vec![], 0.11);
        assert_eq!(label_center(&output, "Load Web Page").is_none(), automatic);
        if automatic {
            endpoint.respond();
        } else {
            endpoint.assert_idle();
            let output = click_label(&ctx, &mut panels, &mut workspace, "Missing file", 1.0);
            assert!(label_center(&output, "File Not Found").is_some());
            click_label(&ctx, &mut panels, &mut workspace, "Unavailable web", 2.0);
            let mut output = click_label(&ctx, &mut panels, &mut workspace, "Load Web Page", 3.0);
            let start = std::time::Instant::now();
            while label_center(&output, "Failed to Load Web Archive").is_none() {
                let elapsed = start.elapsed();
                assert!(
                    elapsed < std::time::Duration::from_secs(5),
                    "No web failure message"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
                output = draw(
                    &ctx,
                    &mut panels,
                    &mut workspace,
                    vec![],
                    3.1 + elapsed.as_secs_f64(),
                );
            }
            assert!(label_center(&output, "Load Web Page").is_none());
        }
    }
}
