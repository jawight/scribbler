use super::*;
use egui::{Event, Key, Modifiers, RawInput, ViewportId, ViewportInfo};
use scribbler::project::Kind;

fn item(text: &str) -> Item {
    let mut item = Item::new("Fixture", Kind::Text);
    item.text = text.into();
    item
}

fn keyboard(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn frame(
    ctx: &egui::Context,
    viewport: ViewportId,
    focused: bool,
    events: Vec<Event>,
    mut draw: impl FnMut(&mut egui::Ui),
) {
    let mut input = RawInput {
        viewport_id: viewport,
        focused,
        events,
        ..Default::default()
    };
    input.viewports.insert(
        viewport,
        ViewportInfo {
            focused: Some(focused),
            ..Default::default()
        },
    );
    let _ = ctx.run_ui(input, |ui| draw(ui));
}

fn edit(
    find: &mut FindView,
    ctx: &egui::Context,
    viewport: ViewportId,
    editor: Id,
    item: &mut Item,
    command: Option<Event>,
) {
    frame(ctx, viewport, true, command.into_iter().collect(), |ui| {
        ui.memory_mut(|memory| memory.request_focus(editor));
        find.begin_window(ui.ctx());
        find.body(ui, editor, item);
        ui.add(TextEdit::multiline(&mut item.text).id(editor));
        find.end_window(ui.ctx());
    });
}

#[test]
fn qrf_t01_focused_windows_use_shared_query_and_wrap() {
    let ctx = egui::Context::default();
    let mut find = FindView::default();
    let a_view = ViewportId::from_hash_of("A");
    let b_view = ViewportId::from_hash_of("B");
    let c_view = ViewportId::ROOT;
    let a = Id::new("A body");
    let b = Id::new("B body");
    let c = Id::new("C body");
    let (mut text_a, mut text_b, mut text_c) =
        (item("orion and orion"), item("in orion"), item("C orion"));
    select_and_scroll(&ctx, b, &text_b.text, 3..8, false);
    edit(
        &mut find,
        &ctx,
        b_view,
        b,
        &mut text_b,
        Some(keyboard(Key::E, Modifiers::COMMAND)),
    );
    assert_eq!(find.query, "orion");
    assert!(!find.visible);
    for (key, expected) in [
        (Modifiers::COMMAND, 0..5),
        (Modifiers::COMMAND, 10..15),
        (Modifiers::COMMAND, 0..5),
        (Modifiers::COMMAND | Modifiers::SHIFT, 10..15),
    ] {
        edit(
            &mut find,
            &ctx,
            a_view,
            a,
            &mut text_a,
            Some(keyboard(Key::G, key)),
        );
        assert_eq!(editor_selection(&ctx, a, &text_a.text), expected);
    }
    edit(
        &mut find,
        &ctx,
        c_view,
        c,
        &mut text_c,
        Some(keyboard(Key::G, Modifiers::COMMAND)),
    );
    assert_eq!(editor_selection(&ctx, c, &text_c.text), 2..7);
    assert_eq!(editor_selection(&ctx, b, &text_b.text), 3..8);
    find.open_window(&ctx);
    assert!(find.visible && find.focus);
}

#[test]
fn qrf_t02_scoped_replacements_use_selected_match_and_one_edit_group() {
    let ctx = egui::Context::default();
    let id = Id::new("A body");
    let mut item = item("orion orion");
    let mut find = FindView {
        query: "orion".into(),
        replacement: "vega".into(),
        selection_only: true,
        ..Default::default()
    };
    let mut history = crate::rich_view::TextHistory::default();
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        select_and_scroll(ui.ctx(), id, &item.text, 6..11, true);
        let before = crate::rich_view::TextSnapshot::capture(ui.ctx(), id, &item);
        find.body(ui, id, &mut item);
        find.queue(ui.ctx(), Command::ReplaceAll, false);
        assert!(find.body(ui, id, &mut item));
        history.record(ui, id, &item, before);
        assert_eq!(item.text, "orion vega");
        assert!(history.replay(ui, Id::new("second view"), &mut item, false));
        assert_eq!(item.text, "orion orion");
        find.selection_only = false;
        find.queue(ui.ctx(), Command::ReplaceAll, false);
        assert!(find.body(ui, id, &mut item));
        assert_eq!(item.text, "vega vega");
    });
    assert!(find.edits("orion", 1..3, Command::Replace).is_empty());
    find.replacement.clear();
    assert!(find.edits("orion", 0..5, Command::Replace).is_empty());
    find.replacement = "vega".into();
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        item.text = "orion orion".into();
        select_and_scroll(ui.ctx(), id, &item.text, 0..5, true);
        find.body(ui, id, &mut item);
        find.queue(ui.ctx(), Command::ReplaceAndFind, false);
        assert!(find.body(ui, id, &mut item));
        assert_eq!(item.text, "vega orion");
        assert_eq!(editor_selection(ui.ctx(), id, &item.text), 5..10);
    });
}

