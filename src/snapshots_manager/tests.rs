use super::*;
use eframe::egui::{Event, Pos2, Rect, Shape, pos2};
use scribbler::project::Kind;

#[test]
fn save_and_rebuild_refreshes_snapshot_search_and_preserves_source_on_failure() {
    let mut harness = Harness::new();
    let workspace = &mut harness.workspace;
    let document = harness.docs[0];
    let folder = std::env::temp_dir().join(format!("scribbler-reindex-{}", Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("Manuscript.scbr");
    let retained = folder.join("Retained.scbr");
    workspace.preferences.backup_on_manual_save = false;
    workspace.preferences.snapshot_on_save = true;
    assert!(workspace.save_project_at(path.clone(), false, false));
    let original = std::fs::read(&path).unwrap();
    let original_snapshots = workspace
        .project
        .get(document)
        .unwrap()
        .text_snapshots
        .clone();

    workspace.snapshots_manager.query = "Current text swims".into();
    workspace.snapshots_manager.refresh(&workspace.project);
    assert!(workspace.snapshots_manager.rows.is_empty());
    workspace.project.get_mut(document).unwrap().text = "New manuscript text".into();
    workspace.edited();

    std::fs::rename(&path, &retained).unwrap();
    assert!(!workspace.save_and_rebuild_search_indexes());
    assert_eq!(std::fs::read(&retained).unwrap(), original);
    assert!(!path.exists());
    assert!(workspace.dirty());
    assert!(workspace.snapshots_manager.rows.is_empty());
    let item = workspace.project.get(document).unwrap();
    assert_eq!(item.text, "New manuscript text");
    assert_eq!(item.text_snapshots, original_snapshots);

    std::fs::rename(&retained, &path).unwrap();
    assert!(workspace.save_and_rebuild_search_indexes());
    assert!(!workspace.dirty());
    let saved = Project::read(&path).unwrap();
    let item = saved.get(document).unwrap();
    assert_eq!(item.text, "New manuscript text");
    assert_eq!(item.text_snapshots.len(), original_snapshots.len() + 1);
    assert_eq!(
        &item.text_snapshots[..original_snapshots.len()],
        original_snapshots
    );
    let snapshot = item.text_snapshots.last().unwrap();
    assert_eq!(snapshot.text, "Current text swims");
    assert_eq!(
        workspace.snapshots_manager.rows,
        matching_rows(&saved, "Current text swims")
    );
    assert!(
        workspace
            .snapshots_manager
            .rows
            .iter()
            .any(|row| { row.document == document && row.snapshot == Some(snapshot.id) })
    );
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    std::fs::remove_dir_all(&folder).unwrap();
}

struct Harness {
    workspace: Workspace,
    ctx: egui::Context,
    output: egui::FullOutput,
    time: f64,
    docs: [Uuid; 2],
}

fn capture(item: &mut Item, title: &str, text: &str, epoch: u64) {
    let mut snapshot = Snapshot::new(title, text.into());
    snapshot.captured_at_unix = Some(epoch);
    item.text_snapshots.push(snapshot);
}

impl Harness {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        let mut first = Item::new("Harbor manuscript", Kind::Text);
        first.text = "Current text swims".into();
        capture(
            &mut first,
            "Before dawn",
            "The fox runs through chapter 42",
            1_700_000_000,
        );
        capture(
            &mut first,
            "Before dusk",
            "The fox walks through town",
            1_700_200_000,
        );
        let mut second = Item::new("Mountain manuscript", Kind::Text);
        capture(&mut second, "Second outline", "Snow drifts", 1_700_400_000);
        let docs = [first.id, second.id];
        workspace.project.items[0].children.extend([first, second]);
        workspace.snapshots_manager.open();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(true);
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut harness = Self {
            workspace,
            ctx,
            output: Default::default(),
            time: 0.0,
            docs,
        };
        harness.frame(Vec::new(), Modifiers::NONE);
        harness.frame(Vec::new(), Modifiers::NONE);
        harness
    }

    fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        self.time += 0.02;
        self.output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1150.0, 790.0))),
                time: Some(self.time),
                events,
                modifiers,
                ..Default::default()
            },
            |ui| self.workspace.draw_snapshots_manager(ui.ctx()),
        );
    }

    fn position(&self, label: &str) -> Option<Pos2> {
        fn scan(shape: &Shape, label: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(text)
                    if text.galley.text() == label
                        || text
                            .galley
                            .text()
                            .trim_start()
                            .starts_with(&format!("{label}    ")) =>
                {
                    Some(text.visual_bounding_rect().center())
                }
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| scan(shape, label)),
                _ => None,
            }
        }
        self.output
            .shapes
            .iter()
            .find_map(|shape| scan(&shape.shape, label))
    }

    fn click(&mut self, label: &str, modifiers: Modifiers) {
        let point = self
            .position(label)
            .unwrap_or_else(|| panic!("missing label {label:?}"));
        self.click_at(point, modifiers);
    }

    fn click_at(&mut self, pos: Pos2, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ],
                modifiers,
            );
        }
        self.frame(Vec::new(), modifiers);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(
                vec![Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers,
                }],
                modifiers,
            );
        }
        self.frame(Vec::new(), modifiers);
    }

    fn enter_text(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.into())], Modifiers::NONE);
    }

    fn manager(&self) -> &Manager {
        &self.workspace.snapshots_manager
    }

    fn item_mut(&mut self, index: usize) -> &mut Item {
        self.workspace.project.get_mut(self.docs[index]).unwrap()
    }
}

