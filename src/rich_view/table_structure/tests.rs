use super::{Cell, Command::*, Edit, *};
use eframe::egui::{Event, FullOutput, PointerButton, Pos2, RawInput};
use scribbler::{
    project::{Item, Kind, Project},
    rich_text::TableAlignment,
};

const BODY: &str = "Before table\nAfter table";

fn fixture(rows: usize, columns: usize) -> (Item, Uuid) {
    let mut item = Item::new("Manuscript", Kind::Text);
    item.text = BODY.into();
    let mut rich = RichText::default();
    let id = rich.insert_table_at(&item.text, 13, rows, columns).unwrap();
    let table = rich.table_mut(id).unwrap();
    for row in 0..rows {
        for column in 0..columns {
            let value = if (row, column) == (1, 1) {
                "Bβ\n第二行".to_owned()
            } else {
                format!("Cell {row}{column}")
            };
            assert!(table.set_cell(row, column, value));
        }
    }
    table.set_column_alignment(1, TableAlignment::Center);
    table.set_column_alignment(2, TableAlignment::Right);
    item.rich_text = Some(rich);
    (item, id)
}

fn modifiers() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::CTRL | Modifiers::MAC_CMD | Modifiers::COMMAND
    } else {
        Modifiers::CTRL | Modifiers::ALT | Modifiers::COMMAND
    }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn widget_position(output: &FullOutput, label: &str) -> Option<Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == label => {
            Some(text.visual_bounding_rect().center())
        }
        _ => None,
    })
}

struct Harness {
    ctx: egui::Context,
    item: Item,
    table: Uuid,
    editor: Id,
    signals: usize,
    external_moves: usize,
    enabled: bool,
}

impl Harness {
    fn new() -> Self {
        let (item, table) = fixture(3, 3);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        Self {
            ctx,
            item,
            table,
            editor: Id::new("test editor"),
            signals: 0,
            external_moves: 0,
            enabled: true,
        }
    }

    fn table(&self) -> &Table {
        &self.item.rich_text.as_ref().unwrap().tables()[0]
    }

    fn cell(&self, row: usize, column: usize) -> Cell {
        Cell {
            table: self.table,
            row,
            column,
        }
    }

    fn run(&mut self, events: Vec<Event>, modifiers: Modifiers) -> FullOutput {
        self.ctx.run_ui(
            RawInput {
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                ui.add_enabled_ui(self.enabled, |ui| {
                    observe_body(ui, self.editor);
                    let rich = self.item.rich_text.as_mut().unwrap();
                    let mut edit = shortcut(ui, self.editor, rich, || self.signals += 1);
                    if crate::script_view::consume_exact(ui, modifiers, Key::ArrowUp) {
                        self.external_moves += 1;
                    }
                    edit = edit.or_else(|| editor_menu(ui, self.editor, rich));
                    ui.add(egui::TextEdit::multiline(&mut self.item.text).id(self.editor));
                    super::super::tables(ui, rich, &self.item.text, 0, self.editor, &mut edit);
                });
            },
        )
    }

    fn click(&mut self, pos: Pos2, button: PointerButton) -> FullOutput {
        let event = |pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.run(vec![Event::PointerMoved(pos), event(true)], Modifiers::NONE);
        self.run(vec![event(false)], Modifiers::NONE);
        self.run(Vec::new(), Modifiers::NONE)
    }

    fn open_context(&mut self, row: usize, column: usize) -> FullOutput {
        let output = self.run(Vec::new(), Modifiers::NONE);
        let value = &self.table().rows()[row][column];
        let pos = widget_position(&output, value).unwrap();
        self.click(pos, PointerButton::Secondary)
    }

    fn focus(&mut self, row: usize, column: usize) {
        self.run(Vec::new(), Modifiers::NONE);
        let cell = self.cell(row, column);
        self.ctx
            .memory_mut(|memory| memory.request_focus(cell.widget(self.editor)));
        self.run(Vec::new(), Modifiers::NONE);
        assert!(has_focus_in_harness(self));
    }
}

