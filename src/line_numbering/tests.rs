use super::*;
use crate::{FocusView, ReferenceBodyView, Workspace};
use egui::{Context, Event, Modifiers, RawInput, Rect, Shape, epaint::TextShape, vec2};
use scribbler::{
    project::{Item, Kind, Project},
    rich_text::RichText,
};
use uuid::Uuid;

fn frame(
    context: &Context,
    width: f32,
    events: Vec<Event>,
    mut draw: impl FnMut(&mut egui::Ui),
) -> Vec<TextShape> {
    context
        .run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1000.0))),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| draw(ui));
            },
        )
        .shapes
        .into_iter()
        .filter_map(|clipped| match clipped.shape {
            Shape::Text(shape) => Some(shape),
            _ => None,
        })
        .collect()
}

fn labels_in(shapes: &[TextShape]) -> Vec<usize> {
    shapes
        .iter()
        .filter_map(|shape| shape.galley.text().parse().ok())
        .collect()
}

fn click_command(context: &Context, workspace: &mut Workspace, title: &str) {
    let shapes = frame(context, 900.0, vec![], |ui| {
        workspace.line_number_commands(ui)
    });
    let shape = shapes
        .iter()
        .find(|shape| shape.galley.text() == title)
        .unwrap();
    let pos = shape.pos + shape.galley.size() / 2.0;
    let event = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for events in [
        vec![Event::PointerMoved(pos), event(true)],
        vec![event(false)],
    ] {
        frame(context, 900.0, events, |ui| {
            workspace.line_number_commands(ui)
        });
    }
}