#[test]
fn sm_t01_browse_and_refresh() {
    let mut app = Harness::new();
    let [first, second] = app.docs;
    let rows = &app.manager().rows;
    assert_eq!(
        rows.iter().map(|row| row.document).collect::<Vec<_>>(),
        [first, first, first, second, second]
    );
    assert_eq!(
        rows[1].saved(&app.workspace.project).unwrap().title,
        "Before dusk"
    );
    assert_eq!(
        rows[2].saved(&app.workspace.project).unwrap().title,
        "Before dawn"
    );
    app.click("Before dusk", Modifiers::NONE);
    assert!(app.position("The fox walks through town").is_some());
    app.click("Second outline", Modifiers::NONE);
    assert!(app.position("Snow drifts").is_some());
    assert!(app.position("The fox walks through town").is_none());

    capture(
        app.item_mut(0),
        "Revised draft",
        "New saved body",
        1_700_600_000,
    );
    assert!(app.position("Revised draft").is_none());
    app.click("Refresh", Modifiers::NONE);
    assert!(app.position("Revised draft").is_some());
    assert_eq!(
        app.manager().rows[1]
            .saved(&app.workspace.project)
            .unwrap()
            .title,
        "Revised draft"
    );
}

#[test]
fn sm_t02_search_phrase_pattern_and_date() {
    let mut app = Harness::new();
    let project = &app.workspace.project;
    let saved = |query| {
        matching_rows(project, query)
            .into_iter()
            .filter_map(|row| row.saved(project))
            .collect::<Vec<_>>()
    };
    assert_eq!(saved("bEFORE dAWN")[0].title, "Before dawn");
    assert_eq!(saved("mOUNTAIN MANUSCRIPT")[0].title, "Second outline");
    assert_eq!(saved("SNOW drifts")[0].title, "Second outline");
    #[cfg(target_os = "macos")]
    assert_eq!(saved("chapter [0-9]+")[0].title, "Before dawn");
    let timestamp = date(saved("Before dusk")[0]);
    assert_eq!(saved(&timestamp)[0].title, "Before dusk");
    assert!(saved("imaginary phrase").is_empty());
    assert!(saved("[").is_empty());

    app.click("Search snapshots", Modifiers::NONE);
    app.enter_text("sNOw dRIFTS");
    assert!(app.position("Second outline").is_some());
    assert!(app.position("Before dusk").is_none());
    app.key(Key::A, Modifiers::COMMAND);
    app.enter_text("unknown phrase");
    assert!(app.position("No matching snapshots.").is_some());
}