fn has_focus_in_harness(harness: &Harness) -> bool {
    remembered(&harness.ctx, harness.editor).is_some_and(|cell| {
        harness
            .ctx
            .memory(|memory| memory.has_focus(cell.widget(harness.editor)))
    })
}

#[test]
fn ts_t01_insert_from_context_and_editor_menu() {
    for (label, command, positions) in [
        ("Add Row Above", AddRowAbove, [(1, 1), (0, 1)]),
        ("Add Row Below", AddRowBelow, [(1, 1), (2, 1)]),
        ("Add Column Before", AddColumnBefore, [(1, 1), (1, 0)]),
        ("Add Column After", AddColumnAfter, [(1, 1), (1, 2)]),
    ] {
        for (row, column) in positions {
            for context in [true, false] {
                let mut harness = Harness::new();
                let cell = harness.cell(row, column);
                let before = harness.table().clone();
                let mut expected = before.clone();
                assert!(command.apply(cell, &mut expected).is_some());
                let output = if context {
                    harness.open_context(row, column)
                } else {
                    harness.focus(row, column);
                    let output = harness.run(Vec::new(), Modifiers::NONE);
                    harness.click(
                        widget_position(&output, "Table").unwrap(),
                        PointerButton::Primary,
                    )
                };
                harness.click(
                    widget_position(&output, label)
                        .unwrap_or_else(|| panic!("{label}, context={context}")),
                    PointerButton::Primary,
                );
                assert_eq!(harness.table(), &expected, "{label}, context={context}");
                assert_ne!(harness.table(), &before);
                assert_eq!(harness.item.text, BODY);
                assert!(has_focus_in_harness(&harness));
                let (index, row_axis) = match command {
                    AddRowAbove => (row, true),
                    AddRowBelow => (row + 1, true),
                    AddColumnBefore => (column, false),
                    AddColumnAfter => (column + 1, false),
                    _ => unreachable!(),
                };
                if row_axis {
                    assert_eq!(harness.table().row_count(), 4);
                    assert!(harness.table().rows()[index].iter().all(String::is_empty));
                } else {
                    assert_eq!(harness.table().column_count(), 4);
                    assert!(
                        harness
                            .table()
                            .rows()
                            .iter()
                            .all(|row| row[index].is_empty())
                    );
                }
            }
        }
    }
}

#[test]
fn ts_t02_move_whole_axis_and_signal_edges() {
    for (command, direction, edge, label, is_row) in [
        (MoveRowUp, Key::ArrowUp, (0, 1), "Move Row Up", true),
        (MoveRowDown, Key::ArrowDown, (2, 1), "Move Row Down", true),
        (
            MoveColumnLeft,
            Key::ArrowLeft,
            (1, 0),
            "Move Column Left",
            false,
        ),
        (
            MoveColumnRight,
            Key::ArrowRight,
            (1, 2),
            "Move Column Right",
            false,
        ),
    ] {
        let mut harness = Harness::new();
        harness.focus(1, 1);
        let original = harness.table().clone();
        let mut expected = original.clone();
        let cell = command.apply(harness.cell(1, 1), &mut expected).unwrap();
        harness.run(vec![key(direction, modifiers())], modifiers());
        assert_eq!(harness.table(), &expected);
        if is_row {
            assert_eq!(harness.table().rows()[cell.row], original.rows()[1]);
        } else {
            for (actual, before) in harness.table().rows().iter().zip(original.rows()) {
                assert_eq!(actual[cell.column], before[1]);
            }
            assert_eq!(
                harness.table().column_alignment(cell.column),
                TableAlignment::Center
            );
        }
        assert!(has_focus_in_harness(&harness));
        harness.focus(edge.0, edge.1);
        harness.run(vec![key(direction, modifiers())], modifiers());
        assert_eq!(harness.signals, 1);
        assert_eq!(harness.table(), &expected);
        let context = harness.open_context(edge.0, edge.1);
        assert!(widget_position(&context, label).is_none());
    }
    let mut harness = Harness::new();
    harness
        .ctx
        .memory_mut(|memory| memory.request_focus(harness.editor));
    harness.run(vec![key(Key::ArrowUp, modifiers())], modifiers());
    assert_eq!(harness.external_moves, 1);
    assert_eq!(harness.signals, 0);
}

