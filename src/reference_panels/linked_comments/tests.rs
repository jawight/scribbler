use super::*;
use crate::reference_panels::{ReferencePanels, comments_eligible};
use eframe::egui::{Event, RawInput};
use scribbler::{
    organization::ReferenceTarget,
    preferences::ReferencePanelOrientation,
    project::{Kind, Project},
};

fn frame(
    ctx: &egui::Context,
    input: RawInput,
    draw: impl FnOnce(&mut egui::Ui),
) -> egui::FullOutput {
    let mut draw = Some(draw);
    ctx.run_ui(input, |ui| {
        egui::CentralPanel::default().show_inside(ui, |ui| {
            if let Some(draw) = draw.take() {
                draw(ui);
            }
        });
    })
}

fn note_item(text: &str) -> Workspace {
    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    workspace.project.get_mut(id).unwrap().text = text.to_owned();
    workspace
}

#[test]
fn qrc_t01_cards_filter_inline_notes_and_select_the_offscreen_anchor() {
    let mut workspace = note_item(&format!("alpha\n{}omega", "line\n".repeat(100)));
    let document = workspace.selected.unwrap();
    let item = workspace.project.get_mut(document).unwrap();
    let end = item.text.len();
    let rich = item.rich_text.get_or_insert_with(Default::default);
    rich.add_annotation(&item.text, 0..5, AnnotationKind::Comment, "Alpha note")
        .unwrap();
    rich.add_annotation(&item.text, 6..10, AnnotationKind::InlineAnnotation, "")
        .unwrap();
    rich.add_annotation(
        &item.text,
        end - 5..end,
        AnnotationKind::Footnote,
        "Omega note",
    )
    .unwrap();
    assert_eq!(
        linked_notes(item).map(|note| note.kind).collect::<Vec<_>>(),
        [AnnotationKind::Comment, AnnotationKind::Footnote]
    );

    let mut panels = ReferencePanels::default();
    assert!(panels.open(&workspace.project, &[document]));
    let panel = &mut panels.panels[0];
    let body = panel.body_id(document);
    let ctx = egui::Context::default();
    #[cfg(target_os = "macos")]
    ctx.enable_accesskit();
    let mut layout = ReferencePanelLayout {
        mode: ReferencePanelMode::CommentsFootnotes,
        ..Default::default()
    };
    let mut rendered = |orientation| {
        layout.orientation = orientation;
        frame(&ctx, RawInput::default(), |ui| {
            panel.draw_content(ui, &mut workspace, &mut layout, false, true);
        })
    };
    let _ = rendered(ReferencePanelOrientation::SideBySide);
    let _stacked = rendered(ReferencePanelOrientation::Stacked);
    #[cfg(target_os = "macos")]
    {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        let target_node = _stacked
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Footnote · omega"))
            .unwrap()
            .0;
        let input = RawInput {
            events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node,
                data: None,
            })],
            ..Default::default()
        };
        let _ = frame(&ctx, input, |ui| {
            panel.draw_content(ui, &mut workspace, &mut layout, false, true);
        });
    }
    let item = workspace.project.get(document).unwrap();
    #[cfg(not(target_os = "macos"))]
    find_view::select_and_scroll(&ctx, body, &item.text, end - 5..end, true);
    assert_eq!(
        rich_view::cursor_bytes(&ctx, body, &item.text),
        Some(end - 5..end)
    );
    assert!(
        ctx.data(|data| data.get_temp::<egui::text::CCursorRange>(body.with("find scroll")))
            .is_some()
    );
    layout.mode = ReferencePanelMode::EditorOnly;
    let _ = frame(&ctx, RawInput::default(), |ui| {
        panel.draw_content(ui, &mut workspace, &mut layout, false, true);
    });
    assert!(
        ctx.data(|data| data.get_temp::<egui::text::CCursorRange>(body.with("find scroll")))
            .is_none()
    );
    assert_eq!(layout.mode, ReferencePanelMode::EditorOnly);
}