#[test]
fn qrf_t03_metadata_and_linked_ranges_have_independent_targets() {
    use scribbler::rich_text::AnnotationKind;

    let ctx = egui::Context::default();
    let mut item = item("orion and orion");
    let body = Id::new("body");
    let notes = Id::new("notes");
    let synopsis = Id::new("synopsis");
    let mut note_text = "Note orion".to_owned();
    let mut synopsis_text = "Synopsis orion".to_owned();
    let mut find = FindView {
        query: "orion".into(),
        replacement: "vega".into(),
        ..Default::default()
    };
    let rich = item.rich_text.get_or_insert_with(Default::default);
    let comment = rich
        .add_annotation(&item.text, 6..9, AnnotationKind::Comment, "card orion")
        .unwrap();
    for (editor, text, expected) in [
        (notes, &mut note_text, 5..10),
        (synopsis, &mut synopsis_text, 9..14),
    ] {
        frame(
            &ctx,
            ViewportId::ROOT,
            true,
            vec![keyboard(Key::G, Modifiers::COMMAND)],
            |ui| {
                ui.memory_mut(|memory| memory.request_focus(editor));
                assert!(!find.metadata(ui, editor, text, true));
                assert_eq!(editor_selection(ui.ctx(), editor, text), expected);
            },
        );
    }
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        select_and_scroll(ui.ctx(), body, &item.text, 0..5, true);
        find.navigate(ui.ctx(), body, &item, FindDirection::Forward, false);
        assert_eq!(editor_selection(ui.ctx(), body, &item.text), 10..15);
        select_and_scroll(ui.ctx(), body, &item.text, 0..5, true);
        find.navigate_linked(ui.ctx(), body, &item, FindDirection::Forward);
        assert_eq!(find.take_linked_match(body), Some((comment, 5..10)));
        find.navigate_linked(ui.ctx(), body, &item, FindDirection::Forward);
        assert_eq!(editor_selection(ui.ctx(), body, &item.text), 10..15);
        let editor = Id::new("card");
        let mut text = "card orion".to_owned();
        select_and_scroll(ui.ctx(), editor, &text, 5..10, true);
        find.metadata(ui, editor, &mut text, false);
        find.queue(ui.ctx(), Command::Replace, false);
        assert!(find.metadata(ui, editor, &mut text, false));
        assert_eq!(text, "card vega");
        assert_eq!(item.text, "orion and orion");
    });
}

#[test]
fn qrf_t04_read_only_and_no_target_navigation() {
    let ctx = egui::Context::default();
    let mut find = FindView {
        query: "orion".into(),
        ..Default::default()
    };
    let media = Id::new("media");
    frame(
        &ctx,
        ViewportId::ROOT,
        true,
        vec![keyboard(Key::G, Modifiers::COMMAND)],
        |ui| {
            ui.memory_mut(|memory| memory.request_focus(media));
            find.read_only(
                ui,
                media,
                Some("orion"),
                |query, case_sensitive, direction| {
                    assert_eq!(query, "orion");
                    assert!(!case_sensitive);
                    assert_eq!(direction, FindDirection::Forward);
                    true
                },
            );
            assert!(!find.focused.editable && !find.focused.bulk_editable);
            assert_eq!(find.message, "Match selected");
            find.begin_window(ui.ctx());
            find.end_window(ui.ctx());
            find.queue(ui.ctx(), Command::Navigate(FindDirection::Backward), false);
            assert!(find.focused.pending.is_none());
        },
    );
}

#[test]
fn qrf_t05_return_and_expression_failure_preserve_focus_and_selection() {
    let ctx = egui::Context::default();
    let editor = Id::new("body");
    let mut item = item("orion");
    let mut find = FindView {
        query: "orion".into(),
        visible: true,
        ..Default::default()
    };
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        ui.memory_mut(|memory| memory.request_focus(editor));
        find.body(ui, editor, &mut item);
        find.queue(ui.ctx(), Command::Navigate(FindDirection::Forward), true);
        find.body(ui, editor, &mut item);
        assert!(find.visible);
        find.focused.auto_close = true;
        for query in ["missing", "(", "(?=orion)"] {
            find.mode = if query == "missing" {
                FindMode::Contains
            } else {
                FindMode::Regex
            };
            find.query = query.into();
            find.focus = false;
            find.queue(ui.ctx(), Command::Navigate(FindDirection::Forward), true);
            find.body(ui, editor, &mut item);
            assert_eq!(find.message, "Not found");
            assert!(find.visible && find.focus);
            assert_eq!(editor_selection(ui.ctx(), editor, &item.text), 0..5);
        }
        find.query.clear();
        find.queue(ui.ctx(), Command::Navigate(FindDirection::Forward), false);
        assert!(find.focused.pending.is_none());
        assert_eq!(editor_selection(ui.ctx(), editor, &item.text), 0..5);
        find.mode = FindMode::Contains;
        find.query = "orion".into();
        find.queue(ui.ctx(), Command::Navigate(FindDirection::Forward), true);
        find.body(ui, editor, &mut item);
        assert!(!find.visible);
    });
}

