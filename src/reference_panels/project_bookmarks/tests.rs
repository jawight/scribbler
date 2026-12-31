use super::*;
use crate::reference_panels::ReferencePanels;

fn add(project: &mut Project, title: &str, target: ReferenceTarget) -> Bookmark {
    insert(project, title.into(), target, None, Vec::new()).unwrap()
}

fn order(project: &Project) -> Vec<Uuid> {
    rows(project).map(|row| row.id).collect()
}

fn named_item(project: &mut Project, parent: Uuid, name: &str, kind: Kind) -> Uuid {
    let item = Item::new(name, kind);
    let id = item.id;
    assert!(project.insert(item, parent, None));
    id
}

struct FixtureDir(std::path::PathBuf);

impl FixtureDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-qpm-{}", Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Harness {
    workspace: Workspace,
    panels: ReferencePanels,
    ctx: egui::Context,
    elapsed: f64,
}

impl Harness {
    fn new(project: Project) -> Self {
        let mut workspace = Workspace::blank();
        workspace.project = project;
        let mut panels = ReferencePanels::default();
        panels.open_project_bookmarks(&workspace.project, Default::default());
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut harness = Self {
            workspace,
            panels,
            ctx,
            elapsed: 0.0,
        };
        harness.draw(Vec::new());
        harness
    }

    fn draw(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.elapsed += 0.05;
        self.ctx.run_ui(
            egui::RawInput {
                events,
                time: Some(self.elapsed),
                ..Default::default()
            },
            |ui| {
                self.panels.draw(ui.ctx(), &mut self.workspace, true);
            },
        )
    }

    fn click(&mut self, title: &str) {
        let output = self.draw(Vec::new());
        let nodes = output.platform_output.accesskit_update.unwrap().nodes;
        let node = nodes
            .iter()
            .find(|(_, node)| node.label() == Some(title))
            .unwrap_or_else(|| {
                panic!(
                    "Missing {title:?}; available {:?}",
                    nodes
                        .iter()
                        .filter_map(|(_, node)| node.label())
                        .collect::<Vec<_>>()
                )
            })
            .0;
        self.draw(vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_node: node,
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        )]);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.draw(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        self.draw(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers,
        }]);
    }

    fn sidebar(&mut self) -> &mut Sidebar {
        &mut self.panels.panels[0].project_bookmarks
    }

    fn target(&self) -> Option<&ReferenceTarget> {
        self.panels.panels[0].target.as_ref()
    }

    fn pointer(&mut self, title: &str, button: egui::PointerButton) {
        let output = self.draw(Vec::new());
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| {
                let egui::Shape::Text(text) = &shape.shape else {
                    return None;
                };
                (text.galley.job.text == title)
                    .then(|| text.pos + text.galley.rect.center().to_vec2())
            })
            .unwrap_or_else(|| panic!("Missing rendered label {title}"));
        for pressed in [true, false] {
            self.draw(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
    }
}