#[test]
fn ts_t03_delete_exact_axis_but_keep_final_axis() {
    for (label, is_row) in [("Delete Row", true), ("Delete Column", false)] {
        let mut harness = Harness::new();
        let mut expected = harness.table().rows().to_vec();
        if is_row {
            expected.remove(1);
        } else {
            for row in &mut expected {
                row.remove(1);
            }
        }
        let output = harness.open_context(1, 1);
        harness.click(
            widget_position(&output, label).unwrap(),
            PointerButton::Primary,
        );
        assert_eq!(harness.table().rows(), &expected);
        assert_eq!(harness.item.text, BODY);
    }
    for (rows, columns) in [(1, 3), (3, 1), (1, 1)] {
        let (item, table) = fixture(rows, columns);
        let mut harness = Harness {
            item,
            table,
            ..Harness::new()
        };
        let output = harness.open_context(0, 0);
        assert_eq!(widget_position(&output, "Delete Row").is_some(), rows > 1);
        assert_eq!(
            widget_position(&output, "Delete Column").is_some(),
            columns > 1
        );
    }
}

#[test]
fn ts_t04_moves_and_edits_preserve_horizontal_merges_or_are_blocked() {
    let (mut item, id) = fixture(3, 5);
    let original = item.rich_text.as_mut().unwrap().table_mut(id).unwrap();
    assert!(original.set_cell(1, 2, ""));
    assert!(original.merge_horizontal(1, 1, 2));
    let original = original.clone();
    for (row, column, command, allowed) in [
        (1, 1, AddColumnBefore, true),
        (1, 1, AddColumnAfter, true),
        (0, 0, DeleteColumn, true),
        (1, 1, DeleteColumn, true),
        (0, 2, DeleteColumn, true),
        (1, 1, MoveColumnLeft, false),
        (1, 1, MoveColumnRight, false),
        (0, 3, MoveColumnLeft, false),
        (0, 3, MoveColumnRight, true),
        (1, 1, AddRowAbove, true),
        (1, 1, DeleteRow, true),
        (1, 1, MoveRowUp, true),
        (1, 1, MoveRowDown, true),
    ] {
        let mut table = original.clone();
        let cell = Cell {
            table: id,
            row,
            column,
        };
        assert_eq!(command.apply(cell, &mut table).is_some(), allowed);
        assert!(table.is_valid());
        if !allowed {
            assert_eq!(table, original);
        } else if !matches!(command, DeleteRow) {
            let merge = table.horizontal_merges().first();
            assert_eq!(
                merge.is_some(),
                !matches!(command, DeleteColumn) || column == 0
            );
            assert!(
                table
                    .rows()
                    .iter()
                    .flatten()
                    .any(|value| value == "Bβ\n第二行")
            );
            if matches!(command, AddColumnAfter) {
                assert_eq!(merge.unwrap().width, 3);
            }
        }
    }
}

