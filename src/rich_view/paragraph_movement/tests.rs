use super::*;
use crate::{Workspace, find_view, scrivenings};
use egui::{Context, Event, FullOutput, Modifiers, Pos2, RawInput, Rect, Shape};
use scribbler::{
    organization::ReferenceTarget,
    project::Kind,
    rich_text::{AnnotationKind, FormatChange, ParagraphAlignment, ParagraphFormat, RichText},
};
use std::ops::Range;

const TEXT: &str = "Before\nMïddle paragraph\nAfter";

struct Fixture {
    ctx: Context,
    workspace: Workspace,
    document: Uuid,
    body: Id,
    table: Uuid,
}

impl Fixture {
    fn new(text: &str, anchor: usize) -> Self {
        let mut item = Item::new("Manuscript", Kind::Text);
        item.text = text.into();
        let rich = item.rich_text.insert(RichText::default());
        if let Some(start) = text.find("Mïddle") {
            rich.apply(
                text,
                start..start + "Mïddle".len(),
                FormatChange::Italic(true),
            );
        }
        let table = rich.insert_table_at(text, anchor, 2, 2).unwrap();
        let grid = rich.table_mut(table).unwrap();
        for (row, cells) in [["One", "Two"], ["Three", "Four"]].into_iter().enumerate() {
            for (column, value) in cells.into_iter().enumerate() {
                assert!(grid.set_cell(row, column, value));
            }
        }
        let mut cell_style = RichText::default();
        cell_style.apply("One", 0..3, FormatChange::Bold(true));
        assert!(grid.set_cell_formatting(0, 0, cell_style));
        Self::from_item(item, table)
    }

    fn ordinary(text: &str) -> Self {
        let mut item = Item::new("Manuscript", Kind::Text);
        item.text = text.into();
        Self::from_item(item, Uuid::nil())
    }

    fn from_item(item: Item, table: Uuid) -> Self {
        let document = item.id;
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        assert!(workspace.project.insert(item, draft, None));
        workspace.open_in_pane(Some(document), false);
        let body = scrivenings::body_id(document, false);
        let mut fixture = Self {
            ctx: Context::default(),
            workspace,
            document,
            body,
            table,
        };
        fixture.draw(Vec::new(), true);
        fixture
    }

    fn item(&self) -> &Item {
        self.workspace.project.get(self.document).unwrap()
    }

    fn rich(&self) -> &RichText {
        self.item().rich_text.as_ref().unwrap()
    }

    fn assert_document(&self, text: &str, rich: &RichText) {
        assert_eq!(self.item().text, text);
        assert_eq!(self.rich(), rich);
    }

    fn draw(&mut self, events: Vec<Event>, writable: bool) -> FullOutput {
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        self.ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1300.0, 900.0))),
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                self.workspace.toolbar(ui);
                ui.add_enabled_ui(writable, |ui| {
                    self.workspace.edit_text_item(ui, self.document, false)
                });
            },
        )
    }

    fn select(&mut self, range: Range<usize>) {
        find_view::select_editor(&self.ctx, self.body, &self.item().text, range);
        self.ctx
            .memory_mut(|memory| memory.request_focus(self.body));
    }

    fn click_label(&mut self, label: &str) {
        let output = self.draw(Vec::new(), true);
        let pos = text_position(&output, label);
        for pressed in [true, false] {
            self.draw(
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
                true,
            );
        }
    }

    fn menu_move(&mut self, label: &str) {
        for label in ["Edit", "Move", label] {
            self.click_label(label);
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers, writable: bool) {
        for pressed in [true, false] {
            self.draw(
                vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }],
                writable,
            );
        }
    }

    fn undo(&mut self, redo: bool) {
        let command = Modifiers::COMMAND;
        self.key(
            Key::Z,
            if redo {
                command | Modifiers::SHIFT
            } else {
                command
            },
            true,
        );
    }
}

