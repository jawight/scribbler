use super::*;
use eframe::egui::{Modifiers, Pos2, Rect, Shape, TextEdit, pos2};
use scribbler::{project::Project, rich_text::FormatChange};

struct Inspector {
    workspace: Workspace,
    document: Uuid,
    ctx: egui::Context,
    output: egui::FullOutput,
}

impl Inspector {
    fn new(mut workspace: Workspace) -> Self {
        workspace.inspector_tab = crate::InspectorTab::Snapshots;
        let document = workspace.selected.unwrap();
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut inspector = Self {
            workspace,
            document,
            ctx,
            output: egui::FullOutput::default(),
        };
        inspector.draw(Vec::new(), Modifiers::NONE);
        inspector
    }

    fn draw(&mut self, events: Vec<egui::Event>, modifiers: Modifiers) {
        self.output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(480.0, 420.0))),
                events,
                modifiers,
                ..Default::default()
            },
            |ui| self.workspace.details(ui),
        );
    }

    fn label(&self, label: &str) -> Option<Pos2> {
        self.output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
    }

    fn click(&mut self, label: &str, modifiers: Modifiers) {
        self.draw(Vec::new(), modifiers);
        let pos = self
            .label(label)
            .unwrap_or_else(|| panic!("missing label {label:?}"));
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.draw(vec![egui::Event::PointerMoved(pos), event(true)], modifiers);
        self.draw(vec![event(false)], modifiers);
        self.draw(Vec::new(), modifiers);
    }

    fn item(&self) -> &Item {
        self.workspace.project.get(self.document).unwrap()
    }

    fn item_mut(&mut self) -> &mut Item {
        self.workspace.project.get_mut(self.document).unwrap()
    }

    fn state(&self) -> &InspectorSnapshots {
        &self.workspace.snapshot_inspector
    }

    fn comparison(&self) -> &Comparison {
        self.state().comparison.as_ref().unwrap()
    }
}

fn workspace() -> Workspace {
    let mut workspace = Workspace::blank();
    workspace.select_first();
    workspace
}

fn capture(item: &mut Item, title: &str, text: &str) {
    item.text = text.into();
    item.text_snapshots.push(item.snapshot(title));
}

fn expect_mark(diff: &Difference, mark: Mark, expected: &str) {
    assert!(
        diff.spans
            .iter()
            .any(|(actual, range)| { *actual == mark && &diff.text[range.clone()] == expected }),
        "expected {mark:?} {expected:?} in {:?}",
        diff.text
    );
}

#[test]
fn snapshots_a01_compare_one_snapshot_then_original() {
    let mut inspector = Inspector::new(workspace());
    let archived = "The fox runs, then rests.\n\nSame paragraph.";
    let current = "The fox sleeps, then rests.\n\nSame paragraph.";
    // Exercise the existing capture control and subsequent selection.
    inspector.item_mut().text = archived.into();
    inspector.item_mut().title = "Fox scene".into();
    inspector.click("Take Snapshot", Modifiers::NONE);
    inspector.item_mut().title = "Edited fox scene".into();
    inspector.item_mut().text = current.into();
    let unchanged = inspector.item().clone();
    inspector.click("Fox scene", Modifiers::NONE);
    inspector.click("Compare", Modifiers::NONE);
    let diff = &inspector.comparison().difference;
    expect_mark(diff, Mark::Removed, "runs");
    expect_mark(diff, Mark::Added, "sleeps");
    inspector.click("Original", Modifiers::NONE);
    assert!(inspector.state().comparison.is_none());
    assert!(inspector.label(archived).is_some());
    assert_eq!(inspector.item(), &unchanged);
}