#[test]
fn ts_t05_read_only_stale_and_context_target() {
    let mut harness = Harness::new();
    harness.focus(0, 0);
    let before = harness.table().clone();
    harness.enabled = false;
    let output = harness.open_context(1, 1);
    assert!(widget_position(&output, "Delete Row").is_none());
    harness.run(vec![key(Key::ArrowDown, modifiers())], modifiers());
    assert_eq!(harness.table(), &before);

    harness.enabled = true;
    harness
        .ctx
        .memory_mut(|memory| memory.request_focus(harness.editor));
    let output = harness.run(Vec::new(), Modifiers::NONE);
    let output = harness.click(
        widget_position(&output, "Table").unwrap(),
        PointerButton::Primary,
    );
    assert!(widget_position(&output, "Delete Row").is_none());
    assert_eq!(harness.table(), &before);

    harness.focus(0, 0);
    let output = harness.open_context(2, 2);
    harness.click(
        widget_position(&output, "Delete Row").unwrap(),
        PointerButton::Primary,
    );
    assert_eq!(harness.table().rows(), &before.rows()[..2]);

    let mut harness = Harness::new();
    harness.run(Vec::new(), Modifiers::NONE);
    let mut state = egui::TextEdit::load_state(&harness.ctx, harness.editor).unwrap();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(BODY.chars().count()),
        )));
    state.store(&harness.ctx, harness.editor);
    harness
        .ctx
        .memory_mut(|memory| memory.request_focus(harness.editor));
    let output = harness.open_context(2, 2);
    harness.click(
        widget_position(&output, "Delete Row").unwrap(),
        PointerButton::Primary,
    );
    assert_eq!(harness.table().row_count(), 2);
    assert_eq!(harness.item.text, BODY);

    let mut rich = harness.item.rich_text.take().unwrap();
    let cell = harness.cell(2, 2);
    let _ = harness.ctx.run_ui(RawInput::default(), |ui| {
        assert!(
            !Edit {
                cell,
                command: AddRowBelow
            }
            .apply(ui, harness.editor, &mut rich)
        );
    });
    assert_eq!(rich.tables()[0].rows(), &before.rows()[..2]);
}

#[test]
fn ts_t06_shared_undo_redo_and_project_reopen() {
    for (command, label) in [
        (AddRowAbove, "Add Row Above"),
        (AddColumnBefore, "Add Column Before"),
        (DeleteRow, "Delete Row"),
        (DeleteColumn, "Delete Column"),
        (MoveRowUp, "Move Row Up"),
        (MoveColumnLeft, "Move Column Left"),
    ] {
        let (mut item, table) = fixture(3, 3);
        if matches!(command, AddRowAbove | DeleteRow | MoveRowUp) {
            let model = item.rich_text.as_mut().unwrap().table_mut(table).unwrap();
            assert!(model.set_cell(0, 2, ""));
            assert!(model.merge_horizontal(0, 1, 2));
        }
        let original = item.rich_text.clone().unwrap();
        let document = item.id;
        let mut workspace = crate::Workspace::blank();
        let folder = workspace.project.items[0].id;
        assert!(workspace.project.insert(item, folder, None));
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let editor = Id::new(("body", document, false));
        let cell = Cell {
            table,
            row: 1,
            column: 1,
        };
        let run = |workspace: &mut crate::Workspace, events, modifiers| {
            ctx.run_ui(
                RawInput {
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ui| {
                    workspace.edit_text_item_in(ui, document, false, None, |_| {});
                },
            )
        };
        let contents = |workspace: &crate::Workspace| {
            workspace
                .project
                .get(document)
                .unwrap()
                .rich_text
                .clone()
                .unwrap()
        };
        let click = |workspace: &mut crate::Workspace, pos, button| {
            let pointer = |pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            run(workspace, vec![Event::PointerMoved(pos)], Modifiers::NONE);
            run(workspace, vec![pointer(true)], Modifiers::NONE);
            run(workspace, vec![pointer(false)], Modifiers::NONE);
            run(workspace, Vec::new(), Modifiers::NONE)
        };
        run(&mut workspace, Vec::new(), Modifiers::NONE);
        super::super::place_caret(&ctx, editor, BODY.chars().count());
        ctx.memory_mut(|memory| memory.request_focus(editor));
        run(
            &mut workspace,
            vec![Event::Text(" suffix".into())],
            Modifiers::NONE,
        );
        let edited_text = workspace.project.get(document).unwrap().text.clone();
        assert_eq!(edited_text, format!("{BODY} suffix"));
        assert_eq!(contents(&workspace), original);
        ctx.memory_mut(|memory| memory.request_focus(cell.widget(editor)));
        let output = run(&mut workspace, Vec::new(), Modifiers::NONE);
        assert_eq!(
            remembered(&ctx, editor),
            Some(cell),
            "{label} cell registration"
        );
        assert!(
            ctx.memory(|memory| memory.has_focus(cell.widget(editor))),
            "{label} focus"
        );
        let output = click(
            &mut workspace,
            widget_position(&output, "Table").unwrap(),
            PointerButton::Primary,
        );
        click(
            &mut workspace,
            widget_position(&output, label).unwrap_or_else(|| panic!("{label} unavailable")),
            PointerButton::Primary,
        );
        let changed = contents(&workspace);
        assert_ne!(changed, original);
        let undo = Modifiers::COMMAND;
        run(&mut workspace, vec![key(Key::Z, undo)], undo);
        assert_eq!(contents(&workspace), original);
        assert_eq!(workspace.project.get(document).unwrap().text, edited_text);
        run(&mut workspace, vec![key(Key::Z, undo)], undo);
        assert_eq!(workspace.project.get(document).unwrap().text, BODY);
        let redo = undo | Modifiers::SHIFT;
        run(&mut workspace, vec![key(Key::Z, redo)], redo);
        assert_eq!(workspace.project.get(document).unwrap().text, edited_text);
        run(&mut workspace, vec![key(Key::Z, redo)], redo);
        assert_eq!(contents(&workspace), changed);
        let active = remembered(&ctx, editor).unwrap();
        assert!(ctx.memory(|memory| memory.has_focus(active.widget(editor))));
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("scribbler-table-test-{}.scribbler", Uuid::new_v4()));
        workspace.project.write_new(&path).unwrap();
        let reopened = Project::read(&path);
        std::fs::remove_file(path).unwrap();
        let reopened = reopened.unwrap();
        assert_eq!(
            reopened.get(document).unwrap().rich_text.as_ref(),
            Some(&changed)
        );
        assert_eq!(reopened.get(document).unwrap().text, edited_text);
    }
}

