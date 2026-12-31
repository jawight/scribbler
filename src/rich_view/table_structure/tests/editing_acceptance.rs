use super::*;
use crate::Workspace;

struct Editor {
    workspace: Workspace,
    context: egui::Context,
    document: Uuid,
}

impl Editor {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        let folder = workspace.project.items[0].id;
        let mut item = Item::new("Manuscript", Kind::Text);
        item.text = BODY.into();
        let document = item.id;
        assert!(workspace.project.insert(item, folder, None));
        workspace.open_in_pane(Some(document), false);
        let context = egui::Context::default();
        context.enable_accesskit();
        context.global_style_mut(|style| style.animation_time = 0.0);
        Self {
            workspace,
            context,
            document,
        }
    }

    fn run(&mut self, events: Vec<Event>) -> FullOutput {
        self.context.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                self.workspace
                    .edit_text_item_in(ui, self.document, false, None, |_| {});
            },
        )
    }

    fn click(&mut self, pos: Pos2) {
        let event = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.run(vec![Event::PointerMoved(pos), event(true)]);
        self.run(vec![event(false)]);
    }

    fn button(&mut self, label: &str) {
        let output = self.run(Vec::new());
        self.click(widget_position(&output, label)
            .or_else(|| crate::toolbar_icons::control_position(&output, label))
            .unwrap_or_else(|| panic!("Missing {label}")));
    }

    fn table_menu(&mut self, inline: bool) {
        let output = self.run(Vec::new());
        let positions = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Table" => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        });
        let order = |left: &Pos2, right: &Pos2| left.y.total_cmp(&right.y);
        let pos = if inline {
            positions.max_by(order)
        } else {
            positions.min_by(order)
        };
        self.click(pos.expect("Missing Table menu"));
    }

    fn table(&self) -> &Table {
        let item = self.workspace.project.get(self.document).unwrap();
        let tables = item.rich_text.as_ref().unwrap().tables();
        assert_eq!(tables.len(), 1);
        &tables[0]
    }

    fn focus_cell(&mut self, row: usize, column: usize) {
        self.run(Vec::new());
        let body = Id::new(("body", self.document, false));
        let cell = Cell {
            table: self.table().id,
            row,
            column,
        };
        self.context
            .memory_mut(|memory| memory.request_focus(cell.widget(body)));
        self.run(Vec::new());
        assert_eq!(remembered(&self.context, body), Some(cell));
    }

    fn edit_cell(&mut self, row: usize, column: usize, text: &str) {
        self.focus_cell(row, column);
        self.run(vec![Event::Text(text.into())]);
        assert_eq!(self.table().rows()[row][column], text);
    }

    fn set_alignment(&mut self, column: usize, label: &str) {
        self.table_menu(true);
        self.button(&format!("Column {}: Align Left", column + 1));
        self.button(label);
        self.run(vec![key(Key::Escape, Modifiers::NONE)]);
    }

    fn reopen(&mut self) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("scribbler-table-edit-{}.scribbler", Uuid::new_v4()));
        self.workspace.project.write_new(&path).unwrap();
        let reopened = Project::read(&path);
        std::fs::remove_file(path).unwrap();
        self.workspace.project = reopened.unwrap();
        self.context = egui::Context::default();
        self.context
            .global_style_mut(|style| style.animation_time = 0.0);
        self.run(Vec::new());
    }

    fn assert_columns(&self, expected: &[(&str, TableAlignment)]) {
        let table = self.table();
        assert_eq!(table.column_count(), expected.len());
        for (index, &(text, alignment)) in expected.iter().enumerate() {
            assert_eq!(table.rows()[0][index], text);
            assert_eq!(table.column_alignment(index), alignment);
        }
    }
}

#[test]
fn rich_text_a01_insert_table_edit_cells_and_add_row() {
    let mut editor = Editor::new();
    editor.button("Insert");
    editor.button("Insert Table");
    let initial_rows = editor.table().row_count();
    editor.edit_cell(0, 0, "Résumé");
    editor.table_menu(true);
    editor.button("Add Row");
    assert_eq!(editor.table().row_count(), initial_rows + 1);
    editor.edit_cell(initial_rows, 0, "New row");
    assert_eq!(editor.table().rows()[0][0], "Résumé");
}

#[test]
fn rich_text_a02_column_alignment_follows_cells_through_edit_and_reopen() {
    use TableAlignment::{Center, Left, Right};

    let mut editor = Editor::new();
    editor.button("Insert");
    editor.button("Insert Table");
    // With default alignments, the saved table has no column alignment field.
    assert!(
        serde_json::to_value(editor.table())
            .unwrap()
            .get("column_alignments")
            .is_none()
    );
    editor.reopen();
    editor.assert_columns(&[("", Left), ("", Left)]);

    editor.edit_cell(0, 0, "Center");
    editor.edit_cell(0, 1, "Right");
    editor.set_alignment(1, "Align Right");
    editor.set_alignment(0, "Align Center");
    editor.assert_columns(&[("Center", Center), ("Right", Right)]);

    editor.focus_cell(0, 0);
    editor.table_menu(false);
    editor.button("Add Column Before");
    editor.assert_columns(&[("", Left), ("Center", Center), ("Right", Right)]);

    editor.focus_cell(0, 0);
    editor.table_menu(false);
    editor.button("Add Column Before");
    editor.assert_columns(&[("", Left), ("", Left), ("Center", Center), ("Right", Right)]);
    editor.focus_cell(0, 0);
    editor.table_menu(false);
    editor.button("Delete Column");
    let expected = [("", Left), ("Center", Center), ("Right", Right)];
    editor.assert_columns(&expected);
    editor.reopen();
    editor.assert_columns(&expected);
}
