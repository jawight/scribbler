use super::{
    more::{click_menu, combined, draw, initialize_selection, span_into_second},
    *,
};

fn span(text: &str, label: &str) -> Range<usize> {
    let start = text.find(label).unwrap();
    start..start + label.len()
}

fn link(doc: &mut Item, label: &str, target: ReferenceTarget) {
    let range = span(&doc.text, label);
    assert!(
        doc.rich_text
            .get_or_insert_with(RichText::default)
            .set_link(&doc.text, range, target)
    );
}

fn labels(doc: &Item) -> Vec<(&str, &ReferenceTarget)> {
    doc.rich_text
        .iter()
        .flat_map(|rich| rich.links())
        .map(|link| (&doc.text[link.range.clone()], &link.target))
        .collect()
}

fn in_editor(
    workspace: &mut Workspace,
    id: Uuid,
    range: Range<usize>,
    action: impl FnMut(&mut Workspace, &egui::Ui, Id),
) {
    let mut action = action;
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(workspace, ui, id, range.clone());
        workspace.observe_text_tidying_editor(ui, id, body, None);
        action(workspace, ui, body);
    });
}

#[test]
fn dlt_t01_mixed_selection_keeps_external_and_unselected_links() {
    let first = Item::new("X", Kind::Text);
    let second = Item::new("Longer new title 🦉", Kind::Text);
    let targets = [first.id, second.id];
    let mut doc = item("old first + short + website | outside");
    link(&mut doc, "old first", ReferenceTarget::Item(first.id));
    link(&mut doc, "short", ReferenceTarget::Item(second.id));
    let external = ReferenceTarget::External("https://example.org/".into());
    link(&mut doc, "website", external.clone());
    link(&mut doc, "outside", ReferenceTarget::Item(first.id));
    let id = doc.id;
    let selection = 0..span(&doc.text, "website").end;
    let mut workspace = workspace_with([doc, first, second]);
    in_editor(&mut workspace, id, selection, |workspace, ui, body| {
        assert!(run(workspace, ui, id, body, Command::LinkTitles));
    });
    let doc = workspace.project.get(id).unwrap();
    assert_eq!(doc.text, "X + Longer new title 🦉 + website | outside");
    assert_eq!(
        labels(doc),
        [
            ("X", &ReferenceTarget::Item(targets[0])),
            ("Longer new title 🦉", &ReferenceTarget::Item(targets[1])),
            ("website", &external),
            ("outside", &ReferenceTarget::Item(targets[0])),
        ]
    );
}

#[test]
fn dlt_t02_partial_selection_refreshes_full_label_in_context_menu() {
    let target = Item::new("New title", Kind::Text);
    let mut doc = item("Before outdated After");
    link(&mut doc, "outdated", ReferenceTarget::Item(target.id));
    let id = doc.id;
    let mut workspace = workspace_with([doc, target]);
    for caret in [1, 9] {
        in_editor(&mut workspace, id, caret..caret, |workspace, ui, _| {
            let editor = workspace.text_tidying_target(ui).unwrap();
            assert!(!workspace.can_tidy(ui, editor, Command::LinkTitles));
            assert!(!workspace.tidy_text(ui, editor, Command::LinkTitles));
        });
    }
    workspace.open_in_pane(Some(id), false);
    let ctx = egui::Context::default();
    initialize_selection(&mut workspace, &ctx, id, 9..12);
    let frame = draw(&mut workspace, &ctx, Vec::new());
    let shape = frame
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Before outdated After" => Some(text),
            _ => None,
        })
        .unwrap();
    let row = &shape.galley.rows[0];
    let open_at = shape.pos + egui::vec2(row.x_offset(10) + 1.0, row.rect().center().y);
    let pointer = |pos, button, pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let secondary = egui::PointerButton::Secondary;
    let primary = egui::PointerButton::Primary;
    draw(
        &mut workspace,
        &ctx,
        vec![
            egui::Event::PointerMoved(open_at),
            pointer(open_at, secondary, true),
        ],
    );
    draw(
        &mut workspace,
        &ctx,
        vec![pointer(open_at, secondary, false)],
    );
    let menu = draw(&mut workspace, &ctx, Vec::new());
    let command_pos = menu
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == Command::LinkTitles.label() => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            _ => None,
        })
        .unwrap();
    draw(
        &mut workspace,
        &ctx,
        vec![
            egui::Event::PointerMoved(command_pos),
            pointer(command_pos, primary, true),
        ],
    );
    draw(
        &mut workspace,
        &ctx,
        vec![pointer(command_pos, primary, false)],
    );
    draw(&mut workspace, &ctx, Vec::new());
    assert_eq!(
        workspace.project.get(id).unwrap().text,
        "Before New title After"
    );
}