fn text() -> String {
    (1..=10)
        .map(|n| format!("Paragraph {n}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn editor_line_numbering_a01_wrap_soft_break_and_interval() {
    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    let item = workspace.project.get_mut(id).unwrap();
    let authored = format!("{}é\n", "A long first paragraph ".repeat(8));
    item.text = format!("{authored}{}", text());
    let mut rich = RichText::default();
    assert!(rich.mark_soft_break(&item.text, authored.len() - 1));
    item.rich_text = Some(rich);
    let context = Context::default();
    click_command(&context, &mut workspace, "Show Line Numbers");

    let draw = |workspace: &mut Workspace, width| {
        frame(&context, width, vec![], |ui| {
            workspace.edit_text_item(ui, id, false)
        })
    };
    let wide = draw(&mut workspace, 900.0);
    let narrow = draw(&mut workspace, 380.0);
    assert_eq!(labels_in(&wide), (1..=10).collect::<Vec<_>>());
    assert_eq!(labels_in(&narrow), labels_in(&wide));
    let find = |shapes: &[TextShape], needle: &str| {
        shapes
            .iter()
            .position(|shape| {
                let text = shape.galley.text();
                if needle.bytes().all(|byte| byte.is_ascii_digit()) {
                    text == needle
                } else {
                    text.starts_with(needle)
                }
            })
            .unwrap()
    };
    let wide_body = &wide[find(&wide, "A long first")];
    let narrow_body = &narrow[find(&narrow, "A long first")];
    assert!(narrow_body.galley.rows.len() > wide_body.galley.rows.len());
    let first = &narrow[find(&narrow, "1")];
    assert_eq!(first.pos.y, narrow_body.pos.y);
    assert!(first.pos.x + first.galley.size().x < narrow_body.pos.x);
    let second = &narrow[find(&narrow, "2")];
    let second_paragraph = narrow_body
        .galley
        .rows
        .iter()
        .find(|row| row.text().starts_with("Paragraph 2"))
        .unwrap();
    assert_eq!(second.pos.y, narrow_body.pos.y + second_paragraph.pos.y);

    click_command(&context, &mut workspace, "Only Count Every Fifth Line");
    assert_eq!(labels_in(&draw(&mut workspace, 380.0)), [1, 5, 10]);
}

#[test]
fn editor_line_numbering_a02_split_scope_layout_and_reopen() {
    let mut workspace = Workspace::blank();
    let first = workspace.selected.unwrap();
    workspace.project.get_mut(first).unwrap().text = text();
    let mut second_item = Item::new("Second", Kind::Text);
    second_item.text = text();
    let second = second_item.id;
    workspace.project.items[0].children.push(second_item);
    workspace.open_in_pane(Some(second), true);
    let context = Context::default();
    workspace.active_secondary = false;
    click_command(&context, &mut workspace, "Show Line Numbers");
    click_command(&context, &mut workspace, "Only Count Every Fifth Line");
    assert_eq!(
        workspace.project.editor_line_numbers.panes,
        [
            LineNumberSettings {
                enabled: true,
                interval: 5
            },
            LineNumberSettings::default(),
        ]
    );
    workspace.active_secondary = true;
    assert!(
        labels_in(&frame(&context, 900.0, vec![], |ui| {
            workspace.edit_text_item(ui, second, true);
        }))
        .is_empty()
    );

    let captured = workspace.current_layout();
    let serialized = serde_json::to_vec(&captured).unwrap();
    workspace.active_secondary = false;
    click_command(&context, &mut workspace, "Show Line Numbers");
    assert!(!workspace.project.editor_line_numbers.panes[0].enabled);
    workspace.restore_layout(serde_json::from_slice(&serialized).unwrap());
    assert_eq!(workspace.current_layout(), captured);

    let path = std::env::temp_dir().join(format!("line-numbers-{}.scbr", Uuid::new_v4()));
    assert!(
        workspace.save_project_at(path.clone(), false, false),
        "{:?}",
        workspace.problem
    );
    let mut reopened = Workspace::blank();
    reopened.load(Project::read(&path).unwrap(), path.clone());
    std::fs::remove_file(path).unwrap();
    assert_eq!(reopened.selected, Some(first));
    assert_eq!(reopened.secondary, Some(second));
    assert_eq!(
        reopened.project.editor_line_numbers,
        captured.editor_line_numbers
    );
    for (id, split, expected) in [(first, false, &[1, 5, 10][..]), (second, true, &[][..])] {
        let shapes = frame(&context, 900.0, vec![], |ui| {
            reopened.edit_text_item(ui, id, split)
        });
        assert_eq!(labels_in(&shapes), expected);
    }
}

#[test]
fn editor_line_numbering_a03_page_view_gates_toggle_and_allows_edits() {
    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    workspace.project.get_mut(id).unwrap().text = text();
    let context = Context::default();
    click_command(&context, &mut workspace, "Show Line Numbers");
    click_command(&context, &mut workspace, "Only Count Every Fifth Line");
    let mut page_choice = workspace.page_choice(false);
    page_choice.enabled = true;
    workspace.set_page_choice(false, page_choice);
    let previous_settings = workspace.project.editor_line_numbers;
    click_command(&context, &mut workspace, "Show Line Numbers");
    assert_eq!(workspace.project.editor_line_numbers, previous_settings);

    let body = egui::Id::new(("body", id, false));
    frame(&context, 900.0, vec![], |ui| {
        workspace.edit_text_item(ui, id, false)
    });
    context.memory_mut(|memory| memory.request_focus(body));
    let shapes = frame(
        &context,
        900.0,
        vec![Event::Text("Inserted".into())],
        |ui| {
            workspace.edit_text_item(ui, id, false);
        },
    );
    assert!(labels_in(&shapes).is_empty());
    assert!(workspace.project.get(id).unwrap().text.contains("Inserted"));

    page_choice.enabled = false;
    workspace.set_page_choice(false, page_choice);
    let shapes = frame(&context, 900.0, vec![], |ui| {
        workspace.edit_text_item(ui, id, false)
    });
    assert_eq!(labels_in(&shapes), [1, 5, 10]);
    assert!(workspace.project.get(id).unwrap().text.contains("Inserted"));
    click_command(&context, &mut workspace, "Show Line Numbers");
    assert!(!workspace.project.editor_line_numbers.panes[0].enabled);
}

#[test]
fn editor_line_numbering_a04_records_boundaries_and_additional_surfaces() {
    let mut workspace = Workspace::blank();
    let first = workspace.selected.unwrap();
    workspace.project.get_mut(first).unwrap().text = "Alpha\n\nBeta\n".into();
    let mut second_item = Item::new("Second", Kind::Text);
    second_item.text = "Gamma\nDelta\nEpsilon".into();
    let second = second_item.id;
    workspace.project.items[0].children.push(second_item);
    let context = Context::default();
    click_command(&context, &mut workspace, "Show Line Numbers");
    let shapes = frame(&context, 900.0, vec![], |ui| {
        workspace.continuous_editor(ui, vec![first, second], "Scrivenings", false);
    });
    assert_eq!(labels_in(&shapes), [1, 2, 3, 4, 1, 2, 3]);

    let body = egui::Id::new("secondary text surface");
    let reference = frame(&context, 900.0, vec![], |ui| {
        workspace.draw_reference_body(
            ui,
            first,
            body,
            false,
            false,
            ReferenceBodyView::QuickReference(Default::default(), &mut false),
        );
    });
    assert!(labels_in(&reference).is_empty());
    use scribbler::preferences::{CopyholderPlacement, CopyholderSession, OpenCopyholder};
    workspace.copyholders.restore(
        &workspace.project,
        CopyholderSession {
            open: [
                Some(OpenCopyholder {
                    item: first,
                    placement: CopyholderPlacement::Above,
                    divider_points: Some(700),
                }),
                None,
            ],
            ..Default::default()
        },
    );
    workspace.project.editor_line_numbers.copyholders[0] = LineNumberSettings {
        enabled: true,
        interval: 1,
    };
    let draw_copyholder = |workspace: &mut Workspace| {
        frame(&context, 900.0, vec![], |ui| {
            workspace.draw_copyholder(ui, false)
        })
    };
    draw_copyholder(&mut workspace);
    let copyholder = draw_copyholder(&mut workspace);
    assert_eq!(
        labels_in(&copyholder),
        [1, 2, 3, 4],
        "Copyholder shapes: {:?}",
        copyholder
            .iter()
            .map(|shape| (shape.galley.text(), shape.pos))
            .collect::<Vec<_>>()
    );

    workspace.focus = Some(FocusView {
        previous_fullscreen: false,
        paper_width: 700.0,
        dim: 0.0,
    });
    let composition = frame(&context, 900.0, vec![], |ui| {
        workspace.edit_text_item(ui, first, false);
    });
    assert!(labels_in(&composition).is_empty());
}
