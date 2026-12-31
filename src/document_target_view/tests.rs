use super::*;
use crate::{Item, Project};
use std::path::PathBuf;

fn words(count: usize) -> String {
    vec!["word"; count].join(" ")
}

fn standard() -> DocumentTarget {
    DocumentTarget {
        goal: 600,
        minimum: 400,
        allowance: 50,
        show_allowance: true,
        show_overrun: true,
        notify: true,
        ..Default::default()
    }
}

fn key(key: Key, modifiers: Modifiers) -> egui::RawInput {
    egui::RawInput {
        modifiers,
        events: vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }],
        ..Default::default()
    }
}

fn settings_frame(
    workspace: &mut Workspace,
    ctx: &Context,
    key_input: egui::RawInput,
) -> egui::FullOutput {
    ctx.run_ui(key_input, |_| workspace.draw_document_target_settings(ctx))
}

fn shapes_with_text(output: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(shape) if shape.galley.text() == text => {
            Some(shape.pos + shape.galley.rect.center().to_vec2())
        }
        _ => None,
    })
}

#[test]
fn dtt_t01_footer_counts_markers_and_display_switches() {
    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    workspace.project.get_mut(id).unwrap().text = words(399);
    let ctx = Context::default();
    let output = ctx.run_ui(Default::default(), |ui| {
        workspace.edit_text_item(ui, id, false)
    });
    let position = shapes_with_text(&output, "Target…").expect("editor target control");
    for pressed in [true, false] {
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| workspace.edit_text_item(ui, id, false),
        );
    }
    let settings = workspace
        .document_targets
        .settings
        .as_mut()
        .expect("settings opened from footer");
    assert_eq!(settings.document, id);
    settings.target = standard();
    settings.quantities = ["600".into(), "400".into(), "50".into()];
    let _ = settings_frame(&mut workspace, &ctx, Default::default());
    let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
    assert_eq!(workspace.document_target(id), standard());

    for count in [399, 400, 600, 650, 651] {
        workspace.project.get_mut(id).unwrap().text = words(count);
        let output = ctx.run_ui(Default::default(), |ui| {
            workspace.edit_text_item(ui, id, false)
        });
        let live = if count == 399 {
            "(399)".into()
        } else {
            count.to_string()
        };
        assert!(shapes_with_text(&output, &format!("{live} / 600 words")).is_some());
        let progress = standard().progress(count as u64).unwrap();
        assert_eq!(progress.below_minimum, count == 399);
        assert_eq!(progress.minimum_marker, Some(400.0 / 650.0));
        assert_eq!(progress.goal_marker, Some(600.0 / 650.0));
        assert_eq!(progress.overrun.is_some(), count == 651);
        assert_eq!(progress.fill, (count.min(650) as f32 / 650.0));
    }
    let mut target = standard();
    target.show_allowance = false;
    assert!(target.progress(651).unwrap().goal_marker.is_none());
    assert!(target.progress(651).unwrap().overrun.is_some());
    target.show_allowance = true;
    target.show_overrun = false;
    assert!(target.progress(651).unwrap().goal_marker.is_some());
    assert!(target.progress(651).unwrap().overrun.is_none());
    assert_eq!(target.allowance, 50);

    let body = Id::new(("body", id, false));
    let mut state = egui::TextEdit::load_state(&ctx, body).unwrap();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(4),
        )));
    state.store(&ctx, body);
    let output = ctx.run_ui(Default::default(), |ui| {
        workspace.edit_text_item(ui, id, false)
    });
    assert!(shapes_with_text(&output, "1 words").is_some());
    assert!(shapes_with_text(&output, "651 / 600 words").is_none());
    target.unit = DocumentTargetUnit::Characters;
    workspace.apply_document_target(id, target);
    let output = ctx.run_ui(Default::default(), |ui| {
        workspace.edit_text_item(ui, id, false)
    });
    assert!(shapes_with_text(&output, "1 words").is_some());
    assert!(shapes_with_text(&output, "600 characters").is_none());
}