mod merge_acceptance;

#[test]
fn table_grid_wrap_preserves_last_line_and_separates_spans_from_lower_rows() {
    use scribbler::rich_text::{FontFormat, FormatChange, ParagraphAlignment, ParagraphFormat};

    const WRAPPED: &str = "Ordinary first paragraph has enough words to wrap.\nOrdinary last paragraph still needs all of these words including its final line.";
    const SPAN_TEXT: &str = "The first paragraph in this span contains enough words to wrap at the cell boundary.\nThe second paragraph also wraps while retaining its formatting.\nLast line of the span.";

    fn paint_bounds(output: &FullOutput, value: &str) -> (egui::Rect, egui::Rect, usize) {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == value => {
                    assert!(!text.galley.elided);
                    Some((
                        text.visual_bounding_rect(),
                        shape.clip_rect,
                        text.galley.rows.len(),
                    ))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing cell shape for {value:?}"))
    }

    let mut harness = Harness::new();
    let model = harness
        .item
        .rich_text
        .as_mut()
        .unwrap()
        .table_mut(harness.table)
        .unwrap();
    assert!(
        model
            .merge_cells(&[(0, 0), (0, 1), (1, 0), (1, 1)])
            .is_some()
    );
    for (row, column, text) in [(0, 0, SPAN_TEXT), (0, 2, WRAPPED)] {
        model.set_cell(row, column, text);
        let mut rich = RichText::default();
        let second = text.find('\n').unwrap() + 1;
        rich.apply(text, second..text.len(), FormatChange::Bold(true));
        rich.apply_font(
            text,
            second..text.len(),
            FontFormat {
                family: "Arial".into(),
                half_points: 42,
            },
        );
        rich.apply_paragraph_style(
            second,
            ParagraphFormat {
                alignment: ParagraphAlignment::Right,
                space_after_twips: 195,
                ..Default::default()
            },
        );
        assert!(model.set_cell_formatting(row, column, rich));
    }

    harness.focus(0, 0);
    let anchor = harness.cell(0, 0);
    let _ = harness.ctx.run_ui(RawInput::default(), |ui| {
        select(
            ui,
            harness.editor,
            Selection {
                anchor,
                positions: vec![(0, 0), (2, 0)],
            },
        );
    });
    let editable = harness.run(Vec::new(), Modifiers::NONE);
    let read_only = harness.ctx.run_ui(RawInput::default(), |ui| {
        super::super::read_only_tables(
            ui,
            harness.item.rich_text.as_ref().unwrap(),
            &harness.item.text,
            harness.editor,
        );
    });
    for frame in [&editable, &read_only] {
        let (span, span_clip, span_rows) = paint_bounds(frame, SPAN_TEXT);
        let (ordinary, ordinary_clip, ordinary_rows) = paint_bounds(frame, WRAPPED);
        let (second_sibling, _, _) = paint_bounds(frame, "Cell 12");
        let (lower, _, _) = paint_bounds(frame, "Cell 20");
        assert!(span_rows > 3 && ordinary_rows > 2);
        assert!(span.bottom() <= span_clip.bottom(), "span is clipped");
        assert!(
            ordinary.bottom() <= ordinary_clip.bottom(),
            "ordinary cell is clipped"
        );
        assert!(span.bottom() < lower.top(), "span overlaps following row");
        assert!(
            ordinary.bottom() < second_sibling.top(),
            "ordinary cell overlaps following row"
        );
        assert!(
            span.right() < ordinary.left(),
            "span overlaps adjacent column"
        );
        let span_width = COLUMN_WIDTH * 2.0 + harness.ctx.global_style().spacing.item_spacing.x;
        let outline = frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if (rect.rect.width() - span_width).abs() < 1.0
                        && rect.fill == egui::Color32::TRANSPARENT
                        && rect.stroke_kind == egui::StrokeKind::Inside
                        && rect.rect.contains(span.center()) =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("visible merge outline");
        assert!(outline.bottom() >= span.bottom());
        assert!(
            outline.bottom() < lower.top(),
            "merge outline {outline:?} overlaps following row {lower:?}"
        );
    }
}

#[test]
fn wrapped_cell_paragraph_alignment_matches_editable_and_read_only_rows() {
    use scribbler::rich_text::{FormatChange, ParagraphAlignment, ParagraphFormat};

    let mut harness = Harness::new();
    let aligned = [
        (
            "Unstyled\nA centered cell paragraph wraps at several words",
            ParagraphAlignment::Center,
        ),
        (
            "Unstyled\nA right aligned cell paragraph wraps at several words",
            ParagraphAlignment::Right,
        ),
    ];
    let table = harness
        .item
        .rich_text
        .as_mut()
        .unwrap()
        .table_mut(harness.table)
        .unwrap();
    for (column, (text, alignment)) in aligned.into_iter().enumerate() {
        assert!(table.set_cell(0, column, text));
        let start = text.find('\n').unwrap() + 1;
        let mut formatting = RichText::default();
        formatting.apply_paragraph_style(
            start,
            ParagraphFormat {
                alignment,
                ..Default::default()
            },
        );
        formatting.apply(text, start..start + 1, FormatChange::Italic(true));
        assert!(table.set_cell_formatting(0, column, formatting));
    }

    harness.focus(0, 0);
    let editable = harness.run(Vec::new(), Modifiers::NONE);
    let read_only = harness.ctx.run_ui(RawInput::default(), |ui| {
        super::super::read_only_tables(
            ui,
            harness.item.rich_text.as_ref().unwrap(),
            &harness.item.text,
            harness.editor,
        );
    });
    for (frame, editable) in [(&editable, true), (&read_only, false)] {
        let width =
            COLUMN_WIDTH - CELL_MARGIN.sum().x - if editable { CELL_ACTIONS_WIDTH } else { 0.0 };
        for (text, alignment) in aligned {
            let galley = frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(shape) if shape.galley.text() == text => Some(&shape.galley),
                    _ => None,
                })
                .unwrap();
            assert!(galley.rows.len() >= 3);
            assert_eq!(galley.rows[0].pos.x, 0.0, "unstyled paragraph");
            assert!(galley.job.sections.iter().any(|section| {
                section.format.italics && &text[section.byte_range.clone()] == "A"
            }));
            let mut row_start = galley.rows[0].char_count_including_newline();
            for row in &galley.rows[1..] {
                let expected = (width - row.size.x).max(0.0)
                    * if alignment == ParagraphAlignment::Center {
                        0.5
                    } else {
                        1.0
                    };
                assert!(
                    (row.pos.x - expected).abs() <= 1.0,
                    "{alignment:?}, editable={editable}: row at {}, expected {expected}",
                    row.pos.x
                );
                let cursor = egui::text::CCursor::new(row_start + 1);
                let position = galley.pos_from_cursor(cursor).center().to_vec2();
                assert_eq!(galley.cursor_from_pos(position).index, cursor.index);
                row_start += row.char_count_including_newline();
            }
        }
    }
}

