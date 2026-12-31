use super::{tests::TestDirectory, *};
use egui::{Event, Pos2, Rect, Shape, pos2};
use scribbler::{
    project::Snapshot,
    rich_text::{AnnotationKind, RichText},
};

struct Documents {
    workspace: Workspace,
    ctx: egui::Context,
    output: egui::FullOutput,
    time: f64,
    width: f32,
}

impl Documents {
    fn new(mut workspace: Workspace) -> Self {
        workspace.preferences.snapshot_sound = false;
        workspace.preferences.snapshot_notifications = false;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut app = Self {
            workspace,
            ctx,
            output: Default::default(),
            time: 0.0,
            width: 1600.0,
        };
        app.frame(Vec::new());
        app
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.02;
        self.output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(self.width, 700.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| {
                self.workspace.toolbar(ui);
                let mut capture = std::mem::take(&mut self.workspace.snapshot_capture);
                capture.draw_feedback(ui.ctx(), &mut self.workspace);
                self.workspace.snapshot_capture = capture;
            },
        );
    }

    fn position(&self, label: &str) -> Option<Pos2> {
        fn find(shape: &Shape, label: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
                _ => None,
            }
        }
        self.output
            .shapes
            .iter()
            .find_map(|shape| find(&shape.shape, label))
    }

    fn click(&mut self, label: &str) {
        let pos = self
            .position(label)
            .or_else(|| crate::toolbar_icons::control_position(&self.output, label))
            .unwrap_or_else(|| panic!("missing label {label:?}"));
        for pressed in [true, false] {
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        self.frame(Vec::new());
    }

    fn select(&mut self, ids: &[Uuid]) {
        let visible: Vec<_> = crate::walk(&self.workspace.project.items)
            .into_iter()
            .map(|item| item.id)
            .collect();
        for (index, &id) in ids.iter().enumerate() {
            let modifiers = if index == 0 {
                Modifiers::NONE
            } else {
                Modifiers::COMMAND
            };
            self.workspace.select_binder_row(id, modifiers, &visible);
        }
        self.frame(Vec::new());
    }

    fn ordinary(&mut self) {
        self.click("Documents");
        self.click("Take Snapshot");
    }

    fn titled(&mut self, title: Option<&str>) {
        self.click("Documents");
        self.click("Take Snapshot with Title…");
        if let Some(title) = title {
            self.frame(vec![Event::Text(title.to_owned())]);
            self.click("Take Snapshot");
        } else {
            self.click("Cancel");
        }
    }

    fn history(&self, id: Uuid) -> &[Snapshot] {
        &self.workspace.project.get(id).unwrap().text_snapshots
    }
}

fn item(title: &str, kind: Kind, text: &str) -> Item {
    let mut item = Item::new(title, kind);
    item.text = text.to_owned();
    item
}

fn documents(items: impl IntoIterator<Item = Item>) -> Documents {
    let mut workspace = Workspace::blank();
    workspace.project.items[0].children.extend(items);
    Documents::new(workspace)
}

fn folder() -> (Documents, Uuid, Uuid, Uuid) {
    let mut folder = item("Folder", Kind::Folder, "Folder introduction");
    let first = item("First child", Kind::Text, "First child body");
    let second = item("Second child", Kind::Text, "Second child body");
    let ids = (folder.id, first.id, second.id);
    folder.children.extend([first, second]);
    (documents([folder]), ids.0, ids.1, ids.2)
}

#[test]
fn snapshot_commands_are_in_documents_menu_without_toolbar_duplicates() {
    let (mut app, folder, _, _) = folder();
    app.select(&[folder]);
    assert!(app.position("Snapshot").is_none());
    assert!(app.position("Titled Snapshot…").is_none());
    app.ordinary();
    assert_eq!(app.history(folder).len(), 1);
    assert!(app.position("Snapshot title").is_none());

    app.click("Documents");
    app.click("Take Snapshot with Title…");
    assert_eq!(app.history(folder).len(), 1);
    assert!(app.position("Snapshot title").is_some());
    app.frame(vec![Event::Text("Before revision".into())]);
    app.click("Take Snapshot");
    assert_eq!(app.history(folder).len(), 2);
    assert_eq!(app.history(folder)[1].title, "Before revision");
}