#[test]
fn sm_t03_rename_reveal_and_gate_comparison() {
    let mut app = Harness::new();
    capture(
        app.item_mut(0),
        "Third capture",
        "The fox rests through town",
        1_700_300_000,
    );
    app.click("Refresh", Modifiers::NONE);

    app.time += 1.0;
    app.click("Before dusk", Modifiers::NONE);
    app.click("Before dusk", Modifiers::NONE);
    assert!(app.manager().rename.is_some());
    app.key(Key::A, Modifiers::COMMAND);
    app.enter_text("Dusk revision");
    app.key(Key::Enter, Modifiers::NONE);
    assert!(app.position("Dusk revision").is_some());

    app.click("Before dawn", Modifiers::NONE);
    app.key(Key::Escape, Modifiers::NONE);
    assert!(app.manager().rename.is_some());
    app.key(Key::A, Modifiers::COMMAND);
    app.enter_text("Dawn revision");
    app.click("Snapshots Manager", Modifiers::NONE);
    assert!(app.position("Dawn revision").is_some());

    assert_eq!(compare_document(&app.manager().selected), Some(app.docs[0]));
    app.click("Reveal in Binder", Modifiers::NONE);
    assert_eq!(app.workspace.selected, Some(app.docs[0]));
    assert!(app.manager().open);
    assert_eq!(
        app.workspace.tree_reveal.as_ref().map(|(_, focus)| *focus),
        Some(false)
    );
    app.click("Mountain manuscript", Modifiers::NONE);
    assert_eq!(compare_document(&app.manager().selected), None);
    app.click("Reveal in Binder", Modifiers::NONE);
    assert_eq!(app.workspace.selected, Some(app.docs[1]));
    assert!(app.manager().open);

    app.click("Dusk revision", Modifiers::NONE);
    app.click("Dawn revision", Modifiers::COMMAND);
    assert_eq!(compare_document(&app.manager().selected), Some(app.docs[0]));
    app.click("Compare", Modifiers::NONE);
    assert!(app.position("Dawn revision vs. Dusk revision").is_some());
    app.click("Third capture", Modifiers::COMMAND);
    assert_eq!(compare_document(&app.manager().selected), None);
    app.click("Dawn revision", Modifiers::NONE);
    app.click("Second outline", Modifiers::COMMAND);
    assert_eq!(compare_document(&app.manager().selected), None);
}

#[test]
fn sm_t04_export_and_delete_selected_snapshots() -> io::Result<()> {
    let mut app = Harness::new();
    app.click("Before dusk", Modifiers::NONE);
    app.click("Before dawn", Modifiers::COMMAND);
    assert_eq!(app.manager().selected.len(), 2);
    app.click("Before dawn", Modifiers::COMMAND);
    assert_eq!(app.manager().selected.len(), 1);
    app.click("Second outline", Modifiers::SHIFT);
    assert_eq!(app.manager().selected, app.manager().rows[2..]);
    app.key(Key::A, Modifiers::COMMAND);
    assert_eq!(app.manager().selected, app.manager().rows);

    app.click("Before dusk", Modifiers::NONE);
    app.click("Export…", Modifiers::NONE);
    assert!(app.position("Filename").is_some());
    for format in SnapshotExportFormat::ALL {
        assert!(app.position(format.label()).is_some());
    }
    app.click("Plain Text (TXT)", Modifiers::NONE);
    app.click("Cancel", Modifiers::NONE);
    assert!(
        app.manager().prompt.is_none(),
        "single export prompt stayed open"
    );
    let root = std::env::temp_dir().join(format!("scribbler-snapshot-{}", Uuid::new_v4()));
    std::fs::create_dir(&root)?;
    let result = (|| -> io::Result<()> {
        let one = Export {
            rows: app.manager().snapshots(),
            name: "draft".into(),
            format: SnapshotExportFormat::Txt,
        };
        let approved = root.join("draft");
        let neighbor = root.join("draft.txt");
        std::fs::write(&neighbor, "Existing file")?;
        app.workspace
            .write_snapshot_export(&one, approved.clone())?;
        assert_eq!(std::fs::read_to_string(neighbor)?, "Existing file");
        assert_eq!(
            std::fs::read_to_string(approved)?,
            "The fox walks through town"
        );

        for (format, name, signature) in [
            (
                SnapshotExportFormat::Rtf,
                "draft.rtf",
                b"{\\rtf1".as_slice(),
            ),
            (SnapshotExportFormat::Docx, "draft.docx", b"PK".as_slice()),
            (SnapshotExportFormat::Fdx, "draft.fdx", b"<?xml".as_slice()),
        ] {
            let export = Export {
                format,
                rows: one.rows.clone(),
                name: "draft".into(),
            };
            let path = root.join(name);
            app.workspace.write_snapshot_export(&export, path.clone())?;
            assert!(std::fs::read(path)?.starts_with(signature));
        }

        app.click("Second outline", Modifiers::COMMAND);
        assert_eq!(app.manager().snapshots().len(), 2, "cross-document toggle");
        app.click("Export…", Modifiers::NONE);
        assert!(
            matches!(app.manager().prompt, Some(Prompt::Export(_))),
            "batch prompt failed to open"
        );
        assert!(app.position("Folder name").is_some());
        let batch = Export {
            rows: app.manager().snapshots(),
            name: "batch".into(),
            format: SnapshotExportFormat::Txt,
        };
        let batch_dir = root.join("batch");
        app.workspace
            .write_snapshot_export(&batch, batch_dir.clone())?;
        assert_eq!(
            std::fs::read_to_string(batch_dir.join("Second outline.txt"))?,
            "Snow drifts"
        );
        app.click("Cancel", Modifiers::NONE);
        Ok(())
    })();
    std::fs::remove_dir_all(root)?;
    result?;

    app.click("Harbor manuscript", Modifiers::COMMAND);
    app.key(Key::Backspace, Modifiers::COMMAND);
    assert!(app.position("Delete Snapshots?").is_some());
    app.click("Cancel", Modifiers::NONE);
    assert_eq!(app.manager().snapshots().len(), 2);
    assert_eq!(app.manager().selected.len(), 3);
    app.click("Delete…", Modifiers::NONE);
    app.click("Delete", Modifiers::NONE);
    assert_eq!(app.item_mut(0).text_snapshots.len(), 1);
    assert_eq!(app.item_mut(0).text_snapshots[0].title, "Before dawn");
    assert!(app.item_mut(1).text_snapshots.is_empty());
    Ok(())
}