mod note_interaction;

#[test]
fn editor_unicode_fallback_draws_body_and_cell_glyphs() {
    use scribbler::rich_text::{AnnotationKind, CharacterFormat, FontFormat, FormatChange};

    let text = if cfg!(target_os = "macos") {
        "A🧪🛟先B"
    } else {
        "A🧪🛟B"
    };
    let mut rich = RichText::default();
    let range = 1..text.len() - 1;
    assert!(rich.apply(
        text,
        0..text.len(),
        FormatChange::Set(CharacterFormat {
            bold: true,
            underline: true,
            ..Default::default()
        }),
    ));
    rich.apply_font(
        text,
        0..text.len(),
        FontFormat {
            family: "Helvetica".into(),
            half_points: 28,
        },
    );
    let note = rich
        .add_annotation(text, range.clone(), AnnotationKind::Comment, "Unicode")
        .unwrap();
    let ctx = egui::Context::default();
    super::super::install_fonts(&ctx);
    // Authored families requested in the first frame are available next frame.
    for _ in 0..2 {
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            let layout = super::super::job(
                ui,
                text,
                Some(&rich),
                &Default::default(),
                300.0,
                Default::default(),
            );
            let body = ui.fonts_mut(|fonts| fonts.layout_job(layout));
            let cell = cell_galley(ui, text, Some(&rich), 300.0);
            for galley in [body, cell] {
                assert_eq!(galley.job.text, text);
                assert_eq!(galley.rows.len(), 1);
                let row = &galley.rows[0];
                assert_eq!(row.glyphs.len(), text.chars().count());
                for (glyph, (byte, ch)) in row.glyphs.iter().zip(text.char_indices()) {
                    assert_eq!(glyph.chr, ch);
                    let section = galley
                        .job
                        .sections
                        .iter()
                        .find(|section| section.byte_range.contains(&byte))
                        .unwrap();
                    assert_ne!(section.format.underline, egui::Stroke::NONE);
                    assert!(ui.fonts_mut(|fonts| fonts.has_glyph(&section.format.font_id, ch)));
                    assert!(!glyph.uv_rect.is_nothing(), "missing outline for {ch}");
                }
                assert!(!row.visuals.glyph_vertex_range.is_empty());

                for index in [1, text.chars().count() - 1] {
                    let cursor = egui::text::CCursor::new(index);
                    let pos = galley.pos_from_cursor(cursor).center();
                    assert_eq!(galley.cursor_from_pos(pos.to_vec2()).index, index);
                }
            }
        });
    }
    assert_eq!(rich.annotations()[0].id, note);
    assert_eq!(rich.annotations()[0].range, range);
}

mod editing_acceptance;
