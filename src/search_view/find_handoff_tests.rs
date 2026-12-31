use super::*;
use crate::Workspace;
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};
use scribbler::{project::Item, rich_text::RichText};
use std::ops::Range;

struct Fixture {
    workspace: Workspace,
    body: Uuid,
    metadata: Uuid,
    group: Uuid,
    other: Uuid,
}

fn fixture(query: &str, text: &str) -> Fixture {
    let mut workspace = Workspace::blank();
    workspace.binder_search_visible = true;
    workspace.search.query = query.into();
    let mut body = Item::new("Body witness", Kind::Text);
    body.text = text.into();
    let mut rich = RichText::default();
    assert!(rich.set_preserved_formatting(text, 0..5, true));
    body.rich_text = Some(rich);
    let mut metadata = Item::new("Comet index", Kind::Text);
    metadata.text = "Nothing to select here.".into();
    let mut group = Item::new("Group witness", Kind::Folder);
    let mut child = Item::new("Group child", Kind::Text);
    child.text = "Group manuscript".into();
    group.children.push(child);
    let other = Item::new("Other pane", Kind::Text);
    let ids = [body.id, metadata.id, group.id, other.id];
    workspace.project.items[0]
        .children
        .extend([body, metadata, group, other]);
    workspace.open_in_pane(Some(ids[2]), false);
    Fixture {
        workspace,
        body: ids[0],
        metadata: ids[1],
        group: ids[2],
        other: ids[3],
    }
}

fn frame(ctx: &egui::Context, workspace: &mut Workspace, events: Vec<Event>) -> egui::FullOutput {
    ctx.run_ui(
        RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            workspace.find.begin_window(ui.ctx());
            workspace.draw_binder(ui);
            let search_focus = workspace.search.result_focus.take();
            egui::CentralPanel::default().show_inside(ui, |ui| {
                ui.columns(2, |columns| {
                    workspace.editor(&mut columns[0], false);
                    if workspace.secondary.is_some() {
                        workspace.editor(&mut columns[1], true);
                    }
                });
            });
            if let Some(editor) = search_focus {
                ui.memory_mut(|memory| memory.request_focus(editor));
            }
            workspace.find.end_window(ui.ctx());
        },
    )
}