#[test]
fn manager_rollback_uses_the_snapshot_owner() {
    let mut app = Harness::new();
    app.workspace.reveal_in_binder(app.docs[1]);
    app.click("Before dawn", Modifiers::NONE);
    app.click("Roll Back…", Modifiers::NONE);
    app.click("Cancel", Modifiers::NONE);
    assert_eq!(app.item_mut(0).text, "Current text swims");
    app.click("Roll Back…", Modifiers::NONE);
    app.click("Yes", Modifiers::NONE);
    assert_eq!(app.item_mut(0).text, "The fox runs through chapter 42");
    assert_eq!(app.item_mut(0).text_snapshots.len(), 3);
    assert_eq!(app.item_mut(0).text_snapshots[2].text, "Current text swims");
    assert_eq!(app.workspace.selected, Some(app.docs[1]));
}

#[test]
fn qrs_t04_manager_indexes_body_and_linked_comments() {
    use scribbler::rich_text::{AnnotationKind, RichText};
    let mut project = Project::new("History");
    let mut item = Item::new("Manuscript", Kind::Text);
    item.text = "Searchable historical body".into();
    item.notes = Some("Separate document notes".into());
    item.synopsis = Some("Separate synopsis".into());
    let mut rich = RichText::default();
    rich.add_annotation(
        &item.text,
        0..10,
        AnnotationKind::Comment,
        "Archived linked comment",
    );
    rich.add_annotation(
        &item.text,
        11..21,
        AnnotationKind::Footnote,
        "Archived linked footnote",
    );
    item.rich_text = Some(rich);
    let saved = item.snapshot("Reference capture");
    let target = Row {
        document: item.id,
        snapshot: Some(saved.id),
    };
    item.text_snapshots.push(saved);
    item.text = "Later revision".into();
    item.rich_text = None;
    project.items[0].children.push(item);
    for term in ["historical body", "linked comment", "linked c.mm.nt"] {
        assert!(matching_rows(&project, term).contains(&target), "{term}");
    }
    for term in [
        "linked footnote",
        "document notes",
        "synopsis",
        "later revision",
    ] {
        assert!(matching_rows(&project, term).is_empty(), "{term}");
    }
}