#[cfg(target_os = "macos")]
#[test]
fn document_regex_replace_and_find_advances_to_the_next_match() {
    let ctx = egui::Context::default();
    let id = Id::new("regex replacement");
    let mut item = item("Flan-5 Flan-6");
    let mut find = FindView {
        mode: FindMode::Regex,
        query: r"(Flan)-(\d+)".into(),
        replacement: "$2:$1".into(),
        ..Default::default()
    };
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        select_and_scroll(ui.ctx(), id, &item.text, 0..6, true);
        find.body(ui, id, &mut item);
        find.queue(ui.ctx(), Command::ReplaceAndFind, false);
        assert!(find.body(ui, id, &mut item));
        assert_eq!(item.text, "5:Flan Flan-6");
        assert_eq!(editor_selection(ui.ctx(), id, &item.text), 7..13);
    });
}

#[cfg(target_os = "macos")]
#[test]
fn document_word_edge_navigation_and_replace_all_use_matched_substring() {
    let ctx = egui::Context::default();
    let id = Id::new("word edge replacement");
    let mut item = item("scatter catapult cat's");
    let mut find = FindView {
        mode: FindMode::StartsWith,
        query: "cat".into(),
        replacement: "X".into(),
        ..Default::default()
    };
    edit(
        &mut find,
        &ctx,
        ViewportId::ROOT,
        id,
        &mut item,
        Some(keyboard(Key::G, Modifiers::COMMAND)),
    );
    assert_eq!(editor_selection(&ctx, id, &item.text), 8..11);
    edit(
        &mut find,
        &ctx,
        ViewportId::ROOT,
        id,
        &mut item,
        Some(keyboard(Key::G, Modifiers::COMMAND | Modifiers::SHIFT)),
    );
    assert_eq!(editor_selection(&ctx, id, &item.text), 17..20);
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        find.queue(ui.ctx(), Command::ReplaceAll, false);
        assert!(find.body(ui, id, &mut item));
        assert_eq!(item.text, "scatter Xapult X's");
        assert_eq!(find.message, "2 replaced");
    });
}

#[cfg(target_os = "macos")]
#[test]
fn document_find_diacritics_navigation_wraps_with_original_grapheme_ranges() {
    let ctx = egui::Context::default();
    let id = Id::new("accent-aware document navigation");
    let mut item = item("🐈 café cafe\u{301} CAFÉ xcafé caféman");
    let first = item.text.find("café").unwrap();
    let decomposed = item.text.find("cafe\u{301}").unwrap();
    let mut find = FindView {
        mode: FindMode::WholeWords,
        query: "cafe".into(),
        options: DocumentFindOptions {
            case_sensitive: true,
            whole_word: true,
        },
        ignore_diacritics: true,
        ..Default::default()
    };
    for (modifiers, expected) in [
        (Modifiers::COMMAND, first.."🐈 café".len()),
        (
            Modifiers::COMMAND,
            decomposed..decomposed + "cafe\u{301}".len(),
        ),
        (Modifiers::COMMAND, first.."🐈 café".len()),
        (
            Modifiers::COMMAND | Modifiers::SHIFT,
            decomposed..decomposed + "cafe\u{301}".len(),
        ),
    ] {
        edit(
            &mut find,
            &ctx,
            ViewportId::ROOT,
            id,
            &mut item,
            Some(keyboard(Key::G, modifiers)),
        );
        assert_eq!(editor_selection(&ctx, id, &item.text), expected);
    }

    find.options.case_sensitive = false;
    edit(
        &mut find,
        &ctx,
        ViewportId::ROOT,
        id,
        &mut item,
        Some(keyboard(Key::G, Modifiers::COMMAND)),
    );
    assert_eq!(&item.text[editor_selection(&ctx, id, &item.text)], "CAFÉ");
}

#[cfg(target_os = "macos")]
#[test]
fn document_find_diacritics_applies_to_literal_replacement_and_preserves_regex_matching() {
    let ctx = egui::Context::default();
    let id = Id::new("accent-aware replacement");
    let mut item = item("🐈 café cafe\u{301} CAFÉ xcafé caféman");
    let target = item.text.find("cafe\u{301}").unwrap();
    let mut find = FindView {
        query: "cafe".into(),
        replacement: "X".into(),
        ignore_diacritics: true,
        selection_only: true,
        ..Default::default()
    };

    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        select_and_scroll(
            ui.ctx(),
            id,
            &item.text,
            target..target + "cafe\u{301}".len(),
            true,
        );
        find.body(ui, id, &mut item);
        assert!(
            find.edits(
                &item.text,
                target..target + "cafe".len(),
                Command::ReplaceAll
            )
            .is_empty()
        );
        find.queue(ui.ctx(), Command::ReplaceAll, false);
        assert!(find.body(ui, id, &mut item));
        assert_eq!(item.text, "🐈 café X CAFÉ xcafé caféman");
        assert_eq!(find.message, "1 replaced");

        find.selection_only = false;
        find.mode = FindMode::Regex;
        assert!(find.edits(&item.text, 0..0, Command::ReplaceAll).is_empty());

        find.mode = FindMode::Contains;
        find.queue(ui.ctx(), Command::ReplaceAll, false);
        assert!(find.body(ui, id, &mut item));
        assert_eq!(item.text, "🐈 X X X xX Xman");
        assert_eq!(find.message, "4 replaced");
    });
}