#[test]
fn dlt_t03_broken_link_labels_stay_visible_and_trash_destination_resolves() {
    let target = Item::new("Title in Trash", Kind::Text);
    let mut doc = item("missing / <$title> / trash");
    link(&mut doc, "missing", ReferenceTarget::Item(Uuid::new_v4()));
    link(&mut doc, "<$title>", ReferenceTarget::Item(Uuid::new_v4()));
    link(&mut doc, "trash", ReferenceTarget::Item(target.id));
    let target_id = target.id;
    let id = doc.id;
    let end = doc.text.len();
    let mut workspace = workspace_with([doc, target]);
    assert!(workspace.project.trash(&[target_id]));
    in_editor(&mut workspace, id, 2..end - 2, |workspace, ui, body| {
        let editor = workspace.text_tidying_target(ui).unwrap();
        assert!(workspace.can_tidy(ui, editor, Command::LinkTitles));
        assert!(run(workspace, ui, id, body, Command::LinkTitles));
    });
    let doc = workspace.project.get(id).unwrap();
    assert_eq!(doc.text, "missing / <$title> / Title in Trash");
    assert_eq!(
        labels(doc),
        [("Title in Trash", &ReferenceTarget::Item(target_id))]
    );
}

#[test]
fn dlt_t04_whole_case_folded_placeholder_labels_are_protected() {
    let tokens = [
        "<$p>",
        "<$hn>",
        "<$title>",
        "<$title_no_spaces>",
        "<$parenttitle>",
        "<$parenttitle_no_spaces>",
        "<$label>",
        "<$status>",
        "<$keywords>",
        "<$synopsis>",
        "<$linecount>",
        " \t<$TITLE>\n ",
        "<$custom:field>",
        "<$img:cover>",
    ];
    let target = Item::new("Refreshed", Kind::Text);
    let labels_text = tokens.join(" | ");
    let mut doc = item(&format!("{labels_text} | See <$title>"));
    for token in tokens.into_iter().chain(["See <$title>"]) {
        link(&mut doc, token, ReferenceTarget::Item(target.id));
    }
    let id = doc.id;
    let end = doc.text.len();
    let mut workspace = workspace_with([doc, target]);
    in_editor(&mut workspace, id, 0..end, |workspace, ui, body| {
        assert!(run(workspace, ui, id, body, Command::LinkTitles));
    });
    let doc = workspace.project.get(id).unwrap();
    assert_eq!(doc.text, format!("{labels_text} | Refreshed"));
    assert_eq!(
        labels(doc)
            .iter()
            .take(tokens.len())
            .map(|(label, _)| *label)
            .collect::<Vec<_>>(),
        tokens
    );
    in_editor(
        &mut workspace,
        id,
        0..labels_text.len(),
        |workspace, ui, body| {
            assert!(!run(workspace, ui, id, body, Command::LinkTitles));
            let doc = workspace.project.get_mut(id).unwrap();
            assert!(workspace.shared_text_history.replay(ui, body, doc, false));
            assert!(doc.text.ends_with("See <$title>"));
        },
    );
}

#[test]
fn dlt_t05_empty_title_uses_visible_fallback_and_matching_title_is_noop() {
    let mut target = Item::new("", Kind::Text);
    target.text = "\n  Actual display title \nSecond line".into();
    let mut doc = item("stale | Actual display title");
    link(&mut doc, "stale", ReferenceTarget::Item(target.id));
    link(
        &mut doc,
        "Actual display title",
        ReferenceTarget::Item(target.id),
    );
    let id = doc.id;
    let matching = span(&doc.text, "Actual display title");
    let mut workspace = workspace_with([doc, target]);
    in_editor(&mut workspace, id, matching, |workspace, ui, body| {
        assert!(!run(workspace, ui, id, body, Command::LinkTitles));
        assert!(!workspace.shared_text_history.contains(id));
    });
    in_editor(&mut workspace, id, 1..3, |workspace, ui, body| {
        assert!(run(workspace, ui, id, body, Command::LinkTitles));
    });
    assert_eq!(
        workspace.project.get(id).unwrap().text,
        "Actual display title | Actual display title"
    );
}