#[test]
fn qrc_t02_anchor_and_creation_routes_preserve_focus_intent() {
    let mut workspace = note_item("alpha beta omega delta gamma");
    let document = workspace.selected.unwrap();
    let id = add_or_convert(
        workspace.project.get_mut(document).unwrap(),
        0..5,
        AnnotationKind::Comment,
    )
    .unwrap();
    let body = Id::new("body");
    let ctx = egui::Context::default();
    let mut state = LinkedComments::default();
    for (prefer_pane, modifiers, active, expected) in [
        (false, Modifiers::NONE, true, true),
        (true, Modifiers::NONE, false, true),
        (false, Modifiers::NONE, false, false),
        (true, Modifiers::COMMAND, false, false),
        (false, Modifiers::COMMAND, false, true),
        (true, Modifiers::ALT, false, false),
        (false, Modifiers::ALT, false, true),
    ] {
        workspace.preferences.reference_notes_open_in_pane = prefer_pane;
        state.collapsed.insert(id);
        let mut layout = ReferencePanelLayout {
            mode: if active {
                ReferencePanelMode::CommentsFootnotes
            } else {
                ReferencePanelMode::EditorOnly
            },
            ..Default::default()
        };
        let _ = frame(
            &ctx,
            RawInput {
                modifiers,
                ..Default::default()
            },
            |ui| {
                anchor_clicked(ui, body, id, Some(egui::pos2(24.0, 48.0)));
                state.receive_anchor(ui, &workspace, document, body, &mut layout);
            },
        );
        assert_eq!(
            layout.mode == ReferencePanelMode::CommentsFootnotes,
            expected
        );
        assert_eq!(state.popover.is_none(), expected);
        assert_eq!(state.selected, Some(id));
        assert!(!state.collapsed.contains(&id));
        assert!(!state.focus_editor);
        assert_eq!(state.editing, (!expected).then_some(id));
    }
    for (range, kind, pane) in [
        (6..10, AnnotationKind::Comment, true),
        (11..16, AnnotationKind::Footnote, true),
        (17..22, AnnotationKind::Comment, false),
        (23..28, AnnotationKind::Footnote, false),
    ] {
        let item = workspace.project.get_mut(document).unwrap();
        let id = add_or_convert(item, range, kind).unwrap();
        let mut layout = ReferencePanelLayout::default();
        let _ = frame(&ctx, RawInput::default(), |ui| {
            state.open(
                ui,
                &mut layout,
                id,
                pane,
                true,
                Some(egui::pos2(24.0, 48.0)),
            );
            assert!(state.focus_editor);
            if pane {
                state.draw_cards(ui, &mut workspace, document, body, &mut layout);
            } else {
                state.draw_popover(ui, &mut workspace, document, body);
            }
        });
        assert_eq!(state.editing, Some(id));
        assert_eq!(layout.mode == ReferencePanelMode::CommentsFootnotes, pane);
        assert!(state.editor_focused(&ctx, body));
    }
}

#[test]
fn qrc_t03_nontext_fallback_restores_the_pane_for_a_script_and_text() {
    let mut first = Item::new("Text", Kind::Text);
    first.text = "first".into();
    let first_note = add_or_convert(&mut first, 0..5, AnnotationKind::Comment).unwrap();
    let mut script = Item::new("Script", Kind::Text);
    script.text = "script".into();
    script.set_script_mode(true, &Default::default());
    let script_note = add_or_convert(&mut script, 0..6, AnnotationKind::Footnote).unwrap();
    let mut media = Item::new("Media", Kind::Text);
    media.external_media = Some("example.pdf".into());
    let mut state = LinkedComments {
        selected: Some(first_note),
        ..Default::default()
    };
    let mut layout = ReferencePanelLayout {
        mode: ReferencePanelMode::CommentsFootnotes,
        ..Default::default()
    };
    state.retarget();
    state.update_layout(&mut layout, comments_eligible(&media));
    assert_eq!(layout.mode, ReferencePanelMode::EditorOnly);
    assert_eq!(state.selected, None);
    for (item, note) in [(&script, script_note), (&first, first_note)] {
        state.retarget();
        assert!(comments_eligible(item));
        state.update_layout(&mut layout, comments_eligible(item));
        assert_eq!(layout.mode, ReferencePanelMode::CommentsFootnotes);
        assert_eq!(
            linked_notes(item).map(|note| note.id).collect::<Vec<_>>(),
            [note]
        );
    }
}