#[test]
fn scrivenings_replace_all_routes_from_title_and_undoes_the_whole_view() {
    use crate::scrivenings;

    for secondary in [false, true] {
        let mut workspace = crate::Workspace::blank();
        let first = workspace.selected.unwrap();
        workspace.preferences.scrivenings.show_titles = true;
        workspace.project.get_mut(first).unwrap().text = "Spacer line.\n".repeat(900);
        let mut second = item("amber");
        second.title = "amber title".into();
        let third = item("amber");
        let outside = item("amber outside");
        let (second_id, third_id, outside_id) = (second.id, third.id, outside.id);
        workspace.project.items[0]
            .children
            .extend([second, third, outside]);
        let editor = scrivenings::title_id(first, secondary);
        let context = egui::Context::default();
        frame(&context, ViewportId::ROOT, true, vec![], |ui| {
            ui.memory_mut(|memory| memory.request_focus(editor));
            workspace.find.begin_window(ui.ctx());
            workspace.continuous_editor(
                ui,
                vec![first, second_id, third_id],
                "replace all",
                secondary,
            );
            workspace.find.end_window(ui.ctx());
            let second = ui
                .ctx()
                .read_response(scrivenings::body_id(second_id, secondary))
                .unwrap();
            assert!(second.rect.top() > ui.clip_rect().bottom());
        });
        workspace.find.query = "amber".into();
        workspace.find.replacement = "ochre".into();
        frame(&context, ViewportId::ROOT, true, vec![], |ui| {
            workspace.find.queue(ui.ctx(), Command::ReplaceAll, false);
            workspace.find.begin_window(ui.ctx());
            workspace.continuous_editor(
                ui,
                vec![first, second_id, third_id],
                "replace all",
                secondary,
            );
            workspace.find.end_window(ui.ctx());
            assert_eq!(workspace.find.message, "3 replaced");
            assert_eq!(
                workspace.project.get(second_id).unwrap().title,
                "ochre title"
            );
            assert_eq!(workspace.project.get(second_id).unwrap().text, "ochre");
            assert_eq!(workspace.project.get(third_id).unwrap().text, "ochre");
            assert_eq!(
                workspace.project.get(outside_id).unwrap().text,
                "amber outside"
            );
        });
        for (modifiers, title, body) in [
            (Modifiers::COMMAND, "amber title", "amber"),
            (
                Modifiers::COMMAND | Modifiers::SHIFT,
                "ochre title",
                "ochre",
            ),
        ] {
            frame(
                &context,
                ViewportId::ROOT,
                true,
                vec![keyboard(Key::Z, modifiers)],
                |ui| {
                    assert!(ui.memory(|memory| memory.has_focus(editor)));
                    workspace.continuous_editor(
                        ui,
                        vec![first, second_id, third_id],
                        "replace all",
                        secondary,
                    );
                    assert_eq!(workspace.project.get(second_id).unwrap().title, title);
                    assert_eq!(workspace.project.get(second_id).unwrap().text, body);
                    assert_eq!(workspace.project.get(third_id).unwrap().text, body);
                },
            );
        }
    }
}

#[test]
fn scrivenings_replace_all_selected_text_and_omitted_group() {
    use crate::scrivenings;

    let mut workspace = crate::Workspace::blank();
    let first = workspace.selected.unwrap();
    workspace.project.get_mut(first).unwrap().text = "é amber amber".into();
    let group = workspace.project.items[0].id;
    workspace.project.items[0].text = "amber omitted".into();
    let editor = scrivenings::body_id(first, false);
    let context = egui::Context::default();
    workspace.find.query = "amber".into();
    workspace.find.replacement = "ochre".into();
    workspace.find.selection_only = true;
    for count in [None, Some("1 replaced"), Some("Not found")] {
        frame(&context, ViewportId::ROOT, true, vec![], |ui| {
            if count.is_some() {
                workspace.find.queue(ui.ctx(), Command::ReplaceAll, false);
            } else {
                select_and_scroll(ui.ctx(), editor, "é amber amber", 9..14, true);
            }
            workspace.find.begin_window(ui.ctx());
            workspace.continuous_editor(ui, vec![first], "selected text", false);
            workspace.find.end_window(ui.ctx());
            if let Some(count) = count {
                let text = &workspace.project.get(first).unwrap().text;
                assert_eq!(text, "é amber ochre");
                assert!(editor_selection(ui.ctx(), editor, text).is_empty());
                assert_eq!(workspace.find.message, count);
                assert_eq!(workspace.project.get(group).unwrap().text, "amber omitted");
            }
        });
    }
}