fn text_position(output: &FullOutput, label: &str) -> Pos2 {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing text {label}"))
}

#[test]
fn mpat_t01_menu_move_up_undo_redo_and_reopen() {
    let middle = TEXT.find("Mïddle").unwrap();
    let mut fixture = Fixture::new(TEXT, middle - 1);
    let original = fixture.rich().clone();
    let mut expected = original.clone();
    assert!(expected.set_table_anchor(fixture.table, TEXT, TEXT.find("After").unwrap()));
    fixture.select(middle + 1..middle + 1);
    fixture.menu_move("Up");
    fixture.assert_document(TEXT, &expected);
    let output = fixture.draw(Vec::new(), true);
    let body = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Text(text) if text.galley.text() == TEXT => Some(text),
            _ => None,
        })
        .unwrap();
    let paragraph_top = |byte: usize| {
        body.pos.y
            + body
                .galley
                .pos_from_cursor(egui::text::CCursor::new(TEXT[..byte].chars().count()))
                .top()
    };
    let table_top = text_position(&output, "One").y;
    assert!(
        paragraph_top(middle) < table_top && table_top < paragraph_top(TEXT.find("After").unwrap())
    );

    assert!(
        fixture
            .workspace
            .shared_text_history
            .can_replay(fixture.item(), false),
        "undo history missing"
    );
    assert!(
        fixture.ctx.memory(|memory| memory.has_focus(fixture.body)),
        "body lost focus after Move menu"
    );
    fixture.undo(false);
    fixture.assert_document(TEXT, &original);
    fixture.undo(true);
    fixture.assert_document(TEXT, &expected);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("paragraph-movement-{}.scbr", Uuid::new_v4()));
    assert!(fixture.workspace.save_project_with_destination(
        false,
        crate::SaveMode::Manual { snapshots: false },
        |_| Some(path.clone()),
    ));
    let reopened = Project::read(&path);
    std::fs::remove_file(path).unwrap();
    let reopened = reopened.unwrap();
    let item = reopened.get(fixture.document).unwrap();
    assert_eq!(item.text, TEXT);
    assert_eq!(item.rich_text.as_ref(), Some(&expected));
}

#[test]
fn mpat_t02_menu_and_shortcut_move_down_with_partial_selection() {
    let start = TEXT.find("Mïddle").unwrap();
    let original_anchor = TEXT.find("After").unwrap();
    for use_menu in [false, true] {
        let mut fixture = Fixture::new(TEXT, original_anchor);
        let mut expected = fixture.rich().clone();
        assert!(expected.set_table_anchor(fixture.table, TEXT, start));
        let selection = start + 1..start + "Mïddle".len();
        fixture.select(selection.clone());
        if use_menu {
            fixture.menu_move("Down");
        } else {
            fixture.key(Key::ArrowDown, table_structure::movement_modifiers(), true);
        }
        fixture.assert_document(TEXT, &expected);
        assert_eq!(
            cursor_bytes(&fixture.ctx, fixture.body, TEXT),
            Some(selection)
        );
    }
}

#[test]
fn mpat_t03_document_endpoints_and_read_only() {
    let text = "Mïddle";
    for (up, anchor, destination) in [(true, 0, text.len()), (false, text.len(), 0)] {
        let mut fixture = Fixture::new(text, anchor);
        let original = fixture.rich().clone();
        let key = if up { Key::ArrowUp } else { Key::ArrowDown };
        fixture.select(1..text.len());
        fixture.key(key, table_structure::movement_modifiers(), false);
        fixture.assert_document(text, &original);

        fixture.select(1..text.len());
        fixture.key(key, table_structure::movement_modifiers(), true);
        let mut expected = original.clone();
        assert!(expected.set_table_anchor(fixture.table, text, destination));
        fixture.assert_document(text, &expected);
        fixture.key(key, table_structure::movement_modifiers(), true);
        fixture.assert_document(text, &expected);
    }
}