#[test]
fn dtt_t02_crossing_direction_priority_and_focus() {
    let requests = |target, focused, previous, current| {
        let mut requested = Vec::new();
        edited(
            target,
            focused,
            &words(previous),
            &words(current),
            |message| requested.push(message),
        );
        requested
    };
    for (previous, current, result) in [
        (399, 400, "Minimum achieved (400 words)"),
        (400, 399, "Under minimum (400 words)"),
        (599, 600, "Goal achieved (600 words)"),
        (600, 599, "Under goal (600 words)"),
        (650, 651, "Maximum exceeded (650 words)"),
        (651, 650, "Back in target range (650 words)"),
        (399, 651, "Goal achieved (600 words)"),
        (651, 399, "Under goal (600 words)"),
    ] {
        assert_eq!(requests(standard(), true, previous, current), [result]);
    }
    let mut target = standard();
    target.show_allowance = false;
    target.show_overrun = false;
    assert_eq!(
        requests(target, true, 650, 651),
        ["Maximum exceeded (650 words)"]
    );
    assert!(requests(target, false, 650, 651).is_empty());
    assert!(target.progress(651).is_some());
    target.allowance = 0;
    assert_eq!(
        requests(target, true, 600, 601),
        ["Maximum exceeded (600 words)"]
    );
    target.notify = false;
    assert!(requests(target, true, 600, 601).is_empty());
    assert_eq!(target.progress(601).unwrap().fill, 1.0);

    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    let body = Id::new(("body", id, false));
    let ctx = Context::default();
    let target = DocumentTarget {
        unit: DocumentTargetUnit::Characters,
        goal: 3,
        ..standard()
    };
    workspace.apply_document_target(id, target);
    workspace.project.get_mut(id).unwrap().text = "ab".into();
    let mut requested = Vec::new();
    let _ = ctx.run_ui(Default::default(), |ui| {
        workspace.edit_text_item_in(ui, id, false, None, |message| requested.push(message));
    });
    assert!(requested.is_empty());
    ctx.memory_mut(|memory| memory.request_focus(body));
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Text("c".into())],
            ..Default::default()
        },
        |ui| workspace.edit_text_item_in(ui, id, false, None, |message| requested.push(message)),
    );
    assert_eq!(workspace.project.get(id).unwrap().text.chars().count(), 3);
    assert_eq!(requested, ["Goal achieved (3 characters)"]);
    workspace.preferences.page_view.characters = true;
    let output = ctx.run_ui(Default::default(), |ui| {
        workspace.edit_text_item(ui, id, false)
    });
    assert!(shapes_with_text(&output, "(3) / 3 characters").is_some());
    assert_eq!(target.progress(3).unwrap().fill, 3.0 / 53.0);

    let large = DocumentTarget {
        goal: u64::MAX - 1,
        allowance: u64::MAX,
        ..standard()
    };
    assert!(large.crossing(true, u64::MAX - 1, u64::MAX).is_none());
}