#[test]
fn sc_t02_compare_pair_and_enforce_selection_counts() {
    let mut inspector = Inspector::new(workspace());
    let item = inspector.item_mut();
    capture(item, "First", "The fox runs.");
    capture(item, "Second", "The fox walks.");
    capture(item, "Third", "The fox rests.");
    item.text = "The fox sleeps.".into();

    assert!(!inspector.state().can_compare());
    inspector.click("Compare", Modifiers::NONE);
    assert!(inspector.state().comparison.is_none());
    inspector.click("Second", Modifiers::NONE);
    inspector.click("First", Modifiers::COMMAND);
    assert!(!inspector.state().can_rollback());
    inspector.click("Roll Back…", Modifiers::NONE);
    assert!(inspector.state().rollback.is_none());
    inspector.click("Compare", Modifiers::NONE);
    let diff = &inspector.comparison().difference;
    expect_mark(diff, Mark::Removed, "runs");
    expect_mark(diff, Mark::Added, "walks");
    assert!(!diff.text.contains("sleeps"));
    inspector.click("Third", Modifiers::COMMAND);
    assert_eq!(inspector.state().selected.len(), 3);
    assert!(inspector.state().comparison.is_none());
    assert!(inspector.label("The fox rests.").is_some());
    assert!(!inspector.state().can_compare());
    inspector.click("Compare", Modifiers::NONE);
    assert!(inspector.state().comparison.is_none());

    inspector.click("First", Modifiers::NONE);
    inspector.click("Compare", Modifiers::NONE);
    assert!(inspector.state().comparison.is_some());
    let other = Item::new("Other", Kind::Text);
    let other_id = other.id;
    inspector.workspace.project.items[0].children.push(other);
    inspector.workspace.selected = Some(other_id);
    inspector.draw(Vec::new(), Modifiers::NONE);
    assert!(inspector.state().comparison.is_none());
    assert!(inspector.state().selected.is_empty());
}

#[test]
fn sc_t03_granularity_navigation_wrap_and_formatting_only() {
    let mut inspector = Inspector::new(workspace());
    let middle = format!("Same paragraph.\n{}", "\nUnchanged line.".repeat(60));
    let earlier = format!("The fox runs, then rests.\n\n{middle}\n\nThe owl hoots, then lands.");
    let later = format!("The fox sleeps, then rests.\n\n{middle}\n\nThe owl sings, then lands.");
    capture(inspector.item_mut(), "Before", &earlier);
    inspector.item_mut().text.clone_from(&later);
    inspector.click("Before", Modifiers::NONE);
    inspector.click("Compare", Modifiers::NONE);
    assert_eq!(inspector.state().levels, Some([true, true, true]));
    assert_eq!(inspector.comparison().difference.changes.len(), 2);
    expect_mark(&inspector.comparison().difference, Mark::Removed, "runs");

    inspector.click("Word", Modifiers::NONE);
    expect_mark(
        &inspector.comparison().difference,
        Mark::Removed,
        "The fox runs,",
    );
    inspector.click("Paragraph", Modifiers::NONE);
    assert_eq!(inspector.state().levels, Some([false, true, false]));
    inspector.click("Clause", Modifiers::NONE);
    assert_eq!(inspector.state().levels, Some([true, false, false]));
    expect_mark(
        &inspector.comparison().difference,
        Mark::Removed,
        "The fox runs, then rests.\n",
    );
    inspector.click("Word", Modifiers::NONE);
    inspector.click("Paragraph", Modifiers::NONE);
    assert_eq!(inspector.state().levels, Some([false, false, true]));
    expect_mark(&inspector.comparison().difference, Mark::Added, "sings");

    for (button, expected) in [
        ("Next Change", 0),
        ("Next Change", 1),
        ("Next Change", 0),
        ("Previous Change", 1),
    ] {
        inspector.click(button, Modifiers::NONE);
        assert_eq!(inspector.comparison().selected, Some(expected));
        assert!(!inspector.comparison().reveal);
        let comparison = inspector.comparison();
        let start = comparison.difference.changes[expected].start;
        let offset = comparison.difference.text[..start].chars().count();
        assert!(
            inspector
                .output
                .shapes
                .iter()
                .any(|shape| match &shape.shape {
                    Shape::Text(text) if text.galley.text() == comparison.difference.text => {
                        let line = text
                            .galley
                            .pos_from_cursor(egui::text::CCursor::new(offset));
                        shape
                            .clip_rect
                            .intersects(line.expand(1.0).translate(text.pos.to_vec2()))
                    }
                    _ => false,
                }),
            "change {expected} should be visible in preview"
        );
    }

    inspector.click("Original", Modifiers::NONE);
    let mut rich = RichText::default();
    assert!(rich.apply(&earlier, 0..3, FormatChange::Bold(true)));
    inspector.item_mut().text = earlier;
    inspector.item_mut().rich_text = Some(rich);
    inspector.click("Compare", Modifiers::NONE);
    assert!(inspector.comparison().difference.changes.is_empty());
    assert!(inspector.label("Next Change").is_none());
    assert!(inspector.label("Previous Change").is_none());
}