#[test]
fn mpat_t04_shortcut_reorders_rows_with_cell_focus() {
    assert_cell_row_move();
}

fn assert_cell_row_move() {
    let anchor = TEXT.find("Mïddle").unwrap();
    let mut fixture = Fixture::new(TEXT, anchor);
    let output = fixture.draw(Vec::new(), true);
    let pos = text_position(&output, "One");
    for pressed in [true, false] {
        fixture.draw(
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
            true,
        );
    }
    let mut expected = fixture.rich().clone();
    assert!(expected.table_mut(fixture.table).unwrap().move_row(0, 1));
    fixture.key(Key::ArrowDown, table_structure::movement_modifiers(), true);
    fixture.assert_document(TEXT, &expected);
}

#[test]
fn mop_t01_wrapped_paragraph_menu_and_shortcut_preserve_formatting_and_history() {
    let bravo = "Bravo é with enough words to wrap on a narrow manuscript page ".repeat(6);
    let bravo = bravo.trim_end();
    let text = format!("Alpha 🐚\n{bravo}\nCharlie\nDelta");
    let original_start = text.find(bravo).unwrap();
    let style = ParagraphFormat {
        alignment: ParagraphAlignment::Center,
        ..Default::default()
    };
    for up in [true, false] {
        let mut fixture = Fixture::ordinary(&text);
        let rich = fixture
            .workspace
            .project
            .get_mut(fixture.document)
            .unwrap()
            .rich_text
            .get_or_insert_default();
        rich.apply_paragraph_style(original_start, style.clone());
        rich.apply(
            &text,
            original_start..original_start + 5,
            FormatChange::Bold(true),
        );
        assert!(rich.set_link(
            &text,
            original_start..original_start + 5,
            ReferenceTarget::External("https://example.com".into()),
        ));
        let original = rich.clone();
        let output = fixture.draw(Vec::new(), true);
        let body = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(body) if body.galley.text() == text => Some(body),
                _ => None,
            })
            .unwrap();
        assert!(body.galley.rows.len() > 4);
        let end = original_start + if up { 1 } else { 4 };
        fixture.select(original_start + 1..end);
        if up {
            fixture.menu_move("Up");
        } else {
            fixture.key(Key::ArrowDown, table_structure::movement_modifiers(), true);
        }
        let expected = if up {
            format!("{bravo}\nAlpha 🐚\nCharlie\nDelta")
        } else {
            format!("Alpha 🐚\nCharlie\n{bravo}\nDelta")
        };
        assert_eq!(fixture.item().text, expected);
        let start = expected.find(bravo).unwrap();
        assert_eq!(
            cursor_bytes(&fixture.ctx, fixture.body, &expected),
            Some(start..start + bravo.len())
        );
        assert!(fixture.ctx.memory(|memory| memory.has_focus(fixture.body)));
        assert!(fixture.rich().format_at(start).bold);
        assert_eq!(
            fixture.rich().paragraph_style_at(start),
            Some(style.clone())
        );
        assert_eq!(fixture.rich().links()[0].range, start..start + 5);
        assert_eq!(
            fixture
                .workspace
                .shared_text_history
                .action(fixture.item(), false),
            Some(if up {
                "Move Paragraph Up"
            } else {
                "Move Paragraph Down"
            }),
        );
        let moved = fixture.rich().clone();
        fixture.undo(false);
        fixture.assert_document(&text, &original);
        fixture.undo(true);
        fixture.assert_document(&expected, &moved);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "ordinary-paragraph-movement-{}.scbr",
            Uuid::new_v4()
        ));
        assert!(fixture.workspace.save_project_with_destination(
            false,
            crate::SaveMode::Manual { snapshots: false },
            |_| Some(path.clone()),
        ));
        let reopened = Project::read(&path);
        std::fs::remove_file(path).unwrap();
        let reopened = reopened.unwrap();
        let reopened = reopened.get(fixture.document).unwrap();
        assert_eq!(reopened.text, expected);
        assert_eq!(reopened.rich_text.as_ref(), Some(&moved));
    }
}