#[test]
fn qpm_t01_creation_prompt_nested_append_fallback_and_cancel() {
    let mut project = Project::new("QPM");
    let research = destination(&project, None).unwrap();
    let folder = named_item(&mut project, research, "Nested", Kind::Folder);
    let sibling = named_item(&mut project, folder, "Nested document", Kind::Text);
    let outside = project.items[0].children[0].id;
    let first = add(
        &mut project,
        "Nested document",
        ReferenceTarget::Item(sibling),
    );
    let second = add(
        &mut project,
        "Outside document",
        ReferenceTarget::Item(outside),
    );
    let link = add(
        &mut project,
        "Web link",
        ReferenceTarget::External("https://example.test".into()),
    );
    let mut harness = Harness::new(project);
    harness.click("Create Bookmarked Document");
    assert!(
        matches!(harness.sidebar().add, Some(Add::Document { folder, .. }) if folder == research)
    );
    harness.click("Add");
    let Some(ReferenceTarget::Item(created)) = harness.target().cloned() else {
        panic!("new item not displayed")
    };
    let project = &harness.workspace.project;
    assert_eq!(
        project
            .get(folder)
            .unwrap()
            .children
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        [sibling, created]
    );
    let new = order(project)[1];
    assert_eq!(order(project), [first.id, new, second.id, link.id]);
    assert_eq!(harness.sidebar().selected, Some(vec![new]));
    assert!(harness.panels.panels[0].focus_title);

    harness.click("Outside document");
    harness.click("Create Bookmarked Document");
    harness.click("Do not ask again");
    harness.click("Add");
    let project = &harness.workspace.project;
    assert_eq!(project.get(research).unwrap().children.len(), 2);
    assert_eq!(order(project)[2], second.id);
    assert_eq!(order(project)[4], link.id);
    let org = project.organization_state.as_ref().unwrap();
    assert_eq!(org.project_bookmark_folder, Some(research));
    assert!(org.skip_project_bookmark_folder_prompt);

    harness
        .workspace
        .project
        .organization_state
        .as_mut()
        .unwrap()
        .project_bookmark_folder = Some(Uuid::new_v4());
    harness.sidebar().selected = Some(Vec::new());
    harness.click("Create Bookmarked Document");
    assert!(harness.sidebar().add.is_none());
    let project = &harness.workspace.project;
    let appended = rows(project).last().unwrap();
    assert_eq!(
        appended.target,
        ReferenceTarget::Item(project.get(research).unwrap().children.last().unwrap().id)
    );

    harness.click("Bookmark Actions");
    harness.click("Ask Every Time");
    let before_cancel = harness.workspace.project.clone();
    harness.click("Create Bookmarked Document");
    harness.click("Cancel");
    assert_eq!(harness.workspace.project, before_cancel);
    assert!(harness.sidebar().add.is_none());
}

#[test]
fn qpm_t02_inline_and_context_rename_preserve_identity() {
    let mut project = Project::new("QPM");
    let item = project.items[0].children[0].id;
    let internal = add(&mut project, "Internal row", ReferenceTarget::Item(item));
    let target = ReferenceTarget::External("https://example.test/reference".into());
    let external = add(&mut project, "External row", target.clone());
    let mut harness = Harness::new(project);

    for _ in 0..2 {
        harness.pointer("Internal row", egui::PointerButton::Primary);
    }
    assert!(
        harness.sidebar().rename.is_some(),
        "double click should enter inline edit"
    );
    harness.draw(Vec::new());
    harness.key(Key::Escape, Modifiers::NONE);
    assert!(harness.sidebar().rename.is_none());
    assert_eq!(
        harness.workspace.project.get(item).unwrap().title,
        "Untitled"
    );

    harness.click("Bookmark Actions");
    harness.click("Rename Document");
    harness.sidebar().rename.as_mut().unwrap().1 = "Renamed".into();
    harness.draw(Vec::new());
    harness.key(Key::Enter, Modifiers::NONE);
    assert_eq!(
        harness.workspace.project.get(item).unwrap().title,
        "Renamed"
    );
    assert_eq!(
        rows(&harness.workspace.project).next().unwrap().id,
        internal.id
    );
    let output = harness.draw(Vec::new());
    assert!(
        output
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Renamed"))
    );

    harness.click("External row");
    harness.click("Bookmark Actions");
    harness.click("Edit Bookmark");
    harness.sidebar().rename.as_mut().unwrap().1 = "   ".into();
    harness.draw(Vec::new());
    harness.key(Key::Enter, Modifiers::NONE);
    assert_eq!(
        rows(&harness.workspace.project).last().unwrap().title,
        "External row"
    );

    harness.click("Bookmark Actions");
    harness.click("Edit Bookmark");
    harness.sidebar().rename.as_mut().unwrap().1 = "Renamed".into();
    harness.draw(Vec::new());
    harness.key(Key::Enter, Modifiers::NONE);
    let renamed = rows(&harness.workspace.project).last().unwrap();
    assert_eq!(
        (renamed.id, renamed.title.as_str(), &renamed.target),
        (external.id, "Renamed", &target)
    );
    assert_eq!(harness.panels.panels[0].external_title, "Renamed");

    harness.sidebar().selected = Some(vec![internal.id, external.id]);
    harness.click("Bookmark Actions");
    harness.click("Rename Document");
    assert!(harness.sidebar().rename.is_none());
}

