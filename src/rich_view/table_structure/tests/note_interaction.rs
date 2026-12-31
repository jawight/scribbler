use super::*;
use crate::Workspace;
use scribbler::{organization::ReferenceTarget, rich_text::CharacterFormat};

const LABEL: &str = "café, ici!";
const WEB: &str = "https://example.test/table-cell";

struct Editor {
    workspace: Workspace,
    ctx: egui::Context,
    document: Uuid,
    body: Id,
    table: Uuid,
    target: Uuid,
}

impl Editor {
    fn new() -> Self {
        let (mut item, table) = fixture(3, 3);
        let mut workspace = Workspace::blank();
        let folder = workspace.project.items[0].id;
        let target = Item::new("Destination", Kind::Text);
        let destination = target.id;
        assert!(workspace.project.insert(target, folder, None));
        item.text.push_str(LABEL);
        let rich = item.rich_text.as_mut().unwrap();
        let body_label = item.text.len() - LABEL.len()..item.text.len();
        rich.set_link(&item.text, body_label, ReferenceTarget::Item(destination));
        let model = rich.table_mut(table).unwrap();
        for (column, target) in [
            (0, Some(ReferenceTarget::Item(destination))),
            (1, Some(ReferenceTarget::External(WEB.into()))),
            (2, None),
        ] {
            assert!(model.set_cell(0, column, LABEL));
            if let Some(target) = target {
                let mut formatting = RichText::default();
                formatting.set_link(LABEL, 0..LABEL.len(), target);
                formatting.apply(
                    LABEL,
                    0..LABEL.len(),
                    scribbler::rich_text::FormatChange::Set(CharacterFormat {
                        bold: true,
                        ..Default::default()
                    }),
                );
                assert!(model.set_cell_formatting(0, column, formatting));
            }
        }
        let document = item.id;
        assert!(workspace.project.insert(item, folder, None));
        workspace.open_in_pane(Some(document), false);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        Self {
            workspace,
            ctx,
            document,
            body: Id::new(("body", document, false)),
            table,
            target: destination,
        }
    }

    fn model(&self) -> &Table {
        &self
            .workspace
            .project
            .get(self.document)
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap()
            .tables()[0]
    }

    fn run(&mut self, events: Vec<Event>, modifiers: Modifiers) -> FullOutput {
        self.ctx.run_ui(
            RawInput {
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                self.workspace
                    .edit_text_item_in(ui, self.document, false, None, |_| {});
            },
        )
    }

    fn click_label(&mut self, column: usize) -> FullOutput {
        let output = self.run(Vec::new(), Modifiers::NONE);
        let mut labels = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == LABEL => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        labels.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(labels.len(), 3);
        let pos = labels[column];
        let modifiers = Modifiers::ALT;
        let event = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.run(vec![Event::PointerMoved(pos), event(true)], modifiers);
        self.run(vec![event(false)], modifiers)
    }

    fn select(&mut self, column: usize, range: std::ops::Range<usize>) {
        self.run(Vec::new(), Modifiers::NONE);
        let cell = Cell {
            table: self.table,
            row: 0,
            column,
        };
        let value = self.model().rows()[0][column].clone();
        crate::find_view::select_and_scroll(&self.ctx, cell.widget(self.body), &value, range, true);
        self.run(Vec::new(), Modifiers::NONE);
        assert_eq!(remembered(&self.ctx, self.body), Some(cell));
    }

    fn reopen(&mut self) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("scribbler-cell-links-{}.scribbler", Uuid::new_v4()));
        self.workspace.project.write_new(&path).unwrap();
        let reopened = Project::read(&path);
        std::fs::remove_file(path).unwrap();
        self.workspace.project = reopened.unwrap();
        self.ctx = egui::Context::default();
    }
}

#[test]
fn tni_t01_activate_exact_cell_links_before_and_after_native_reopen() {
    let mut editor = Editor::new();
    let table = editor.model().clone();
    for reopen in [false, true] {
        if reopen {
            editor.reopen();
        }
        editor.click_label(2);
        assert_eq!(editor.workspace.selected, Some(editor.document));
        let external = editor.click_label(1);
        assert!(external.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::OpenUrl(url) if url.url == WEB)
        }));
        editor.click_label(0);
        assert_eq!(editor.workspace.selected, Some(editor.target));
        editor.workspace.open_in_pane(Some(editor.document), false);
        assert_eq!(editor.model(), &table);
    }
}