fn painted_position(output: &egui::FullOutput, expected: &str) -> Option<Pos2> {
    fn position(shape: &egui::Shape, expected: &str) -> Option<Pos2> {
        match shape {
            egui::Shape::Text(shape) if shape.galley.job.text == expected => {
                Some(shape.pos + shape.galley.size() / 2.0)
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| position(shape, expected)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .find_map(|shape| position(&shape.shape, expected))
}

fn open_row(ctx: &egui::Context, workspace: &mut Workspace, title: &str) {
    let initial = frame(ctx, workspace, vec![]);
    let pos = painted_position(&initial, title).expect("visible Project Search row");
    for pressed in [true, false] {
        frame(
            ctx,
            workspace,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}

fn find_next(ctx: &egui::Context, workspace: &mut Workspace) {
    frame(
        ctx,
        workspace,
        vec![Event::Key {
            key: Key::G,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
}

fn body_id(document: Uuid, secondary: bool) -> Id {
    Id::new(("body", document, secondary))
}

fn selection(ctx: &egui::Context, editor: Id) -> Range<usize> {
    TextEdit::load_state(ctx, editor)
        .unwrap()
        .cursor
        .char_range()
        .unwrap()
        .as_sorted_char_range()
}

fn assert_find_window(ctx: &egui::Context, workspace: &mut Workspace, expected: &[&str]) {
    workspace.find.open_window(ctx);
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    let mut draw = |ui: &mut egui::Ui| {
        workspace.find.draw_window(ui.ctx(), &mut false);
    };
    // The embedded Find window needs a sizing pass before it paints its controls.
    let _ = ctx.run_ui(RawInput::default(), &mut draw);
    let output = ctx.run_ui(RawInput::default(), draw);
    for text in expected {
        assert!(
            painted_position(&output, text).is_some(),
            "Find displays {text:?}"
        );
    }
}

#[test]
fn psfh_t01_opens_first_hit_and_continues_in_document_find() {
    for mode in [
        SearchMatch::AnyWord,
        SearchMatch::Contains,
        SearchMatch::ExactPhrase,
    ] {
        let text = "start comet middle comet end";
        let Fixture {
            mut workspace,
            body,
            ..
        } = fixture("comet", text);
        workspace.search.options.field = SearchField::Text;
        workspace.search.options.mode = mode;
        let original_formatting = workspace.project.get(body).unwrap().rich_text.clone();
        let ctx = egui::Context::default();
        open_row(&ctx, &mut workspace, "Body witness");
        let editor = body_id(body, false);
        assert_eq!(workspace.selected, Some(body));
        assert_eq!(selection(&ctx, editor), 6..11);
        assert!(ctx.memory(|memory| memory.has_focus(editor)));
        find_next(&ctx, &mut workspace);
        assert_eq!(selection(&ctx, editor), 19..24);
        assert_find_window(&ctx, &mut workspace, &["comet"]);
        let item = workspace.project.get(body).unwrap();
        assert_eq!(item.text, text);
        assert_eq!(item.rich_text, original_formatting);
    }
}

#[test]
fn psfh_t02_title_only_hit_clears_old_selection_and_updates_query() {
    let Fixture {
        mut workspace,
        body,
        metadata,
        ..
    } = fixture("comet", "start comet middle comet end");
    let ctx = egui::Context::default();
    open_row(&ctx, &mut workspace, "Body witness");
    assert_eq!(selection(&ctx, body_id(body, false)), 6..11);

    let editor = body_id(metadata, false);
    workspace.find.seed_literal("Nothing");
    crate::find_view::select_editor(&ctx, editor, "Nothing to select here.", 6..11);
    open_row(&ctx, &mut workspace, "Comet index");
    assert_eq!(workspace.selected, Some(metadata));
    assert_eq!(selection(&ctx, editor), 0..0);
    assert!(ctx.memory(|memory| memory.has_focus(editor)));
    find_next(&ctx, &mut workspace);
    assert_eq!(selection(&ctx, editor), 0..0);
    assert_find_window(&ctx, &mut workspace, &["comet", "Not found"]);
}

#[test]
fn psfh_t03_active_split_receives_phrase_and_keeps_other_document() {
    for secondary in [true, false] {
        let Fixture {
            mut workspace,
            body,
            group,
            other,
            ..
        } = fixture("red comet", "first red comet then red comet");
        workspace.search.options.mode = SearchMatch::WholeWords;
        workspace.open_in_pane(Some(other), true);
        workspace.active_secondary = secondary;
        let ctx = egui::Context::default();
        open_row(&ctx, &mut workspace, "Body witness");
        if secondary {
            assert_eq!(
                (workspace.selected, workspace.secondary),
                (Some(group), Some(body))
            );
        } else {
            assert_eq!(
                (workspace.selected, workspace.secondary),
                (Some(body), Some(other))
            );
        }
        assert_eq!(workspace.active_secondary, secondary);
        let editor = body_id(body, secondary);
        assert!(ctx.memory(|memory| memory.has_focus(editor)));
        assert_eq!(selection(&ctx, editor), 6..15);
        find_next(&ctx, &mut workspace);
        assert_eq!(selection(&ctx, editor), 21..30);
    }
}

#[test]
fn psfh_t04_stale_results_and_pending_open_uses_current_body() {
    let Fixture {
        mut workspace,
        body,
        ..
    } = fixture("comet", "start comet end");
    let ctx = egui::Context::default();
    open_row(&ctx, &mut workspace, "Body witness");
    let editor = body_id(body, false);
    assert_eq!(selection(&ctx, editor), 6..11);

    let item = workspace.project.get_mut(body).unwrap();
    item.text = "start quiet end".into();
    assert!(
        workspace
            .search
            .member_ids(&workspace.project)
            .contains(&body)
    );

    // Activating a stale result still uses the live body.
    let _ = ctx.run_ui(RawInput::default(), |ui| {
        if let Some(editor) = workspace.open_project_search_result(ui.ctx(), body) {
            ui.memory_mut(|memory| memory.request_focus(editor));
        }
    });
    let refreshed = frame(&ctx, &mut workspace, vec![]);
    assert!(painted_position(&refreshed, "2 results").is_some());
    assert_eq!(workspace.project.get(body).unwrap().text, "start quiet end");
    assert_eq!(selection(&ctx, editor), 0..0);
    find_next(&ctx, &mut workspace);
    assert_eq!(selection(&ctx, editor), 0..0);
}

#[test]
fn psfh_t05_group_modes_open_text_and_locked_editor_uses_writable_split() {
    for (continuous, cards, locked) in [
        (true, false, false),
        (false, true, false),
        (false, false, false),
        (false, false, true),
    ] {
        let Fixture {
            mut workspace,
            body,
            group,
            other,
            ..
        } = fixture("comet", "start comet middle comet end");
        workspace.open_in_pane(Some(other), true);
        workspace.active_secondary = false;
        workspace.continuous[0] = continuous;
        workspace.cards = cards;
        workspace.editor_lock.panes[0] = locked;
        let ctx = egui::Context::default();
        open_row(&ctx, &mut workspace, "Body witness");
        let editor = body_id(body, locked);
        assert!(ctx.memory(|memory| memory.has_focus(editor)));
        assert_eq!(workspace.active_secondary, locked);
        assert_eq!(selection(&ctx, editor), 6..11);
        find_next(&ctx, &mut workspace);
        assert_eq!(selection(&ctx, editor), 19..24);
        if locked {
            assert_eq!(
                (workspace.selected, workspace.secondary),
                (Some(group), Some(body))
            );
            assert!(workspace.editor_lock.panes[0]);
        } else {
            assert_eq!(
                (workspace.selected, workspace.secondary),
                (Some(body), Some(other))
            );
        }
    }
}