#[test]
fn sc_t04_rollback_with_backup_without_backup_and_cancel() {
    let root = std::env::temp_dir().join(format!("scribbler-snapshot-rollback-{}", Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let mut project = Project::new("Rollback fixture");
    let document = project.items[0].children[0].id;
    let item = project.get_mut(document).unwrap();
    item.text = "Older formatted text".into();
    let mut rich = RichText::default();
    assert!(rich.apply(&item.text, 0..5, FormatChange::Bold(true)));
    item.rich_text = Some(rich);
    item.text_snapshots.push(item.snapshot("Older"));
    let older = item.text_snapshots[0].clone();
    item.text = "Current formatted text".into();
    let mut rich = RichText::default();
    assert!(rich.apply(&item.text, 0..7, FormatChange::Italic(true)));
    item.rich_text = Some(rich);
    let current = item.clone();

    for (decision, backup) in [("Yes", true), ("No", false), ("Cancel", false)] {
        let path = root.join(format!("{decision}.scbr"));
        project.write_new(&path).unwrap();
        let mut workspace = Workspace::blank();
        workspace.load(Project::read(&path).unwrap(), path.clone());
        workspace.preferences.snapshot_on_save = false;
        let mut inspector = Inspector::new(workspace);
        let body = super::super::scrivenings::body_id(document, false);
        let cursor = egui::text::CCursorRange::one(egui::text::CCursor::new(1));
        let existing = (cursor, current.text.clone());
        let mut state = egui::text_edit::TextEditState::default();
        state.cursor.set_char_range(Some(cursor));
        let mut undoer = state.undoer();
        undoer.add_undo(&(cursor, "Prior edit".into()));
        undoer.add_undo(&existing);
        assert!(undoer.has_undo(&existing));
        state.set_undoer(undoer);
        state.store(&inspector.ctx, body);

        inspector.click("Older", Modifiers::NONE);
        inspector.click("Roll Back…", Modifiers::NONE);
        inspector.click(decision, Modifiers::NONE);
        let state = TextEdit::load_state(&inspector.ctx, body).unwrap();
        if decision == "Cancel" {
            assert_eq!(inspector.item(), &current);
            assert!(state.undoer().has_undo(&existing));
            assert!(!inspector.workspace.dirty());
            continue;
        }

        assert!(inspector.workspace.dirty());
        assert_eq!(inspector.item().text, older.text);
        assert_eq!(inspector.item().rich_text, older.rich_text);
        assert_eq!(
            inspector.item().text_snapshots.len(),
            if backup { 2 } else { 1 }
        );
        assert_eq!(inspector.item().text_snapshots[0], older);
        assert_eq!(inspector.state().selected, [older.id]);
        assert!(!state.undoer().has_undo(&(cursor, older.text.clone())));
        if backup {
            let saved = &inspector.item().text_snapshots[1];
            assert_eq!(saved.text, current.text);
            assert_eq!(saved.rich_text, current.rich_text);
        }
        let restored = inspector.item().clone();
        assert!(inspector.workspace.manual_save(false));
        let reopened = Project::read(&path).unwrap();
        assert_eq!(reopened.get(document).unwrap(), &restored);
    }
    std::fs::remove_dir_all(root).unwrap();
}