#[test]
fn dtt_t03_per_document_settings_undo_and_clear() {
    let mut workspace = Workspace::blank();
    let first = workspace.selected.unwrap();
    let second_item = Item::new("Second", Kind::Text);
    let second = second_item.id;
    let fresh_item = Item::new("Fresh", Kind::Text);
    let fresh = fresh_item.id;
    workspace.project.items[0]
        .children
        .extend([second_item, fresh_item]);
    let character_target = DocumentTarget {
        goal: 10,
        unit: DocumentTargetUnit::Characters,
        minimum: 20,
        allowance: 15,
        ..standard()
    };
    workspace.apply_document_target(first, character_target);
    workspace.apply_document_target(second, standard());
    workspace.open_document_target(fresh);
    assert_eq!(
        workspace
            .document_targets
            .settings
            .take()
            .unwrap()
            .target
            .unit,
        DocumentTargetUnit::Words
    );
    let geom = character_target.progress(19).unwrap();
    assert_eq!(geom.minimum_marker, geom.goal_marker);
    assert!(geom.below_minimum);
    let mut messages = Vec::new();
    edited(
        character_target,
        true,
        "a".repeat(19).as_str(),
        "a".repeat(20).as_str(),
        |message| messages.push(message),
    );
    assert_eq!(messages, ["Minimum achieved (20 characters)"]);

    let ctx = Context::default();
    workspace.open_document_target(first);
    workspace.selected = Some(second);
    let settings = workspace.document_targets.settings.as_mut().unwrap();
    settings.quantities = ["12".into(), "5".into(), "3".into()];
    settings.target = DocumentTarget::default();
    let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
    assert_eq!(workspace.document_target(first).goal, 12);
    assert_eq!(workspace.document_target(second), standard());
    let _ = ctx.run_ui(key(Key::Z, Modifiers::COMMAND), |ui| {
        workspace.project_metadata_history_shortcut(ui)
    });
    assert_eq!(workspace.document_target(first), character_target);

    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(".dtt-{}.project", Uuid::new_v4()));
    workspace.project.write_new(&path).unwrap();
    workspace.load(Project::read(&path).unwrap(), path.clone());
    assert_eq!(workspace.document_target(first), character_target);
    assert_eq!(workspace.document_target(second), standard());
    workspace.open_document_target(first);
    workspace
        .document_targets
        .settings
        .as_mut()
        .unwrap()
        .quantities[0] = "0".into();
    let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
    assert!(workspace.manual_save(false));
    workspace.load(Project::read(&path).unwrap(), path.clone());
    std::fs::remove_file(path).unwrap();
    let cleared = DocumentTarget {
        goal: 0,
        ..character_target
    };
    assert_eq!(workspace.document_target(first), cleared);
    assert_eq!(workspace.document_target(second), standard());
    assert!(cleared.progress(19).is_none());
    assert!(cleared.crossing(true, 19, 20).is_none());
    workspace.open_document_target(first);
    assert_eq!(
        workspace.document_targets.settings.unwrap().validated(),
        Some(cleared)
    );
}

#[test]
fn dtt_t04_validation_and_canceled_edits() {
    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    workspace.apply_document_target(id, standard());
    let ctx = Context::default();
    let mut index = 0;
    for field in 0..3 {
        for invalid in ["", "0.5", "-1", "text", "18446744073709551616"] {
            workspace.open_document_target(id);
            workspace
                .document_targets
                .settings
                .as_mut()
                .unwrap()
                .quantities[field] = invalid.into();
            let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
            let output = settings_frame(&mut workspace, &ctx, Default::default());
            assert!(
                shapes_with_text(&output, "Enter a nonnegative whole number in range.").is_some()
            );
            assert_eq!(workspace.document_target(id).goal, 600 + index);
            if index == 0 {
                let _ = settings_frame(&mut workspace, &ctx, key(Key::Escape, Modifiers::NONE));
                assert!(workspace.document_targets.settings.is_none());
                workspace.open_document_target(id);
                let settings = workspace.document_targets.settings.as_ref().unwrap();
                assert_eq!(settings.validated(), Some(standard()));
                if field == 2 && invalid == "18446744073709551616" {
                    workspace
                        .document_targets
                        .settings
                        .as_mut()
                        .unwrap()
                        .quantities[0] = "601".into();
                    let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
                    index = 1;
                }
            }
        }
    }
    workspace.open_document_target(id);
    workspace
        .document_targets
        .settings
        .as_mut()
        .unwrap()
        .quantities[0] = "0".into();
    let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
    assert_eq!(
        workspace.document_target(id),
        DocumentTarget {
            goal: 0,
            ..standard()
        }
    );
}