#[test]
fn qrc_t04_linked_note_edits_share_history_and_persist_with_layout() {
    let mut workspace = note_item("alpha omega");
    let document = workspace.selected.unwrap();
    let note = add_or_convert(
        workspace.project.get_mut(document).unwrap(),
        0..5,
        AnnotationKind::Comment,
    )
    .unwrap();
    let ctx = egui::Context::default();
    let body = Id::new("body");
    let mut state = LinkedComments {
        editing: Some(note),
        ..Default::default()
    };
    let _ = frame(&ctx, RawInput::default(), |ui| {
        assert!(change_note(
            ui,
            &mut workspace,
            document,
            body,
            "Edit Linked Note",
            |item| {
                item.rich_text
                    .as_mut()
                    .unwrap()
                    .annotation_mut(note)
                    .unwrap()
                    .body = "Shared note".into();
                true
            }
        ));
        assert!(change_note(
            ui,
            &mut workspace,
            document,
            body,
            "Convert Linked Note",
            |item| { add_or_convert(item, 2..4, AnnotationKind::Footnote) == Some(note) }
        ));
        assert!(change_note(
            ui,
            &mut workspace,
            document,
            body,
            "Remove Linked Note",
            |item| { item.rich_text.as_mut().unwrap().remove_annotation(note) }
        ));
    });
    let history_key = |modifiers| RawInput {
        events: vec![Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }],
        ..Default::default()
    };
    for modifiers in [
        Modifiers::COMMAND,
        Modifiers::COMMAND | Modifiers::SHIFT,
        Modifiers::COMMAND,
    ] {
        let _ = frame(&ctx, history_key(modifiers), |ui| {
            let _ =
                ui.add(egui::TextEdit::multiline(&mut String::new()).id(note_editor(body, note)));
            ui.memory_mut(|memory| memory.request_focus(note_editor(body, note)));
            state.history(ui, &mut workspace, document, body);
        });
        assert_eq!(
            linked_notes(workspace.project.get(document).unwrap()).count(),
            usize::from(!modifiers.shift),
        );
    }
    let item = workspace.project.get(document).unwrap();
    let restored = linked_notes(item).next().unwrap();
    assert_eq!(restored.kind, AnnotationKind::Footnote);
    assert_eq!(restored.range, 0..5);
    assert_eq!(restored.body, "Shared note");
    let path = std::env::temp_dir().join(format!("scribbler-linked-notes-{document}.scribbler"));
    workspace.project.write(&path).unwrap();
    let reopened = Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(
        linked_notes(reopened.get(document).unwrap()).next(),
        Some(restored)
    );

    let mut panels = ReferencePanels::default();
    assert!(panels.open(&workspace.project, &[document]));
    let layout = ReferencePanelLayout {
        mode: ReferencePanelMode::CommentsFootnotes,
        orientation: ReferencePanelOrientation::Stacked,
        divider_percent: 41,
        ..Default::default()
    };
    panels.session.layouts.insert(document, layout);
    let serialized = serde_json::to_string(&panels.session(&workspace.project, true)).unwrap();
    let session = serde_json::from_str(&serialized).unwrap();
    panels.load(&reopened, session, true);
    assert_eq!(panels.panels[0].layout, Some(layout));
}

#[test]
fn qrc_t05_empty_hyperlink_crossing_and_missing_note_are_rejected() {
    let mut workspace = note_item("alpha beta omega");
    let document = workspace.selected.unwrap();
    let item = workspace.project.get_mut(document).unwrap();
    let comment = add_or_convert(item, 0..5, AnnotationKind::Comment).unwrap();
    item.rich_text.as_mut().unwrap().set_link(
        &item.text,
        11..16,
        ReferenceTarget::External("https://example.com".into()),
    );
    assert_eq!(add_or_convert(item, 0..0, AnnotationKind::Comment), None);
    assert_eq!(add_or_convert(item, 6..6, AnnotationKind::Footnote), None);
    assert_eq!(add_or_convert(item, 12..15, AnnotationKind::Footnote), None);
    assert_eq!(add_or_convert(item, 4..8, AnnotationKind::Footnote), None);
    assert_eq!(add_or_convert(item, 9..13, AnnotationKind::Comment), None);
    assert_eq!(
        add_or_convert(item, 1..4, AnnotationKind::Footnote),
        Some(comment)
    );
    assert_eq!(linked_notes(item).count(), 1);
    assert_eq!(linked_notes(item).next().unwrap().range, 0..5);
    assert_eq!(item.rich_text.as_ref().unwrap().links().len(), 1);
    let ctx = egui::Context::default();
    let _ = frame(&ctx, RawInput::default(), |ui| {
        assert!(!change_note(
            ui,
            &mut workspace,
            document,
            Id::new("body"),
            "Remove Linked Note",
            |item| {
                item.rich_text
                    .as_mut()
                    .unwrap()
                    .remove_annotation(Uuid::new_v4())
            }
        ));
    });
}