#[test]
fn qpm_t03_drops_dedup_reorder_and_persist() {
    let mut workspace = Workspace::blank();
    let project = &mut workspace.project;
    let research = destination(project, None).unwrap();
    let binder = named_item(project, research, "Binder document", Kind::Text);
    let a = add(
        project,
        "Original",
        ReferenceTarget::External("https://example.test/a".into()),
    );
    let b = add(
        project,
        "Second",
        ReferenceTarget::External("https://example.test/b".into()),
    );
    let ctx = egui::Context::default();
    let mut sidebar = Sidebar::default();
    let pos = egui::pos2(20.0, 20.0);
    let drop = BookmarkDrop::Items(std::sync::Arc::new(crate::BinderDrag {
        source: egui::ViewportId::ROOT,
        ids: vec![binder, binder],
    }));
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        let rect = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(300.0, 300.0));
        let change = sidebar.accept_drops(ui, &mut workspace, rect, &[30.0, 50.0], Some(&(pos, drop.clone())), true);
        assert!(matches!(change, Some(Change::Show(row, false)) if row.target == ReferenceTarget::Item(binder)));
        let project = workspace.project.id;
        let reorder = |owner| BookmarkDrop::Bookmark(std::sync::Arc::new(BookmarkDrag {
            project, owner, row: a.clone(),
        }));
        let end = egui::pos2(20.0, 85.0);
        let positions = [30.0, 50.0, 70.0];
        let before = order(&workspace.project);
        let foreign = reorder(egui::ViewportId::from_hash_of("separate project copy"));
        assert!(sidebar.accept_drops(ui, &mut workspace, rect, &positions, Some(&(end, foreign)), true).is_none());
        assert_eq!(order(&workspace.project), before);
        sidebar.accept_drops(ui, &mut workspace, rect, &positions, Some(&(end, reorder(egui::ViewportId::ROOT))), true);
    });
    let binder_row = rows(&workspace.project).next().unwrap().id;
    assert_eq!(order(&workspace.project), [binder_row, b.id, a.id]);

    let temp = FixtureDir::new();
    let path = temp.0.join("test file.txt");
    std::fs::write(&path, "local contents").unwrap();
    let drop_input = |file| egui::RawInput {
        events: vec![egui::Event::PointerMoved(pos)],
        dropped_files: vec![file],
        ..Default::default()
    };
    let files = [
        (
            egui::DroppedFile {
                path: Some(path.clone()),
                ..Default::default()
            },
            "test file.txt",
        ),
        (
            egui::DroppedFile {
                mime: "text/uri-list".into(),
                name: "Marked".into(),
                bytes: Some(std::sync::Arc::from(&b"https://example.test/marked"[..])),
                ..Default::default()
            },
            "Marked",
        ),
        (
            egui::DroppedFile {
                mime: "text/uri-list".into(),
                bytes: Some(std::sync::Arc::from(&b"https://example.test/untitled"[..])),
                ..Default::default()
            },
            "Link",
        ),
    ];
    for (file, name) in files {
        let _ = ctx.run_ui(drop_input(file), |ui| {
            let change =
                sidebar.accept_drops(ui, &mut workspace, egui::Rect::EVERYTHING, &[], None, false);
            assert!(matches!(change, Some(Change::Show(row, false)) if row.title == name));
        });
    }
    let before = order(&workspace.project);
    let _ = ctx.run_ui(
        drop_input(egui::DroppedFile {
            mime: "text/plain".into(),
            bytes: Some(std::sync::Arc::from(&b"https://example.test/plain"[..])),
            ..Default::default()
        }),
        |ui| {
            assert!(
                sidebar
                    .accept_drops(ui, &mut workspace, egui::Rect::EVERYTHING, &[], None, false)
                    .is_none()
            );
        },
    );
    assert_eq!(order(&workspace.project), before);
    let saved_path = temp.0.join("Project.scribbler");
    workspace.project.write(&saved_path).unwrap();
    let reloaded = Project::read(&saved_path).unwrap();
    assert_eq!(order(&reloaded), before);
}