#[test]
fn toolbar_search_icon_opens_quick_search_and_edit_contains_find() {
    let mut app = documents([item("Navigation example", Kind::Text, "Body")]);
    let series = app.position("Series").unwrap();
    let search = crate::toolbar_icons::control_position(&app.output, "Quick Search…").unwrap();
    assert!(search.x > series.x && (search.y - series.y).abs() < 3.0);
    assert!(app.position(&app.workspace.project.title).is_none());

    for width in [1600.0, 400.0] {
        app.width = width;
        app.frame(Vec::new());
        let binder = crate::toolbar_icons::control_position(&app.output, "Show Binder").unwrap();
        let first_view = app.position("Combined Editor").unwrap();
        assert!(binder.x < first_view.x && (binder.y - first_view.y).abs() < 3.0);
        app.click("Show Binder");
        assert!(!app.workspace.binder_visible);
        app.click("Show Binder");
        assert!(app.workspace.binder_visible);
    }

    let first_view = app.position("Combined Editor").unwrap();
    let search = crate::toolbar_icons::control_position(&app.output, "Quick Search…").unwrap();
    assert!(search.y > first_view.y && (0.0..app.width).contains(&search.x));
    assert!(!app.workspace.binder_search_visible);
    assert!(app.position("Search").is_none());
    assert!(app.position("Quick Search…").is_none());
    assert!(crate::toolbar_icons::control_position(&app.output, "More Search Commands").is_none());
    app.click("Edit");
    assert!(app.position("Find…").is_some());
    assert!(app.position("Project Search").is_none());
    assert!(app.position("Quick Search…").is_none());
    app.click("Edit");
    app.click("Quick Search…");
    app.frame(vec![Event::Text("Navigation example".into())]);
    assert!(app.position("Navigation example").is_some());
    assert!(!app.workspace.binder_search_visible);
    assert!(app.workspace.search.query.is_empty());
}

#[test]
fn snapshots_a02_folder_selection_does_not_capture_children() {
    let (mut app, folder, first, second) = folder();
    app.select(&[folder]);
    app.ordinary();
    assert_eq!(app.history(folder).len(), 1);
    assert!(app.history(first).is_empty());
    assert!(app.history(second).is_empty());
}

#[test]
fn snapshots_a03_ordinary_preserves_each_selected_items_history_and_notes() {
    let mut first = item("First", Kind::Text, "First live body");
    let mut second = item("Second", Kind::Text, "Second live body");
    let mut third = item("Third", Kind::Text, "Third live body");
    let [a, b, c] = [first.id, second.id, third.id];
    for (item, prior, note) in [
        (&mut first, "Earlier first body", "First linked comment"),
        (&mut second, "Earlier second body", "Second linked comment"),
    ] {
        item.text_snapshots
            .push(Snapshot::new("Earlier", prior.to_owned()));
        let mut rich = RichText::default();
        assert!(
            rich.add_annotation(&item.text, 0..5, AnnotationKind::Comment, note)
                .is_some()
        );
        item.rich_text = Some(rich);
    }
    third.text_snapshots.push(Snapshot::new(
        "Third history",
        "Earlier third body".to_owned(),
    ));
    let earlier = [
        first.text_snapshots[0].clone(),
        second.text_snapshots[0].clone(),
    ];
    let untouched = third.text_snapshots.clone();
    let linked = [first.rich_text.clone(), second.rich_text.clone()];
    let mut app = documents([first, second, third]);
    let directory = TestDirectory::new();
    let path = directory.0.join("Batch.scribbler");
    assert!(app.workspace.save_project_at(path.clone(), false, false));
    app.select(&[a, b]);
    app.ordinary();
    let saved = Project::read(path).unwrap();
    for id in [a, b, c] {
        assert_eq!(app.history(id), saved.get(id).unwrap().text_snapshots);
    }
    for (index, (id, body)) in [(a, "First live body"), (b, "Second live body")]
        .into_iter()
        .enumerate()
    {
        let history = app.history(id);
        assert_eq!(history.len(), 2);
        assert_eq!(history[0], earlier[index]);
        assert_eq!(history[1].text, body);
        assert_eq!(history[1].rich_text, linked[index]);
        assert!(history[1].captured_at_unix.is_some());
    }
    assert_eq!(app.history(c), untouched);
}

