use super::*;
use scribbler::rich_text::{
    CharacterFormat, FontFormat, FormatChange, ParagraphAlignment, ParagraphFormat, TextColor,
};

const STYLED: &str = "A2\nStyled paragraph";
const BODY_TEXT: &str = "Before table\nAfter table";

fn grid() -> Harness {
    let mut harness = Harness::new();
    let table = harness
        .item
        .rich_text
        .as_mut()
        .unwrap()
        .table_mut(harness.table)
        .unwrap();
    for (row, label) in ['A', 'B', 'C'].into_iter().enumerate() {
        for column in 0..3 {
            table.set_cell(row, column, format!("{label}{}", column + 1));
        }
    }
    table.set_cell(0, 1, STYLED);
    let mut rich = RichText::default();
    rich.apply(
        STYLED,
        3..STYLED.len(),
        FormatChange::Set(CharacterFormat {
            bold: true,
            foreground: Some(TextColor::rgb(152, 40, 21)),
            ..Default::default()
        }),
    );
    rich.apply_font(
        STYLED,
        3..STYLED.len(),
        FontFormat {
            family: "Arial".into(),
            half_points: 42,
        },
    );
    rich.apply_paragraph_style(
        3,
        ParagraphFormat {
            alignment: ParagraphAlignment::Right,
            ..Default::default()
        },
    );
    assert!(table.set_cell_formatting(0, 1, rich));
    harness
}

fn assert_formatting(table: &Table, row: usize, column: usize) {
    let text = &table.rows()[row][column];
    let start = text.find("Styled paragraph").unwrap();
    let rich = table.cell_formatting(row, column).unwrap();
    assert!(rich.format_at(start).bold);
    assert_eq!(
        rich.format_at(start).foreground,
        Some(TextColor::rgb(152, 40, 21))
    );
    assert_eq!(rich.fonts()[0].format.half_points, 42);
    assert_eq!(rich.fonts()[0].range.start, start);
    assert_eq!(
        rich.paragraph_style_at(start).unwrap().alignment,
        ParagraphAlignment::Right
    );
}

fn assert_geometry(table: &Table, height: usize, width: usize) {
    assert_eq!((table.row_count(), table.column_count()), (3, 3));
    assert!(table.is_valid());
    let span = table.cell_span(height - 1, width - 1).unwrap();
    assert_eq!(
        (span.row, span.column, span.height, span.width),
        (0, 0, height, width)
    );
}

fn set_selection(harness: &Harness, positions: &[(usize, usize)]) {
    let anchor = harness.cell(positions[0].0, positions[0].1);
    let _ = harness.ctx.run_ui(RawInput::default(), |ui| {
        select(
            ui,
            harness.editor,
            Selection {
                anchor,
                positions: positions.to_vec(),
            },
        );
    });
}

fn apply(harness: &mut Harness, command: Command) -> bool {
    let cell = harness.cell(0, 0);
    let mut changed = false;
    let _ = harness.ctx.run_ui(RawInput::default(), |ui| {
        ui.add_enabled_ui(harness.enabled, |ui| {
            changed = Edit { cell, command }.apply(
                ui,
                harness.editor,
                harness.item.rich_text.as_mut().unwrap(),
            );
        });
    });
    changed
}

fn pointer(
    harness: &mut Harness,
    position: Pos2,
    button: PointerButton,
    pressed: bool,
    modifiers: Modifiers,
) -> FullOutput {
    harness.run(
        vec![
            Event::PointerMoved(position),
            Event::PointerButton {
                pos: position,
                button,
                pressed,
                modifiers,
            },
        ],
        modifiers,
    )
}

fn select_cell(harness: &mut Harness, label: &str, modifiers: Modifiers) {
    let output = harness.run(Vec::new(), Modifiers::NONE);
    let position =
        widget_position(&output, label).unwrap_or_else(|| panic!("missing cell {label}"));
    pointer(harness, position, PointerButton::Primary, true, modifiers);
    pointer(harness, position, PointerButton::Primary, false, modifiers);
}