#[test]
fn qpm_t04_remove_select_retarget_preserve_unresolved_and_clear() {
    let mut project = Project::new("QPM");
    let temp = FixtureDir::new();
    let path = temp.0.join("test file.txt");
    std::fs::write(&path, "survives bookmark deletion").unwrap();
    let (file_title, file_target) = file_bookmark(&path).unwrap();
    let first_item = project.items[0].children[0].id;
    let first = add(&mut project, "First", ReferenceTarget::Item(first_item));
    let middle = add(&mut project, &file_title, file_target.clone());
    let unresolved = add(
        &mut project,
        "Unavailable",
        ReferenceTarget::Item(Uuid::new_v4()),
    );
    let last = add(
        &mut project,
        "Last link",
        ReferenceTarget::External("https://example.test/last".into()),
    );
    let mut harness = Harness::new(project);

    harness.click("Last link");
    assert_eq!(harness.target(), Some(&last.target));
    harness.click("−");
    assert_eq!(harness.target(), Some(&last.target));
    assert_eq!(harness.sidebar().selected, Some(vec![unresolved.id]));

    harness.click(&file_title);
    assert_eq!(harness.target(), Some(&file_target));
    harness.click("−");
    assert_eq!(harness.target(), Some(&file_target));
    assert_eq!(harness.sidebar().selected, Some(vec![unresolved.id]));
    assert_eq!(order(&harness.workspace.project), [first.id, unresolved.id]);
    assert!(path.is_file());

    harness.pointer("Unavailable", egui::PointerButton::Secondary);
    harness.click("Delete Selected Bookmark");
    assert_eq!(order(&harness.workspace.project), [first.id]);
    assert_eq!(harness.target(), Some(&ReferenceTarget::Item(first_item)));

    harness.click("First");
    harness.key(Key::Delete, Modifiers::COMMAND);
    assert_eq!(harness.target(), None);
    assert!(order(&harness.workspace.project).is_empty());
    assert!(harness.workspace.project.get(first_item).is_some());
    assert!(rows(&harness.workspace.project).all(|row| row.id != middle.id));

    let only = add(
        &mut harness.workspace.project,
        "Only bookmark",
        ReferenceTarget::Item(first_item),
    );
    harness.click("Only bookmark");
    assert_eq!(harness.sidebar().selected, Some(vec![only.id]));
    harness.click("−");
    assert_eq!(harness.target(), None);
    assert!(harness.workspace.project.get(first_item).is_some());
}

#[test]
fn qpm_t05_project_sort_route_unavailable() {
    let mut project = Project::new("QPM");
    let item = project.items[0].children[0].id;
    let first = add(&mut project, "Z", ReferenceTarget::Item(item));
    let second = add(
        &mut project,
        "A",
        ReferenceTarget::External("https://example.test".into()),
    );
    let mut harness = Harness::new(project);
    harness.click("Bookmark Actions");
    let output = harness.draw(Vec::new());
    let nodes = output.platform_output.accesskit_update.unwrap().nodes;
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Add External Bookmark"))
    );
    assert!(nodes.iter().all(|(_, node)| node.label() != Some("Sort")));
    assert_eq!(order(&harness.workspace.project), [first.id, second.id]);
    assert_eq!(harness.target(), Some(&ReferenceTarget::Item(item)));
}