#[test]
fn mop_t02_selected_block_preserves_soft_break_and_annotation_identity() {
    let text = "Alpha 🐚\nBravo é\nsoft break\nCharlie\nDelta";
    let bravo = text.find("Bravo").unwrap();
    let soft = text.find("\nsoft").unwrap();
    let charlie = text.find("Charlie").unwrap();
    for up in [true, false] {
        let mut fixture = Fixture::ordinary(text);
        let rich = fixture
            .workspace
            .project
            .get_mut(fixture.document)
            .unwrap()
            .rich_text
            .get_or_insert_default();
        assert!(rich.mark_soft_break(text, soft));
        let annotation = rich
            .add_annotation(text, bravo..bravo + 5, AnnotationKind::Comment, "Note")
            .unwrap();
        fixture.select(bravo + 1..charlie + 3);
        fixture.key(
            if up { Key::ArrowUp } else { Key::ArrowDown },
            table_structure::movement_modifiers(),
            true,
        );
        let expected = if up {
            "Bravo é\nsoft break\nCharlie\nAlpha 🐚\nDelta"
        } else {
            "Alpha 🐚\nDelta\nBravo é\nsoft break\nCharlie"
        };
        assert_eq!(fixture.item().text, expected);
        let start = expected.find("Bravo").unwrap();
        let end = expected.find("Charlie").unwrap() + "Charlie".len();
        assert_eq!(
            cursor_bytes(&fixture.ctx, fixture.body, expected),
            Some(start..end)
        );
        assert_eq!(
            fixture.rich().soft_breaks(),
            &[expected.find("\nsoft").unwrap()]
        );
        let comment = &fixture.rich().annotations()[0];
        assert_eq!(comment.id, annotation);
        assert_eq!(comment.range, start..start + 5);
        assert_eq!(comment.body, "Note");
        assert_eq!(
            fixture
                .workspace
                .shared_text_history
                .action(fixture.item(), false),
            Some(if up {
                "Move Paragraphs Up"
            } else {
                "Move Paragraphs Down"
            })
        );
    }
}

#[test]
fn mop_t03_boundaries_trailing_blanks_and_non_lf_separators() {
    for (text, range, key, writable, expected) in [
        ("Alpha\nBravo", 7..7, Key::ArrowUp, true, "Bravo\nAlpha"),
        ("Alpha\nBravo", 1..1, Key::ArrowDown, true, "Bravo\nAlpha"),
        ("Alpha\nBravo", 0..0, Key::ArrowUp, true, "Alpha\nBravo"),
        ("Alpha\nBravo", 11..11, Key::ArrowDown, true, "Alpha\nBravo"),
        ("Alpha\nBravo", 1..1, Key::ArrowDown, false, "Alpha\nBravo"),
        ("", 0..0, Key::ArrowDown, true, ""),
        (
            "Alpha\nBravo\n",
            7..7,
            Key::ArrowDown,
            true,
            "Alpha\n\nBravo",
        ),
        (
            "Alpha\nBravo\n",
            12..12,
            Key::ArrowUp,
            true,
            "Alpha\n\nBravo",
        ),
        (
            "Alpha\nBravo\n\n",
            7..7,
            Key::ArrowDown,
            true,
            "Alpha\n\nBravo\n",
        ),
        (
            "Alpha\n\nBravo",
            6..6,
            Key::ArrowDown,
            true,
            "Alpha\nBravo\n",
        ),
        ("Alpha\r\nBravo", 8..8, Key::ArrowUp, true, "Bravo\r\nAlpha"),
        ("Alpha\rBravo", 8..8, Key::ArrowUp, true, "Bravo\rAlpha"),
        (
            "Alpha\u{2029}Bravo",
            9..9,
            Key::ArrowUp,
            true,
            "Bravo\u{2029}Alpha",
        ),
        (
            "Alpha\nBravo\nCharlie",
            1..6,
            Key::ArrowDown,
            true,
            "Bravo\nAlpha\nCharlie",
        ),
    ] {
        let mut fixture = Fixture::ordinary(text);
        fixture.select(range.clone());
        fixture.key(key, table_structure::movement_modifiers(), writable);
        assert_eq!(fixture.item().text, expected, "{text:?}, {range:?}");
    }
}