#[test]
fn gdt_t01_outliner_edit_undo_validation_and_save() {
    let mut workspace = Workspace::blank();
    let chapter = Item::new("Chapter", Kind::Folder);
    let id = chapter.id;
    let neighbor = workspace.project.items[0].children[0].id;
    workspace.project.items[0].children.push(chapter);
    let original = DocumentTarget {
        goal: 12,
        minimum: 4,
        allowance: 3,
        show_allowance: true,
        show_overrun: false,
        notify: true,
        ..Default::default()
    };
    workspace.apply_document_target(id, original);
    workspace.apply_document_target(neighbor, standard());

    let ctx = Context::default();
    workspace.edit_outline_target(Some(OutlineTargetEdit::Quantity(id)));
    workspace
        .document_targets
        .settings
        .as_mut()
        .unwrap()
        .quantities[0] = "18".into();
    let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
    let words = DocumentTarget {
        goal: 18,
        ..original
    };
    assert_eq!(workspace.document_target(id), words);
    workspace.edit_outline_target(Some(OutlineTargetEdit::Unit(
        id,
        DocumentTargetUnit::Characters,
    )));
    let fresh = Item::new("Fresh", Kind::Text);
    let fresh_id = fresh.id;
    workspace.project.items[0].children.push(fresh);
    workspace.open_document_target(fresh_id);
    assert_eq!(
        workspace
            .document_targets
            .settings
            .take()
            .unwrap()
            .target
            .unit,
        DocumentTargetUnit::Characters,
    );
    workspace.open_document_target(id);
    assert_eq!(
        workspace
            .document_targets
            .settings
            .take()
            .unwrap()
            .validated()
            .unwrap(),
        DocumentTarget {
            unit: DocumentTargetUnit::Characters,
            ..words
        }
    );
    assert_eq!(workspace.document_target(neighbor), standard());

    let _ = ctx.run_ui(key(Key::Z, Modifiers::COMMAND), |ui| {
        workspace.project_metadata_history_shortcut(ui)
    });
    assert_eq!(workspace.document_target(id), words);
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(".gdt-{}.project", Uuid::new_v4()));
    workspace.project.write_new(&path).unwrap();
    workspace.load(Project::read(&path).unwrap(), path.clone());
    std::fs::remove_file(path).unwrap();
    assert_eq!(workspace.document_target(id), words);
    assert_eq!(workspace.document_target(neighbor), standard());
    workspace.edit_outline_target(Some(OutlineTargetEdit::Quantity(id)));

    for invalid in ["", "-1", "1.5", "abc", "18446744073709551616"] {
        workspace
            .document_targets
            .settings
            .as_mut()
            .unwrap()
            .quantities[0] = invalid.into();
        let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
        let feedback = settings_frame(&mut workspace, &ctx, Default::default());
        assert!(
            shapes_with_text(&feedback, "Enter a nonnegative whole number in range.").is_some()
        );
        assert_eq!(workspace.document_target(id), words);
    }
    workspace
        .document_targets
        .settings
        .as_mut()
        .unwrap()
        .quantities[0] = "21".into();
    let _ = settings_frame(&mut workspace, &ctx, key(Key::Escape, Modifiers::NONE));
    assert!(workspace.document_targets.settings.is_none());
    assert_eq!(workspace.document_target(id), words);
    workspace.edit_outline_target(Some(OutlineTargetEdit::Quantity(id)));
    workspace
        .document_targets
        .settings
        .as_mut()
        .unwrap()
        .quantities[0] = "0".into();
    let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
    assert_eq!(
        workspace.document_target(id),
        DocumentTarget { goal: 0, ..words }
    );
    assert_eq!(workspace.document_target(neighbor), standard());

    workspace.edit_outline_target(Some(OutlineTargetEdit::Quantity(id)));
    workspace.project.items[0]
        .children
        .retain(|item| item.id != id);
    let _ = settings_frame(&mut workspace, &ctx, key(Key::Enter, Modifiers::NONE));
    assert!(workspace.document_targets.settings.is_none());
    assert_eq!(workspace.document_target(neighbor), standard());
}