#[cfg(target_os = "macos")]
#[test]
fn scrivenings_replace_all_regex_anchors_and_protected_joins() {
    use crate::scrivenings;

    let mut workspace = crate::Workspace::blank();
    workspace.preferences.scrivenings.prose_divider =
        scribbler::preferences::ScriveningsDivider::Corner;
    let first = workspace.selected.unwrap();
    workspace.project.get_mut(first).unwrap().text = "amber first".into();
    let second = item("amber second");
    let second_id = second.id;
    workspace.project.items[0].children.push(second);
    let editor = scrivenings::body_id(first, false);
    workspace.find.mode = FindMode::Regex;
    workspace.find.replacement = "ochre".into();
    let context = egui::Context::default();
    for (query, command, expected) in [
        ("first\\namber", None, ""),
        (
            "first\\namber",
            Some(Command::Navigate(FindDirection::Forward)),
            "Match selected",
        ),
        ("first\\namber", Some(Command::ReplaceAll), "Not found"),
        ("\\Aamber", Some(Command::ReplaceAll), "1 replaced"),
    ] {
        workspace.find.query = query.into();
        frame(&context, ViewportId::ROOT, true, vec![], |ui| {
            if let Some(command) = command {
                workspace.find.queue(ui.ctx(), command, false);
            } else {
                ui.memory_mut(|memory| memory.request_focus(editor));
            }
            workspace.find.begin_window(ui.ctx());
            workspace.continuous_editor(ui, vec![first, second_id], "regex scope", false);
            workspace.find.end_window(ui.ctx());
            assert_eq!(workspace.find.message, expected);
            assert_eq!(
                workspace.project.get(second_id).unwrap().text,
                "amber second"
            );
            assert_eq!(
                workspace.project.get(first).unwrap().text,
                if expected == "1 replaced" {
                    "ochre first"
                } else {
                    "amber first"
                }
            );
        });
    }
}

#[cfg(target_os = "macos")]
#[test]
fn scrivenings_replace_all_protects_title_body_transitions_and_hidden_titles() {
    use crate::scrivenings;

    for show_titles in [true, false] {
        let mut workspace = crate::Workspace::blank();
        let document = workspace.selected.unwrap();
        let item = workspace.project.get_mut(document).unwrap();
        item.title = "amber title".into();
        item.text = "amber body".into();
        workspace.preferences.scrivenings.show_titles = show_titles;
        workspace.find.mode = FindMode::Regex;
        workspace.find.replacement = "ochre".into();
        let editor = scrivenings::body_id(document, false);
        let context = egui::Context::default();
        for (query, expected, expected_title, expected_body) in [
            ("", "", "amber title", "amber body"),
            (
                r"title[\s\S]*?amber",
                "Not found",
                "amber title",
                "amber body",
            ),
            (
                "amber",
                if show_titles {
                    "2 replaced"
                } else {
                    "1 replaced"
                },
                if show_titles {
                    "ochre title"
                } else {
                    "amber title"
                },
                "ochre body",
            ),
        ] {
            workspace.find.query = query.into();
            frame(&context, ViewportId::ROOT, true, vec![], |ui| {
                if query.is_empty() {
                    ui.memory_mut(|memory| memory.request_focus(editor));
                } else {
                    workspace.find.queue(ui.ctx(), Command::ReplaceAll, false);
                }
                workspace.find.begin_window(ui.ctx());
                workspace.continuous_editor(ui, vec![document], "title scope", false);
                workspace.find.end_window(ui.ctx());
                let item = workspace.project.get(document).unwrap();
                assert_eq!(item.title, expected_title);
                assert_eq!(item.text, expected_body);
                assert_eq!(workspace.find.message, expected);
            });
        }
    }
}

fn find_table(item: &mut Item, anchor: usize, rows: &[&[&str]]) -> uuid::Uuid {
    let rich = item.rich_text.get_or_insert_with(RichText::default);
    let id = rich
        .insert_table_at(&item.text, anchor, rows.len(), rows[0].len())
        .unwrap();
    let table = rich.table_mut(id).unwrap();
    for (row, cells) in rows.iter().enumerate() {
        for (column, value) in cells.iter().enumerate() {
            assert!(table.set_cell(row, column, *value));
        }
    }
    id
}

fn table_find_fixture() -> (crate::Workspace, uuid::Uuid, uuid::Uuid, Id) {
    let mut workspace = crate::Workspace::blank();
    let document = workspace.selected.unwrap();
    let item = workspace.project.get_mut(document).unwrap();
    item.text = "orbit before\norbit after".into();
    let table = find_table(
        item,
        "orbit before\n".len(),
        &[
            &["orbit first", "prefix\norbit middle"],
            &["orbit last", ""],
        ],
    );
    let body = Id::new(("body", document, false));
    workspace.find.query = "orbit".into();
    (workspace, document, table, body)
}

fn draw_table_find(ui: &mut egui::Ui, workspace: &mut crate::Workspace, document: uuid::Uuid) {
    workspace.find.begin_window(ui.ctx());
    workspace.edit_text_item(ui, document, false);
    workspace.find.end_window(ui.ctx());
}