#[test]
fn snapshots_a04_title_cancel_and_accept_apply_to_the_whole_selection() {
    let first = item("First", Kind::Text, "First body");
    let second = item("Second", Kind::Text, "Second body");
    let [a, b] = [first.id, second.id];
    let mut app = documents([first, second]);
    app.select(&[a, b]);
    app.titled(None);
    assert!(app.history(a).is_empty());
    assert!(app.history(b).is_empty());
    app.titled(Some("Before revision"));
    for (id, body) in [(a, "First body"), (b, "Second body")] {
        let [snapshot] = app.history(id) else {
            panic!("expected one snapshot")
        };
        assert_eq!(snapshot.title, "Before revision");
        assert_eq!(snapshot.text, body);
    }
}

#[test]
fn snapshots_a05_captures_folder_text_and_explicitly_selected_child() {
    let (mut app, folder, first, second) = folder();
    app.select(&[folder]);
    app.ordinary();
    assert_eq!(app.history(folder).len(), 1);
    assert_eq!(app.history(folder)[0].text, "Folder introduction");
    assert!(app.history(first).is_empty());
    assert!(app.history(second).is_empty());

    app.select(&[folder, first]);
    app.titled(Some("Selected items"));
    assert_eq!(app.history(folder).len(), 2);
    assert_eq!(app.history(first).len(), 1);
    for (id, body) in [(folder, "Folder introduction"), (first, "First child body")] {
        let snapshot = app.history(id).last().unwrap();
        assert_eq!(snapshot.title, "Selected items");
        assert_eq!(snapshot.text, body);
    }
    assert!(app.history(second).is_empty());
}

#[test]
fn snapshots_a06_mixed_selection_runs_both_commands_and_skips_textless_item() {
    let first = item("First", Kind::Text, "First body");
    let empty = item("Empty", Kind::Text, "");
    let sibling = item("Sibling", Kind::Text, "Sibling body");
    let [a, b, c] = [first.id, empty.id, sibling.id];
    let mut app = documents([first, empty, sibling]);
    app.workspace.preferences.snapshot_notifications = true;
    app.select(&[a, b]);

    app.ordinary();
    assert_eq!(app.history(a).len(), 1);
    assert!(app.position("Snapshot taken.").is_some());
    app.titled(Some("Mixed selection"));
    assert_eq!(app.history(a).len(), 2);
    assert_eq!(app.history(a)[1].title, "Mixed selection");
    assert!(app.position("Snapshot taken.").is_some());
    assert!(app.history(b).is_empty());
    assert!(app.history(c).is_empty());
}

#[test]
fn snapshots_r03_includes_subdocuments_added_to_selection() {
    let (mut app, folder, first, second) = folder();
    app.select(&[folder]);
    let selection = app.workspace.binder_snapshot_selection();
    app.workspace.select_binder_subdocuments(selection);
    app.frame(Vec::new());
    app.ordinary();
    for id in [folder, first, second] {
        assert_eq!(app.history(id).len(), 1);
    }
}

#[test]
fn snapshots_r01_editor_command_uses_active_item() {
    let (mut app, folder, first, second) = folder();
    app.select(&[folder, first]);
    app.workspace.open_in_pane(Some(second), true);
    app.workspace.opml_focused_editor = Some(true);
    app.frame(Vec::new());
    app.ordinary();
    assert!(app.history(folder).is_empty());
    assert!(app.history(first).is_empty());
    let [snapshot] = app.history(second) else {
        panic!("expected one snapshot")
    };
    assert_eq!(snapshot.text, "Second child body");
}