#[test]
fn dlt_t06_combined_selection_applies_all_or_refuses_whole_batch() {
    for refused in [false, true] {
        let target = Item::new("New title", Kind::Text);
        let mut first = item("Before stale one");
        let second_label = if refused { "stale\x0ctwo" } else { "stale two" };
        let mut second = item(&format!("{second_label} after"));
        link(&mut first, "stale one", ReferenceTarget::Item(target.id));
        link(&mut second, second_label, ReferenceTarget::Item(target.id));
        let original = [first.text.clone(), second.text.clone()];
        let (mut workspace, _, ids) = combined([first, second]);
        let parent = workspace.project.items[0].id;
        workspace.project.insert(target, parent, None);
        let ctx = egui::Context::default();
        initialize_selection(&mut workspace, &ctx, ids[0], 8..original[0].len());
        span_into_second(&mut workspace, &ctx, ids, 4);
        click_menu(&mut workspace, &ctx, Command::LinkTitles);
        let manuscript = || ids.map(|id| workspace.project.get(id).unwrap().text.clone());
        if refused {
            assert_eq!(manuscript(), original);
            assert!(!workspace.shared_text_history.contains(ids[1]));
        } else {
            assert_eq!(manuscript(), ["Before New title", "New title after"]);
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert!(workspace.shared_text_history.replay_group(
                    ui,
                    &mut workspace.project,
                    ids[1],
                    false
                ));
            });
            assert_eq!(
                ids.map(|id| workspace.project.get(id).unwrap().text.clone()),
                original
            );
        }
        for id in ids {
            assert!(
                ctx.read_response(scrivenings::title_id(id, false))
                    .is_some()
            );
        }
    }
}

#[test]
fn dlt_t07_rich_anchors_undo_redo_and_reopen() {
    let target = Item::new("Fresh 🦉 title", Kind::Text);
    let target_id = target.id;
    let mut doc = item("é old title more / broken");
    link(&mut doc, "old title", ReferenceTarget::Item(target.id));
    link(&mut doc, "broken", ReferenceTarget::Item(Uuid::new_v4()));
    let rich = doc.rich_text.as_mut().unwrap();
    rich.apply(
        &doc.text,
        span(&doc.text, "old"),
        FormatChange::Italic(true),
    );
    rich.apply(
        &doc.text,
        span(&doc.text, "title"),
        FormatChange::Bold(true),
    );
    rich.apply(&doc.text, span(&doc.text, "more"), FormatChange::Bold(true));
    rich.add_annotation(
        &doc.text,
        span(&doc.text, "title more"),
        AnnotationKind::Comment,
        "Overlap",
    )
    .unwrap();
    rich.add_annotation(
        &doc.text,
        span(&doc.text, "broken"),
        AnnotationKind::Comment,
        "Keep",
    )
    .unwrap();
    let original = (doc.text.clone(), doc.rich_text.clone());
    let id = doc.id;
    let end = doc.text.len();
    let mut workspace = workspace_with([doc, target]);
    in_editor(&mut workspace, id, 0..end, |workspace, ui, body| {
        assert!(run(workspace, ui, id, body, Command::LinkTitles));
        let doc = workspace.project.get_mut(id).unwrap();
        let cleaned = (doc.text.clone(), doc.rich_text.clone());
        assert_eq!(doc.text, "é Fresh 🦉 title more / broken");
        assert_eq!(
            labels(doc),
            [("Fresh 🦉 title", &ReferenceTarget::Item(target_id))]
        );
        let rich = doc.rich_text.as_ref().unwrap();
        assert!(rich.format_at(span(&doc.text, "Fresh").start).italic);
        assert!(rich.format_at(span(&doc.text, "more").start).bold);
        assert_eq!(
            rich.annotations()
                .iter()
                .map(|note| &doc.text[note.range.clone()])
                .collect::<Vec<_>>(),
            ["Fresh 🦉 title more", "broken"]
        );
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some(Command::LinkTitles.label())
        );
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert_eq!((&doc.text, &doc.rich_text), (&original.0, &original.1));
        assert!(workspace.shared_text_history.replay(ui, body, doc, true));
        let saved = reopen(&workspace.project);
        let doc = saved.get(id).unwrap();
        assert_eq!((&doc.text, &doc.rich_text), (&cleaned.0, &cleaned.1));
    });
}

#[test]
fn dlt_t08_reference_body_supports_writable_selection_and_refuses_readonly() {
    for writable in [false, true] {
        let target = Item::new("Fresh title", Kind::Text);
        let mut doc = item("Old label");
        link(&mut doc, "Old label", ReferenceTarget::Item(target.id));
        let id = doc.id;
        let mut workspace = workspace_with([doc, target]);
        let body = Id::new("Quick Reference fixture");
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            crate::find_view::select_editor(ui.ctx(), body, "Old label", 2..5);
            ui.memory_mut(|memory| memory.request_focus(body));
            ui.add_enabled_ui(writable, |ui| {
                workspace.draw_reference_body(
                    ui,
                    id,
                    body,
                    true,
                    false,
                    crate::ReferenceBodyView::QuickReference(Default::default(), &mut false),
                );
                let editor = workspace.text_tidying_target(ui);
                assert_eq!(editor.is_some(), writable);
                if let Some(editor) = editor {
                    assert!(workspace.can_tidy(ui, editor, Command::LinkTitles));
                    assert!(workspace.tidy_text(ui, editor, Command::LinkTitles));
                }
            });
        });
        assert_eq!(
            workspace.project.get(id).unwrap().text,
            if writable { "Fresh title" } else { "Old label" }
        );
    }
}