#[test]
fn tcf_navigation_orders_prose_cells_and_paragraphs_with_panel_focus() {
    use crate::rich_view::table_structure::Cell;

    let (mut workspace, document, table, body) = table_find_fixture();
    assert!(
        workspace
            .project
            .get_mut(document)
            .unwrap()
            .rich_text
            .as_mut()
            .unwrap()
            .table_mut(table)
            .unwrap()
            .merge_horizontal(1, 0, 2)
    );
    let ctx = egui::Context::default();
    let cell = |row, column| Cell { table, row, column };
    let widgets = [
        (body, 0..5),
        (cell(0, 0).widget(body), 0..5),
        (cell(0, 1).widget(body), 7..12),
        (cell(1, 0).widget(body), 0..5),
        (body, 13..18),
    ];
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        select_and_scroll(ui.ctx(), body, "orbit before\norbit after", 0..0, true);
        draw_table_find(ui, &mut workspace, document);
        assert!(ui.ctx().read_response(cell(1, 0).widget(body)).is_some());
        assert!(ui.ctx().read_response(cell(1, 1).widget(body)).is_none());
    });
    for (direction, expected) in [
        (FindDirection::Forward, vec![0, 1, 2, 3, 4, 0]),
        (FindDirection::Backward, vec![4, 3, 2, 1, 0, 4]),
    ] {
        for index in expected {
            frame(&ctx, ViewportId::ROOT, false, vec![], |ui| {
                workspace
                    .find
                    .queue(ui.ctx(), Command::Navigate(direction), false);
                draw_table_find(ui, &mut workspace, document);
                let target = workspace.find.focused.target.unwrap();
                assert_eq!(
                    target.editor, widgets[index].0,
                    "{direction:?}, index {index}, selection {:?}",
                    workspace.find.focused.selection
                );
                assert_eq!(workspace.find.focused.selection, widgets[index].1);
                assert_eq!(workspace.find.message, "Match selected");
            });
        }
    }
    frame(
        &ctx,
        ViewportId::ROOT,
        true,
        vec![keyboard(Key::G, Modifiers::COMMAND)],
        |ui| {
            let middle = cell(0, 1);
            crate::rich_view::table_structure::find_cell(ui, body, middle);
            select_and_scroll(
                ui.ctx(),
                middle.widget(body),
                "prefix\norbit middle",
                7..12,
                true,
            );
            draw_table_find(ui, &mut workspace, document);
            assert_eq!(workspace.find.focused.target.unwrap().editor, widgets[3].0);
            assert_eq!(workspace.find.focused.selection, widgets[3].1);
        },
    );

    let item = workspace.project.get(document).unwrap();
    let before = (item.text.clone(), item.rich_text.clone());
    workspace.find.query = "absent literal".into();
    workspace.find.replacement = "changed".into();
    frame(&ctx, ViewportId::ROOT, false, vec![], |ui| {
        workspace.find.queue(ui.ctx(), Command::ReplaceAll, false);
        draw_table_find(ui, &mut workspace, document);
        assert_eq!(workspace.find.message, "Not found");
        let item = workspace.project.get(document).unwrap();
        assert_eq!(item.text, before.0);
        assert_eq!(item.rich_text, before.1);
    });
}