fn open_controls(harness: &mut Harness, output: &FullOutput, context: bool) -> FullOutput {
    let table = if context {
        output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Table" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap()
    } else {
        widget_position(output, "Table").unwrap()
    };
    let output = harness.click(table, PointerButton::Primary);
    harness.click(
        widget_position(&output, "Table…").unwrap(),
        PointerButton::Primary,
    )
}

#[test]
fn rich_text_a04_horizontal_merge_preserves_unselected_cell_and_origin() {
    let mut harness = Harness::new();
    let table = harness
        .item
        .rich_text
        .as_mut()
        .unwrap()
        .table_mut(harness.table)
        .unwrap();
    assert!(table.set_cell(0, 1, ""));
    harness.focus(0, 0);
    set_selection(&harness, &[(0, 0), (0, 1)]);
    assert!(apply(&mut harness, MergeCells));
    assert_geometry(harness.table(), 1, 2);
    let merged_text = harness.table().rows()[0][0].clone();
    assert_eq!(merged_text.trim_end_matches('\n'), "Cell 00");
    assert_eq!(harness.table().rows()[0][2], "Cell 02");

    harness.focus(0, 2);
    let neighbor = harness.cell(0, 2).widget(harness.editor);
    super::super::super::place_caret(&harness.ctx, neighbor, "Cell 02".len());
    harness.run(vec![Event::Text(" edited".into())], Modifiers::NONE);
    assert_eq!(harness.table().rows()[0][2], "Cell 02 edited");

    assert!(apply(&mut harness, AddColumnAfter));
    assert_eq!(harness.table().horizontal_merge_width(0, 0), 3);
    assert!(apply(&mut harness, DeleteColumn));
    assert_geometry(harness.table(), 1, 2);

    assert!(apply(&mut harness, SplitCells));
    assert!(harness.table().horizontal_merges().is_empty());
    assert_eq!(
        harness.table().rows()[0],
        [merged_text, String::new(), "Cell 02 edited".into()]
    );
}

#[test]
fn tm_t01_whole_and_partial_horizontal_selections() {
    for partial in [false, true] {
        let mut harness = grid();
        let original = harness.table().clone();
        if partial {
            let output = harness.run(Vec::new(), Modifiers::NONE);
            let start = widget_position(&output, "A1").unwrap();
            let end = widget_position(&output, STYLED).unwrap();
            pointer(
                &mut harness,
                start,
                PointerButton::Primary,
                true,
                Modifiers::NONE,
            );
            harness.run(vec![Event::PointerMoved(end)], Modifiers::NONE);
            pointer(
                &mut harness,
                end,
                PointerButton::Primary,
                false,
                Modifiers::NONE,
            );
        } else {
            select_cell(&mut harness, "A1", Modifiers::NONE);
            select_cell(&mut harness, STYLED, Modifiers::COMMAND);
        }
        let output = if partial {
            harness.run(Vec::new(), Modifiers::NONE)
        } else {
            harness.open_context(0, 1)
        };
        let output = open_controls(&mut harness, &output, !partial);
        assert_eq!(harness.table(), &original);
        let button = widget_position(&output, "Merge Cells").unwrap();
        harness.click(button, PointerButton::Primary);
        assert_geometry(harness.table(), 1, 2);
        assert_eq!(harness.table().rows()[0][0], format!("A1\n{STYLED}"));
        assert_formatting(harness.table(), 0, 0);
        assert_eq!(harness.item.text, BODY_TEXT);
        assert_eq!(harness.table().rows()[0][2], "A3");
        assert_eq!(harness.table().rows()[1..], original.rows()[1..]);
    }
}