#[test]
fn tni_t04_cell_comment_selection_and_caret_keep_their_own_note_bodies() {
    const TEXT: &str = "café ici";
    let mut workspace = note_item(TEXT);
    let document = workspace.selected.unwrap();
    let table = workspace
        .project
        .get_mut(document)
        .unwrap()
        .rich_text
        .get_or_insert_with(RichText::default)
        .insert_table(2, 2)
        .unwrap();
    let body = Id::new(("body", document, false));
    let origin = |row, column| Cell { table, row, column };
    let a = origin(0, 0);
    let b = origin(0, 1);
    let empty = origin(1, 0);
    let linked = origin(1, 1);
    {
        let item = workspace.project.get_mut(document).unwrap();
        let body_note = add_or_convert(item, 0..TEXT.len(), AnnotationKind::Comment).unwrap();
        item.rich_text
            .as_mut()
            .unwrap()
            .annotation_mut(body_note)
            .unwrap()
            .set_body("Body note".into());
        let model = item.rich_text.as_mut().unwrap().table_mut(table).unwrap();
        for cell in [a, b, linked] {
            assert!(model.set_cell(cell.row, cell.column, TEXT));
        }
        let mut formatting = RichText::default();
        assert!(formatting.set_link(
            TEXT,
            0..TEXT.len(),
            ReferenceTarget::External("https://example.test".into())
        ));
        assert!(model.set_cell_formatting(linked.row, linked.column, formatting));
    }
    let ctx = egui::Context::default();
    let draw = |workspace: &mut Workspace, events, modifiers| {
        frame(
            &ctx,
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
    let mut ids = Vec::new();
    for (cell, range, target) in [
        (a, 0..TEXT.len(), Some(0..TEXT.len())),
        (b, 2..2, Some(0.."café".len())),
        (empty, 0..0, None),
        (linked, 0..TEXT.len(), None),
    ] {
        draw(&mut workspace, Vec::new(), Modifiers::NONE);
        let text = if cell == empty { "" } else { TEXT };
        find_view::select_and_scroll(&ctx, cell.widget(body), text, range, true);
        draw(&mut workspace, Vec::new(), Modifiers::NONE);
        let before = workspace.project.get(document).unwrap().rich_text.clone();
        let mut id = None;
        frame(&ctx, RawInput::default(), |ui| {
            let action = change_note(ui, &mut workspace, document, body, "Add Comment", |item| {
                id = add_in_cell(ui, item, body, cell, AnnotationKind::Comment);
                id.is_some()
            });
            assert_eq!(action, target.is_some());
        });
        let mut state = LinkedComments::default();
        let mut layout = ReferencePanelLayout::default();
        if let Some((id, range)) = id.zip(target) {
            ids.push(id);
            let unique = format!("Cell note {}", cell.column);
            frame(&ctx, RawInput::default(), |ui| {
                assert!(change_note(
                    ui,
                    &mut workspace,
                    document,
                    body,
                    "Edit Linked Note",
                    |item| {
                        change_annotation(item, id, |rich| {
                            rich.annotation_mut(id).unwrap().set_body(unique.clone());
                            true
                        })
                    }
                ));
                assert!(workspace.shared_text_history.replay(
                    ui,
                    body,
                    workspace.project.get_mut(document).unwrap(),
                    false
                ));
                assert_eq!(
                    locate_note(workspace.project.get(document).unwrap(), id)
                        .unwrap()
                        .2
                        .body,
                    ""
                );
                assert!(workspace.shared_text_history.replay(
                    ui,
                    body,
                    workspace.project.get_mut(document).unwrap(),
                    true
                ));
                cell_anchor_clicked(ui, body, cell, id, None);
                state.receive_anchor(ui, &workspace, document, body, &mut layout);
                assert_eq!(state.selected, Some(id));
                assert!(focus_anchor(
                    ui,
                    workspace.project.get(document).unwrap(),
                    body,
                    id
                ));
            });
            let item = workspace.project.get(document).unwrap();
            let (located, text, note) = locate_note(item, id).unwrap();
            assert_eq!(located, Some(cell));
            assert_eq!(text, TEXT);
            assert_eq!(note.range, range.clone());
            assert_eq!(note.body, unique);
            assert_eq!(
                rich_view::cursor_bytes(&ctx, cell.widget(body), text),
                Some(range)
            );
            frame(&ctx, RawInput::default(), |ui| {
                cell_anchor_clicked(ui, body, linked, id, None);
                let mut mismatch = LinkedComments::default();
                mismatch.receive_anchor(ui, &workspace, document, body, &mut layout);
                assert_eq!(mismatch.selected, None);
            });
        } else {
            assert_eq!(workspace.project.get(document).unwrap().rich_text, before);
        }
    }
    assert_eq!(ids.len(), 2);
    let reopened: Project =
        serde_json::from_slice(&serde_json::to_vec(&workspace.project).unwrap()).unwrap();
    let notes = linked_notes(reopened.get(document).unwrap())
        .map(|note| note.body.as_str())
        .collect::<Vec<_>>();
    assert_eq!(notes, ["Body note", "Cell note 0", "Cell note 1"]);
}

const BODY_URL: &str = "https://example.test/body%20label?q=1#part";

fn body_link_fixture() -> (Workspace, Uuid, Uuid, Uuid) {
    use scribbler::rich_text::{CharacterFormat, CommentDetails, FormatSpan};

    let mut workspace = note_item("comment / footnote / manuscript");
    let document = workspace.selected.unwrap();
    let item = workspace.project.get_mut(document).unwrap();
    let rich = item.rich_text.get_or_insert_with(Default::default);
    let comment = rich
        .add_annotation(&item.text, 0..7, AnnotationKind::Comment, "é😀 styled")
        .unwrap();
    let footnote = rich
        .add_annotation(&item.text, 10..18, AnnotationKind::Footnote, "source")
        .unwrap();
    for (id, range) in [(comment, 0.."é😀".len()), (footnote, 0..6)] {
        rich.annotation_mut(id).unwrap().comment_details = Some(CommentDetails {
            emphasis: vec![FormatSpan {
                range,
                format: CharacterFormat {
                    bold: true,
                    ..Default::default()
                },
            }],
            ..Default::default()
        });
    }
    (workspace, document, comment, footnote)
}

fn body_note(workspace: &Workspace, document: Uuid, id: Uuid) -> &Annotation {
    locate_note(workspace.project.get(document).unwrap(), id)
        .unwrap()
        .2
}

fn opened_urls(output: &egui::FullOutput) -> Vec<&str> {
    output
        .platform_output
        .commands
        .iter()
        .filter_map(|command| {
            if let egui::OutputCommand::OpenUrl(url) = command {
                Some(url.url.as_str())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn labl_t01_author_retarget_remove_activate_and_select_anchors() {
    let (mut workspace, document, comment, footnote) = body_link_fixture();
    let ctx = egui::Context::default();
    let body = Id::new(("body", document, false));
    let comment_range = 0.."é😀".len();
    let before_comment = body_note(&workspace, document, comment).clone();
    let before_footnote = body_note(&workspace, document, footnote).clone();

    let output = frame(&ctx, RawInput::default(), |ui| {
        for (id, range, address) in [
            (
                comment,
                comment_range.clone(),
                "https://example.test/comment",
            ),
            (footnote, 0..6, "https://example.test/footnote"),
            (comment, comment_range.clone(), BODY_URL),
        ] {
            apply_body_link_action(
                ui,
                &mut workspace,
                document,
                body,
                id,
                BodyLinkAction::Set(range, address.into()),
            );
        }
        apply_body_link_action(
            ui,
            &mut workspace,
            document,
            body,
            footnote,
            BodyLinkAction::Remove(0..6),
        );

        let mut state = LinkedComments {
            editing: Some(comment),
            ..Default::default()
        };
        find_view::select_and_scroll(
            ui.ctx(),
            note_editor(body, comment),
            &before_comment.body,
            comment_range.clone(),
            true,
        );
        let note = body_note(&workspace, document, comment).clone();
        assert_eq!(
            note.body_link_address(&note.body_links()[0]),
            Some(BODY_URL)
        );
        state.note_controls(ui, &mut workspace, document, body, &note, false);
        let mut layout = ReferencePanelLayout::default();
        for id in [comment, footnote] {
            anchor_clicked(ui, body, id, None);
            state.receive_anchor(ui, &workspace, document, body, &mut layout);
            assert_eq!(state.selected, Some(id));
        }
    });
    assert!(opened_urls(&output).is_empty());

    let after_comment = body_note(&workspace, document, comment);
    assert_eq!(after_comment.body, before_comment.body);
    assert_eq!(
        after_comment.comment_details,
        before_comment.comment_details
    );
    assert_eq!(after_comment.range, before_comment.range);
    assert_eq!(body_note(&workspace, document, footnote), &before_footnote);
    let link = after_comment.body_links()[0].clone();
    let output = frame(&ctx, RawInput::default(), |ui| {
        apply_body_link_action(
            ui,
            &mut workspace,
            document,
            body,
            comment,
            BodyLinkAction::Open(link),
        );
    });
    assert_eq!(opened_urls(&output), [BODY_URL]);
}

#[test]
fn labl_t02_unicode_editor_edits_and_undo_restore_both_links_and_emphasis() {
    let (mut workspace, document, comment, _) = body_link_fixture();
    let ctx = egui::Context::default();
    let body = Id::new(("body", document, false));
    let editor = note_editor(body, comment);
    let first_len = "é😀".len();
    let mut state = LinkedComments {
        editing: Some(comment),
        focus_editor: true,
        ..Default::default()
    };
    let mut draw = |workspace: &mut Workspace, events, modifiers| {
        frame(
            &ctx,
            RawInput {
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                state.history(ui, workspace, document, body);
                let note = body_note(workspace, document, comment).clone();
                state.note_controls(ui, workspace, document, body, &note, false);
            },
        )
    };
    frame(&ctx, RawInput::default(), |ui| {
        for (range, address) in [
            (0..first_len, BODY_URL),
            (first_len + 1..first_len + 7, "https://example.test/styled"),
        ] {
            apply_body_link_action(
                ui,
                &mut workspace,
                document,
                body,
                comment,
                BodyLinkAction::Set(range, address.into()),
            );
        }
    });
    let before = body_note(&workspace, document, comment).clone();
    draw(&mut workspace, Vec::new(), Modifiers::NONE);
    find_view::select_and_scroll(&ctx, editor, &before.body, 0..0, true);
    let prefix = "Ω ";
    draw(
        &mut workspace,
        vec![Event::Text(prefix.into())],
        Modifiers::NONE,
    );
    let inserted = body_note(&workspace, document, comment).clone();
    assert_eq!(inserted.body, format!("{prefix}{}", before.body));
    assert_eq!(
        inserted.body_links()[0].range,
        prefix.len()..prefix.len() + first_len
    );
    assert_eq!(
        inserted.body_links()[1].range.start,
        prefix.len() + first_len + 1
    );
    find_view::select_and_scroll(
        &ctx,
        editor,
        &inserted.body,
        inserted.body_links()[0].range.clone(),
        true,
    );
    let key_event = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    draw(
        &mut workspace,
        vec![key_event(Key::Backspace, Modifiers::NONE)],
        Modifiers::NONE,
    );
    let deleted = body_note(&workspace, document, comment);
    assert_eq!(deleted.body, format!("{prefix} styled"));
    let [remaining] = deleted.body_links() else {
        panic!("one remaining link")
    };
    assert_eq!(&deleted.body[remaining.range.clone()], "styled");
    assert_eq!(remaining.target, inserted.body_links()[1].target);

    for expected in [&inserted, &before] {
        draw(
            &mut workspace,
            vec![key_event(Key::Z, Modifiers::COMMAND)],
            Modifiers::COMMAND,
        );
        assert_eq!(body_note(&workspace, document, comment), expected);
    }
}

#[test]
fn labl_t05_native_reopen_keeps_link_scopes_and_legacy_plain_note_editable() {
    let (mut workspace, document, comment, footnote) = body_link_fixture();
    let native = std::env::temp_dir().join(format!(
        "scribbler-note-links-{}.scbr",
        Uuid::new_v4()
    ));
    let item = workspace.project.get_mut(document).unwrap();
    let manuscript_url = "https://example.test/manuscript";
    let standalone_url = "https://example.test/standalone";
    assert!(item.rich_text.as_mut().unwrap().set_link(
        &item.text,
        21..31,
        ReferenceTarget::External(manuscript_url.into())
    ));
    item.set_notes("standalone".into(), None);
    assert!(item.set_note_link(0..10, ReferenceTarget::External(standalone_url.into())));
    // Omit body link metadata entirely when writing the older plain note shape.
    item.rich_text
        .as_mut()
        .unwrap()
        .annotation_mut(footnote)
        .unwrap()
        .comment_details = None;
    workspace.project.write(&native).unwrap();
    workspace.project = Project::read(&native).unwrap();
    let body = Id::new(("body", document, false));
    let ctx = egui::Context::default();
    frame(&ctx, RawInput::default(), |ui| {
        assert!(change_note(
            ui,
            &mut workspace,
            document,
            body,
            "Edit Linked Note",
            |item| {
                change_annotation(item, footnote, |rich| {
                    rich.annotation_mut(footnote)
                        .unwrap()
                        .set_body("older plain note edited".into());
                    true
                })
            }
        ));
        apply_body_link_action(
            ui,
            &mut workspace,
            document,
            body,
            comment,
            BodyLinkAction::Set(0.."é😀".len(), BODY_URL.into()),
        );
    });
    workspace.project.write(&native).unwrap();
    workspace.project = Project::read(&native).unwrap();
    assert_eq!(
        body_note(&workspace, document, footnote).body,
        "older plain note edited"
    );
    let item = workspace.project.get(document).unwrap();
    let annotation = body_note(&workspace, document, comment);
    let body_link = annotation.body_links()[0].clone();
    let manuscript = item.rich_text.as_ref().unwrap().links()[0].clone();
    let standalone = item.note_links()[0].target.clone();
    let output = frame(&ctx, RawInput::default(), |ui| {
        workspace.open_text_link(ui.ctx(), document, manuscript, false);
        workspace.open_editor_link(ui.ctx(), standalone, false);
        apply_body_link_action(
            ui,
            &mut workspace,
            document,
            body,
            comment,
            BodyLinkAction::Open(body_link),
        );
    });
    assert_eq!(
        opened_urls(&output),
        [manuscript_url, standalone_url, BODY_URL]
    );
    std::fs::remove_file(native).unwrap();
}

#[test]
fn labl_t04_rejected_authoring_and_activation_preserve_existing_links_and_formatting() {
    let (mut workspace, document, comment, _) = body_link_fixture();
    let ctx = egui::Context::default();
    let body = Id::new(("body", document, false));
    let range = 0.."é😀".len();
    frame(&ctx, RawInput::default(), |ui| {
        apply_body_link_action(
            ui,
            &mut workspace,
            document,
            body,
            comment,
            BodyLinkAction::Set(range.clone(), BODY_URL.into()),
        );
    });
    let previous = body_note(&workspace, document, comment).clone();
    let output = frame(&ctx, RawInput::default(), |ui| {
        for invalid in ["https://", "file:///private/note", "scrivcmt://a"] {
            apply_body_link_action(
                ui,
                &mut workspace,
                document,
                body,
                comment,
                BodyLinkAction::Set(range.clone(), invalid.into()),
            );
            assert!(workspace.problem.is_some());
            let mut invalid_link = previous.body_links()[0].clone();
            invalid_link.target = ReferenceTarget::External(invalid.into());
            apply_body_link_action(
                ui,
                &mut workspace,
                document,
                body,
                comment,
                BodyLinkAction::Open(invalid_link),
            );
        }
        let mut invalid_range = previous.body_links()[0].clone();
        invalid_range.range = 1..2;
        assert!(previous.body_link_address(&invalid_range).is_none());
        apply_body_link_action(
            ui,
            &mut workspace,
            document,
            body,
            comment,
            BodyLinkAction::Open(invalid_range),
        );
    });
    assert!(opened_urls(&output).is_empty());
    assert_eq!(body_note(&workspace, document, comment), &previous);
}