#[test]
fn tni_t02_unicode_edits_history_and_rich_paste_keep_cell_metadata_local() {
    let mut editor = Editor::new();
    let before = editor.model().clone();
    editor.select(0, 0..0);
    editor.run(vec![Event::Text("c".into())], Modifiers::NONE);
    let link = &editor.model().cell_formatting(0, 0).unwrap().links()[0];
    assert_eq!(link.range, 1..1 + LABEL.len());
    let accent_end = "ccafé".len();
    editor.select(0, accent_end..accent_end);
    editor.run(vec![Event::Text("X".into())], Modifiers::NONE);
    let saved = editor.model().clone();
    let link = &saved.cell_formatting(0, 0).unwrap().links()[0];
    assert_eq!(&saved.rows()[0][0][link.range.clone()], "caféX, ici!");

    editor.select(0, 0..3);
    editor.run(vec![Event::Text("C".into())], Modifiers::NONE);
    let edge = editor.model().clone();
    let link = &edge.cell_formatting(0, 0).unwrap().links()[0];
    assert_eq!(&edge.rows()[0][0][link.range.clone()], "CféX, ici!");
    editor.select(0, link.range.clone());
    editor.run(vec![key(Key::Backspace, Modifiers::NONE)], Modifiers::NONE);
    assert!(editor.model().rows()[0][0].is_empty());
    assert!(
        editor
            .model()
            .cell_formatting(0, 0)
            .is_none_or(|rich| rich.links().is_empty())
    );
    let undo = Modifiers::COMMAND;
    let redo = undo | Modifiers::SHIFT;
    editor.run(vec![key(Key::Z, undo)], undo);
    assert_eq!(editor.model(), &edge);
    editor.run(vec![key(Key::Z, undo)], undo);
    assert_eq!(editor.model(), &saved);
    editor.run(vec![key(Key::Z, redo)], redo);
    assert_eq!(editor.model(), &edge);
    editor.run(vec![key(Key::Z, redo)], redo);
    assert!(
        editor
            .model()
            .cell_formatting(0, 0)
            .is_none_or(|rich| rich.links().is_empty())
    );

    let rich = before
        .cell_formatting(0, 1)
        .unwrap()
        .clipboard_selection(LABEL, 0..LABEL.len());
    editor.ctx.data_mut(|data| {
        data.insert_temp(
            Id::new("test clipboard"),
            Some(crate::rich_clipboard::ManuscriptSelection {
                text: LABEL.into(),
                rich,
                word_selection: false,
                styles: Vec::new(),
            }),
        )
    });
    editor.select(0, 0..0);
    editor.run(vec![Event::Paste(LABEL.into())], Modifiers::NONE);
    let formatted = editor.model().cell_formatting(0, 0).unwrap();
    assert_eq!(
        formatted.links(),
        before.cell_formatting(0, 1).unwrap().links()
    );
    assert!(formatted.format_at(0).bold);
    editor.select(2, 0..LABEL.len());
    let match_style = Modifiers::MAC_CMD | Modifiers::ALT | Modifiers::SHIFT;
    editor.run(vec![Event::Paste(LABEL.into())], match_style);
    assert_eq!(editor.model().rows()[0][2], LABEL);
    assert!(
        editor
            .model()
            .cell_formatting(0, 2)
            .is_none_or(|rich| rich.links().is_empty())
    );
    assert_eq!(
        editor.model().cell_formatting(0, 1),
        before.cell_formatting(0, 1)
    );
}

#[test]
fn tni_t03_missing_binder_target_leaves_grid_and_other_links_usable() {
    let mut editor = Editor::new();
    let missing = Uuid::new_v4();
    let table = editor
        .workspace
        .project
        .get_mut(editor.document)
        .unwrap()
        .rich_text
        .as_mut()
        .unwrap()
        .table_mut(editor.table)
        .unwrap();
    let mut rich = RichText::default();
    assert!(rich.set_link(LABEL, 0..LABEL.len(), ReferenceTarget::Item(missing)));
    assert!(!rich.set_link(
        LABEL,
        0..LABEL.len(),
        ReferenceTarget::External("broken".into())
    ));
    assert!(table.set_cell_formatting(0, 2, rich));
    let intact = editor.model().clone();
    editor.click_label(2);
    assert_eq!(editor.workspace.selected, Some(editor.document));
    assert_eq!(
        editor.workspace.problem.as_deref(),
        Some("The linked item has been removed.")
    );
    editor.click_label(0);
    assert_eq!(editor.workspace.selected, Some(editor.target));
    editor.workspace.open_in_pane(Some(editor.document), false);
    editor.reopen();
    assert_eq!(editor.model(), &intact);
    editor.click_label(2);
    assert_eq!(editor.workspace.selected, Some(editor.document));
    editor.click_label(0);
    assert_eq!(editor.workspace.selected, Some(editor.target));
}

#[test]
fn tni_t04_create_and_edit_a_cell_comment_from_the_main_inspector() {
    let mut editor = Editor::new();
    let selection = 0.."café".len();
    editor.select(2, selection.clone());
    let output = editor.run(Vec::new(), Modifiers::NONE);
    let label = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == LABEL => Some(egui::pos2(
                text.visual_bounding_rect().left() + 3.0,
                text.visual_bounding_rect().center().y,
            )),
            _ => None,
        })
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap();
    let click = |editor: &mut Editor, pos, button| {
        let pointer = |pressed| Event::PointerButton {
            pos,
            pressed,
            button,
            modifiers: Modifiers::NONE,
        };
        editor.run(
            vec![Event::PointerMoved(pos), pointer(true)],
            Modifiers::NONE,
        );
        editor.run(vec![pointer(false)], Modifiers::NONE);
        editor.run(Vec::new(), Modifiers::NONE)
    };
    let menu = click(&mut editor, label, PointerButton::Secondary);
    let add = widget_position(&menu, "Add Comment").unwrap();
    click(&mut editor, add, PointerButton::Primary);
    assert!(editor.workspace.inspector);
    assert_eq!(
        editor.workspace.inspector_tab,
        crate::InspectorTab::Annotations
    );
    let notes = editor.model().cell_formatting(0, 2).unwrap().annotations();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].range, selection.clone());

    let inspector = |editor: &mut Editor, events| {
        editor.ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                editor.workspace.details(ui);
            },
        )
    };
    inspector(&mut editor, Vec::new());
    inspector(&mut editor, vec![Event::Text("A cell note".into())]);
    inspector(&mut editor, vec![key(Key::Escape, Modifiers::NONE)]);
    let cell = Cell {
        table: editor.table,
        row: 0,
        column: 2,
    };
    assert_eq!(
        crate::rich_view::cursor_bytes(&editor.ctx, cell.widget(editor.body), LABEL),
        Some(selection)
    );
    assert_eq!(
        editor.model().cell_formatting(0, 2).unwrap().annotations()[0].body,
        "A cell note"
    );
    editor.workspace.inspector = false;
    editor.run(Vec::new(), Modifiers::NONE);
    click(&mut editor, label, PointerButton::Primary);
    assert!(editor.workspace.inspector);
}