#[test]
fn tm_t02_vertical_rectangle_and_full_rows() {
    for (width, expected) in [
        (1, "A1\nB1".to_owned()),
        (2, format!("A1\n{STYLED}\nB1\nB2")),
        (3, format!("A1\n{STYLED}\nA3\nB1\nB2\nB3")),
    ] {
        let mut harness = grid();
        let original = harness.table().clone();
        let positions = (0..2)
            .flat_map(|row| (0..width).map(move |column| (row, column)))
            .collect::<Vec<_>>();
        set_selection(&harness, &positions);
        assert!(apply(&mut harness, MergeCells));
        assert_geometry(harness.table(), 2, width);
        assert_eq!(harness.table().rows()[0][0], expected);
        assert_formatting(harness.table(), 0, usize::from(width == 1));
        for (row, old_cells) in original.rows().iter().enumerate() {
            for (column, old) in old_cells.iter().enumerate() {
                if row >= 2 || column >= width {
                    assert_eq!(&harness.table().rows()[row][column], old);
                }
            }
        }
    }
}

#[test]
fn tm_t03_ineligible_selections_and_stale_invocation() {
    for positions in [
        &[(0, 0)][..],
        &[(0, 0), (1, 1)],
        &[(0, 0), (0, 2)],
        &[(0, 0), (0, 1), (1, 0)],
    ] {
        let mut harness = grid();
        let original = harness.table().clone();
        set_selection(&harness, &[(0, 0), (0, 1)]);
        assert!(original.merge_footprint(&[(0, 0), (0, 1)]).is_some());
        set_selection(&harness, positions);
        assert!(!apply(&mut harness, MergeCells));
        assert_eq!(harness.table(), &original);
    }
    for outside in [true, false] {
        let mut harness = grid();
        let original = harness.table().clone();
        set_selection(&harness, &[(0, 0), (0, 1)]);
        if outside {
            super::super::super::place_caret(&harness.ctx, harness.editor, 4);
            harness
                .ctx
                .memory_mut(|memory| memory.request_focus(harness.editor));
        } else {
            harness.enabled = false;
        }
        assert!(!apply(&mut harness, MergeCells));
        assert_eq!(harness.table(), &original);
    }

    let mut harness = grid();
    let original = harness.table().clone();
    let output = harness.run(Vec::new(), Modifiers::NONE);
    let start = widget_position(&output, "A1").unwrap();
    let outside = widget_position(&output, BODY_TEXT).unwrap();
    pointer(
        &mut harness,
        start,
        PointerButton::Primary,
        true,
        Modifiers::NONE,
    );
    harness.run(vec![Event::PointerMoved(outside)], Modifiers::NONE);
    pointer(
        &mut harness,
        outside,
        PointerButton::Primary,
        false,
        Modifiers::NONE,
    );
    assert!(!apply(&mut harness, MergeCells));
    assert_eq!(harness.table(), &original);
}

fn rectangle() -> Harness {
    let mut harness = grid();
    let table = harness
        .item
        .rich_text
        .as_mut()
        .unwrap()
        .table_mut(harness.table)
        .unwrap();
    assert_eq!(
        table.merge_cells(&[(0, 0), (0, 1), (1, 0), (1, 1)]),
        Some((0, 0))
    );
    harness
}

#[test]
fn tm_t04_merged_footprint_counts_in_full() {
    let mut harness = rectangle();
    let before = harness.table().clone();
    set_selection(&harness, &[(0, 0), (0, 2)]);
    assert!(!apply(&mut harness, MergeCells));
    assert_eq!(harness.table(), &before);

    let mut harness = rectangle();
    set_selection(&harness, &[(0, 0), (0, 2), (1, 2)]);
    assert!(apply(&mut harness, MergeCells));
    assert_geometry(harness.table(), 2, 3);
    assert_eq!(
        harness.table().rows()[0][0],
        format!("A1\n{STYLED}\nB1\nB2\nA3\nB3")
    );
    assert_formatting(harness.table(), 0, 0);
}