#[test]
fn tcf_replace_all_preserves_geometry_and_rich_runs_with_one_undo() {
    use scribbler::{
        organization::ReferenceTarget,
        rich_text::{FormatChange, TableAlignment},
    };

    let (mut workspace, document, table_id, body) = table_find_fixture();
    let item = workspace.project.get_mut(document).unwrap();
    let rich = item.rich_text.as_mut().unwrap();
    let table = rich.table_mut(table_id).unwrap();
    assert!(table.merge_horizontal(1, 0, 2));
    assert!(table.set_column_alignment(1, TableAlignment::Right));
    let mut formatting = RichText::default();
    assert!(formatting.apply("orbit first", 6..11, FormatChange::Bold(true)));
    assert!(formatting.set_link(
        "orbit first",
        6..11,
        ReferenceTarget::External("https://example.com".into())
    ));
    assert!(table.set_cell_formatting(0, 0, formatting));

    let original_text = item.text.clone();
    let original_rich = item.rich_text.clone();
    let ctx = egui::Context::default();
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        ui.memory_mut(|memory| memory.request_focus(body));
        draw_table_find(ui, &mut workspace, document);
    });
    workspace.find.replacement = "planet".into();
    let focused_cell = crate::rich_view::table_structure::Cell {
        table: table_id,
        row: 0,
        column: 0,
    };
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        crate::rich_view::table_structure::find_cell(ui, body, focused_cell);
        select_and_scroll(
            ui.ctx(),
            focused_cell.widget(body),
            "orbit first",
            0..0,
            true,
        );
        draw_table_find(ui, &mut workspace, document);
    });
    frame(&ctx, ViewportId::ROOT, false, vec![], |ui| {
        workspace.find.queue(ui.ctx(), Command::ReplaceAll, false);
        draw_table_find(ui, &mut workspace, document);
        assert_eq!(workspace.find.message, "5 replaced");
    });
    let item = workspace.project.get(document).unwrap();
    let updated_text = item.text.clone();
    let updated_rich = item.rich_text.clone();
    assert_eq!(updated_text, "planet before\nplanet after");
    let table = &updated_rich.as_ref().unwrap().tables()[0];
    assert_eq!(table.id, table_id);
    assert_eq!(
        table.rows(),
        &[
            vec!["planet first", "prefix\nplanet middle"],
            vec!["planet last", ""]
        ]
    );
    let original_table = &original_rich.as_ref().unwrap().tables()[0];
    assert_eq!(
        table.horizontal_merges(),
        original_table.horizontal_merges()
    );
    assert_eq!(table.column_alignment(1), TableAlignment::Right);
    let formatting = table.cell_formatting(0, 0).unwrap();
    assert_eq!(formatting.links()[0].range, 7..12);
    assert_eq!(formatting.spans()[0].range, 7..12);
    assert!(formatting.spans()[0].format.bold);
    for (modifiers, (text, rich)) in [
        (Modifiers::COMMAND, (&original_text, &original_rich)),
        (
            Modifiers::COMMAND | Modifiers::SHIFT,
            (&updated_text, &updated_rich),
        ),
    ] {
        frame(
            &ctx,
            ViewportId::ROOT,
            true,
            vec![keyboard(Key::Z, modifiers)],
            |ui| {
                draw_table_find(ui, &mut workspace, document);
                let item = workspace.project.get(document).unwrap();
                assert_eq!(&item.text, text);
                assert_eq!(&item.rich_text, rich);
            },
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn tcf_selected_regex_expands_captures_and_accepts_blank_replacement() {
    use crate::rich_view::table_structure::{Cell, find_cell};

    for (replacement, expected) in [("$2:$1", "red-1 2:red"), ("", "red-1 ")] {
        let mut workspace = crate::Workspace::blank();
        let document = workspace.selected.unwrap();
        let item = workspace.project.get_mut(document).unwrap();
        let table = find_table(item, 0, &[&["red-1 red-2", "green-3"]]);
        let initial = item.rich_text.clone();
        let cell = Cell {
            table,
            row: 0,
            column: 0,
        };
        let body = Id::new(("body", document, false));
        let ctx = egui::Context::default();
        workspace.find.mode = FindMode::Regex;
        workspace.find.selection_only = true;
        workspace.find.query = r"([a-z]+)-(\d+)".into();
        workspace.find.replacement = replacement.into();
        frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
            find_cell(ui, body, cell);
            select_and_scroll(ui.ctx(), cell.widget(body), "red-1 red-2", 6..11, true);
            draw_table_find(ui, &mut workspace, document);
            assert_eq!(workspace.find.focused.selection, 6..11);
        });
        frame(&ctx, ViewportId::ROOT, false, vec![], |ui| {
            workspace.find.queue(ui.ctx(), Command::ReplaceAll, false);
            draw_table_find(ui, &mut workspace, document);
            assert_eq!(workspace.find.message, "1 replaced");
        });
        let item = workspace.project.get(document).unwrap();
        let result = &item.rich_text.as_ref().unwrap().tables()[0];
        assert_eq!(result.rows(), &[vec![expected, "green-3"]]);
        assert_eq!(
            result.anchor(),
            initial.as_ref().unwrap().tables()[0].anchor()
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn tcf_regex_protects_boundaries_and_keeps_true_document_anchors() {
    let mut workspace = crate::Workspace::blank();
    let document = workspace.selected.unwrap();
    let item = workspace.project.get_mut(document).unwrap();
    item.text = "CELLSTART before\nCELLSTART after".into();
    find_table(
        item,
        "CELLSTART before\n".len(),
        &[
            &["CELLEND", "CELLSTART CELLEND"],
            &["CELLSTART local", "CELLEND"],
        ],
    );
    let initial_rich = item.rich_text.clone();
    let ctx = egui::Context::default();
    let body = Id::new(("body", document, false));
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        ui.memory_mut(|memory| memory.request_focus(body));
        draw_table_find(ui, &mut workspace, document);
    });
    workspace.find.mode = FindMode::Regex;
    workspace.find.replacement = "changed".into();
    for (query, command, expected) in [
        (
            r"CELLEND[\s\S]*?CELLSTART",
            Command::Navigate(FindDirection::Forward),
            "Not found",
        ),
        (
            r"CELLEND[\s\S]*?CELLSTART",
            Command::ReplaceAll,
            "Not found",
        ),
        ("(", Command::ReplaceAll, "Invalid regular expression"),
        (
            r"before
",
            Command::ReplaceAll,
            "Not found",
        ),
        (
            r"CELLEND[\s\S]*?CELLSTART|CELLSTART local",
            Command::ReplaceAll,
            "1 replaced",
        ),
        (r"\ACELLSTART", Command::ReplaceAll, "1 replaced"),
    ] {
        workspace.find.query = query.into();
        frame(&ctx, ViewportId::ROOT, false, vec![], |ui| {
            workspace.find.queue(ui.ctx(), command, false);
            draw_table_find(ui, &mut workspace, document);
            assert_eq!(workspace.find.message, expected, "{query}");
            if expected != "1 replaced" {
                let item = workspace.project.get(document).unwrap();
                assert_eq!(item.text, "CELLSTART before\nCELLSTART after");
                assert_eq!(item.rich_text, initial_rich);
            }
        });
    }
    let item = workspace.project.get(document).unwrap();
    assert_eq!(item.text, "changed before\nCELLSTART after");
    assert_eq!(
        item.rich_text.as_ref().unwrap().tables()[0].rows()[1][0],
        "changed"
    );
}

#[test]
fn tcf_reveals_an_offscreen_cell_in_both_scroll_axes() {
    use crate::rich_view::table_structure::Cell;

    let mut workspace = crate::Workspace::blank();
    let document = workspace.selected.unwrap();
    let body = Id::new(("body", document, false));
    let item = workspace.project.get_mut(document).unwrap();
    item.text = "Prose spacer\n".repeat(150);
    let anchor = item.text.len();
    item.text.push_str(&"More prose\n".repeat(150));
    let table = find_table(item, anchor, &[&["", "", "", "", "", "orbit"]]);
    let target = Cell {
        table,
        row: 0,
        column: 5,
    }
    .widget(body);
    workspace.find.query = "orbit".into();
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    let mut revealed = false;
    for index in 0..30 {
        let input = RawInput {
            screen_rect: Some(screen),
            time: Some(index as f64 / 30.0),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            if index == 0 {
                select_and_scroll(
                    ui.ctx(),
                    body,
                    &workspace.project.get(document).unwrap().text,
                    0..0,
                    true,
                );
            } else if index == 1 {
                workspace
                    .find
                    .queue(ui.ctx(), Command::Navigate(FindDirection::Forward), false);
            }
            draw_table_find(ui, &mut workspace, document);
            if index >= 1 {
                assert_eq!(workspace.find.focused.target.unwrap().editor, target);
                assert_eq!(editor_selection(ui.ctx(), target, "orbit"), 0..5);
            }
            if let Some(response) = ui.ctx().read_response(target) {
                revealed |= screen.contains(response.interact_rect.center());
            }
        });
    }
    assert_eq!(workspace.find.focused.target.unwrap().editor, target);
    assert!(revealed);
}