#[test]
fn mop_t05_alternate_editors_and_adjacent_table() {
    let text = "Alpha\nBravo\nCharlie";
    let moved = "Bravo\nAlpha\nCharlie";
    for surface in [
        "Split",
        "Page View",
        "Composition",
        "Copyholder",
        "Quick Reference",
        "Script",
    ] {
        let mut fixture = Fixture::ordinary(text);
        let mut typewriter = false;
        if surface == "Split" {
            fixture.workspace.open_in_pane(Some(fixture.document), true);
            fixture.body = scrivenings::body_id(fixture.document, true);
        }
        if surface == "Page View" {
            fixture.workspace.set_page_choice(
                false,
                scribbler::preferences::PageViewChoice {
                    enabled: true,
                    ..Default::default()
                },
            );
        }
        if surface == "Composition" {
            fixture.workspace.focus = Some(crate::FocusView {
                previous_fullscreen: false,
                paper_width: 700.0,
                dim: 0.65,
            });
        }
        if surface == "Script" {
            fixture
                .workspace
                .project
                .get_mut(fixture.document)
                .unwrap()
                .set_script_mode(true, &Default::default());
        }
        let modifiers = table_structure::movement_modifiers();
        for pressed in [None, Some(true), Some(false)] {
            let events = pressed
                .into_iter()
                .map(|pressed| Event::Key {
                    key: Key::ArrowUp,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .collect();
            if pressed == Some(true) {
                fixture.select(7..7);
            }
            let _ = fixture.ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1300.0, 900.0))),
                    modifiers,
                    events,
                    ..Default::default()
                },
                |ui| match surface {
                    "Copyholder" => fixture.workspace.draw_reference_body(
                        ui,
                        fixture.document,
                        fixture.body,
                        false,
                        true,
                        crate::ReferenceBodyView::Copyholder(
                            0,
                            Default::default(),
                            &mut typewriter,
                        ),
                    ),
                    "Quick Reference" => fixture.workspace.draw_reference_body(
                        ui,
                        fixture.document,
                        fixture.body,
                        false,
                        true,
                        crate::ReferenceBodyView::QuickReference(
                            Default::default(),
                            &mut typewriter,
                        ),
                    ),
                    "Composition" => fixture.workspace.focus_view(ui),
                    _ => fixture
                        .workspace
                        .edit_text_item(ui, fixture.document, surface == "Split"),
                },
            );
        }
        assert_eq!(
            fixture.item().text,
            if surface == "Script" { text } else { moved },
            "{surface}"
        );
        if surface != "Script" {
            assert_eq!(
                cursor_bytes(&fixture.ctx, fixture.body, moved),
                Some(0..5),
                "{surface}"
            );
            assert!(
                fixture.ctx.memory(|memory| memory.has_focus(fixture.body)),
                "{surface}"
            );
        }
    }

    let middle = TEXT.find("Mïddle").unwrap();
    let mut fixture = Fixture::new(TEXT, middle - 1);
    let mut expected = fixture.rich().clone();
    assert!(expected.set_table_anchor(fixture.table, TEXT, TEXT.len()));
    fixture.select(middle + 1..TEXT.len() - 1);
    fixture.key(Key::ArrowUp, table_structure::movement_modifiers(), true);
    fixture.assert_document(TEXT, &expected);
    assert_eq!(
        cursor_bytes(&fixture.ctx, fixture.body, TEXT),
        Some(middle..TEXT.len())
    );
    assert_cell_row_move();
}