#[test]
fn tm_t05_split_targets_and_preserves_neighbors() {
    for (text_selected, neighbors) in [(false, false), (true, false), (true, true)] {
        let mut harness = rectangle();
        let before = harness.table().clone();
        harness.focus(0, 0);
        if text_selected {
            let widget = harness.cell(0, 0).widget(harness.editor);
            let mut state = egui::TextEdit::load_state(&harness.ctx, widget).unwrap();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(2),
                    egui::text::CCursor::new(6),
                )));
            state.store(&harness.ctx, widget);
        }
        if neighbors {
            set_selection(&harness, &[(0, 0), (0, 2), (1, 2)]);
        }
        let output = harness.run(Vec::new(), Modifiers::NONE);
        let output = open_controls(&mut harness, &output, false);
        harness.click(
            widget_position(&output, "Split Cells").unwrap(),
            PointerButton::Primary,
        );
        assert!(harness.table().horizontal_merges().is_empty());
        assert_eq!(harness.table().rows(), before.rows());
        assert_formatting(harness.table(), 0, 0);
    }
    for case in 0..3 {
        let mut harness = rectangle();
        let before = harness.table().clone();
        set_selection(&harness, if case == 0 { &[(0, 2)] } else { &[(0, 0)] });
        if case == 1 {
            harness
                .ctx
                .memory_mut(|memory| memory.request_focus(harness.editor));
        }
        if case == 2 {
            harness.enabled = false;
        }
        assert!(!apply(&mut harness, SplitCells));
        assert_eq!(harness.table(), &before);
    }
}

#[test]
fn tm_t06_undo_redo_and_project_reopen() {
    for (command, positions, label) in [
        (MergeCells, &[(0, 0), (0, 1)][..], "Merge Cells"),
        (
            MergeCells,
            &[(0, 0), (0, 1), (1, 0), (1, 1)][..],
            "Merge Cells",
        ),
        (SplitCells, &[(0, 0)][..], "Split Cells"),
    ] {
        let mut harness = if matches!(command, SplitCells) {
            rectangle()
        } else {
            grid()
        };
        let document = harness.item.id;
        harness.editor = Id::new(("body", document, false));
        let mut workspace = crate::Workspace::blank();
        let root = workspace.project.items[0].id;
        let original = harness.item.rich_text.clone();
        assert!(workspace.project.insert(harness.item.clone(), root, None));
        let run = |workspace: &mut crate::Workspace, events, modifiers| {
            harness.ctx.run_ui(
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
        let click = |workspace: &mut crate::Workspace, position| {
            let event = |pressed| Event::PointerButton {
                pos: position,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            run(
                workspace,
                vec![Event::PointerMoved(position), event(true)],
                Modifiers::NONE,
            );
            run(workspace, vec![event(false)], Modifiers::NONE);
            run(workspace, Vec::new(), Modifiers::NONE)
        };
        run(&mut workspace, Vec::new(), Modifiers::NONE);
        harness
            .ctx
            .memory_mut(|memory| memory.request_focus(harness.cell(0, 0).widget(harness.editor)));
        run(&mut workspace, Vec::new(), Modifiers::NONE);
        set_selection(&harness, positions);
        let output = run(&mut workspace, Vec::new(), Modifiers::NONE);
        let output = click(&mut workspace, widget_position(&output, "Table").unwrap());
        let output = click(&mut workspace, widget_position(&output, "Table…").unwrap());
        click(&mut workspace, widget_position(&output, label).unwrap());
        let contents = |workspace: &crate::Workspace| {
            workspace.project.get(document).unwrap().rich_text.clone()
        };
        let changed = contents(&workspace);
        assert_ne!(changed, original);
        assert_formatting(&changed.as_ref().unwrap().tables()[0], 0, 0);
        for (modifiers, expected) in [
            (Modifiers::COMMAND, &original),
            (Modifiers::COMMAND | Modifiers::SHIFT, &changed),
        ] {
            run(&mut workspace, vec![key(Key::Z, modifiers)], modifiers);
            assert_eq!(&contents(&workspace), expected);
            let active = remembered(&harness.ctx, harness.editor).unwrap();
            assert!(
                harness
                    .ctx
                    .memory(|memory| memory.has_focus(active.widget(harness.editor)))
            );
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("scribbler-merged-table-{}.scribbler", Uuid::new_v4()));
        workspace.project.write_new(&path).unwrap();
        let reopened = Project::read(&path);
        std::fs::remove_file(path).unwrap();
        let reopened = reopened.unwrap();
        let item = reopened.get(document).unwrap();
        assert_eq!(item.rich_text, changed);
        assert_eq!(item.text, BODY_TEXT);
    }
}