#[cfg(target_os = "macos")]
#[test]
fn tcf_table_only_regex_anchors_reach_first_and_last_cell() {
    let mut workspace = crate::Workspace::blank();
    let document = workspace.selected.unwrap();
    let body = Id::new(("body", document, false));
    let item = workspace.project.get_mut(document).unwrap();
    find_table(item, 0, &[&["orbit edge", "orbit", "end orbit"]]);
    let context = egui::Context::default();
    frame(&context, ViewportId::ROOT, true, vec![], |ui| {
        select_and_scroll(ui.ctx(), body, "", 0..0, true);
        draw_table_find(ui, &mut workspace, document);
    });
    workspace.find.mode = FindMode::Regex;
    workspace.find.query = r"\Aorbit|orbit\z".into();
    workspace.find.replacement = "planet".into();
    frame(&context, ViewportId::ROOT, false, vec![], |ui| {
        workspace.find.queue(ui.ctx(), Command::ReplaceAll, false);
        draw_table_find(ui, &mut workspace, document);
        assert_eq!(workspace.find.message, "2 replaced");
    });
    let item = workspace.project.get(document).unwrap();
    assert!(item.text.is_empty());
    assert_eq!(
        item.rich_text.as_ref().unwrap().tables()[0].rows(),
        &[vec!["planet edge", "orbit", "end planet"]]
    );
}

#[cfg(target_os = "macos")]
#[test]
fn tcf_diacritic_find_keeps_original_unicode_ranges_in_each_cell() {
    use crate::rich_view::table_structure::Cell;

    let mut workspace = crate::Workspace::blank();
    let document = workspace.selected.unwrap();
    let body = Id::new(("body", document, false));
    let item = workspace.project.get_mut(document).unwrap();
    item.text = "Café prose\nCafé after".into();
    let table = find_table(item, "Café prose\n".len(), &[&["🌿 Café", "cafe\u{301}"]]);
    let cell = |column| {
        Cell {
            table,
            row: 0,
            column,
        }
        .widget(body)
    };
    let ctx = egui::Context::default();
    workspace.find.query = "cafe".into();
    workspace.find.ignore_diacritics = true;
    workspace.find.options.case_sensitive = false;
    workspace.find.replacement = "cedar".into();
    frame(&ctx, ViewportId::ROOT, true, vec![], |ui| {
        select_and_scroll(ui.ctx(), body, "Café prose\nCafé after", 0..0, true);
        draw_table_find(ui, &mut workspace, document);
    });
    for (editor, selection) in [
        (body, 0..5),
        (cell(0), 5..10),
        (cell(1), 0..6),
        (body, 12..17),
    ] {
        frame(&ctx, ViewportId::ROOT, false, vec![], |ui| {
            workspace
                .find
                .queue(ui.ctx(), Command::Navigate(FindDirection::Forward), false);
            draw_table_find(ui, &mut workspace, document);
            assert_eq!(workspace.find.focused.target.unwrap().editor, editor);
            assert_eq!(workspace.find.focused.selection, selection);
        });
    }
    frame(&ctx, ViewportId::ROOT, false, vec![], |ui| {
        workspace.find.queue(ui.ctx(), Command::ReplaceAll, false);
        draw_table_find(ui, &mut workspace, document);
        assert_eq!(workspace.find.message, "4 replaced");
    });
    let item = workspace.project.get(document).unwrap();
    assert_eq!(item.text, "cedar prose\ncedar after");
    assert_eq!(
        item.rich_text.as_ref().unwrap().tables()[0].rows(),
        &[vec!["🌿 cedar", "cedar"]]
    );
}

mod scrivenings_navigation;
