use super::*;
use scribbler::rich_text::{ListKind, ListPrefix, ParagraphTabStop, TextColor};

fn mark(item: &mut Item, range: Range<usize>, change: FormatChange) {
    item.rich_text
        .get_or_insert_with(RichText::default)
        .apply(&item.text, range, change);
}

fn strike(item: &mut Item, range: Range<usize>) {
    mark(item, range, FormatChange::Strikethrough(true));
}

fn history_round_trip(item: Item, range: Range<usize>, command: Command, expected: &str) -> Item {
    let original = (item.text.clone(), item.rich_text.clone());
    let id = item.id;
    let mut workspace = workspace_with([item]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, range.clone());
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert!(run(&mut workspace, ui, id, body, command));
        let item = workspace.project.get_mut(id).unwrap();
        assert_eq!(item.text, expected);
        assert_eq!(
            workspace.shared_text_history.action(item, false),
            Some(command.label())
        );
        let cleaned = (item.text.clone(), item.rich_text.clone());
        assert!(workspace.shared_text_history.replay(ui, body, item, false));
        assert_eq!((&item.text, &item.rich_text), (&original.0, &original.1));
        assert!(!workspace.shared_text_history.can_replay(item, false));
        assert!(workspace.shared_text_history.replay(ui, body, item, true));
        assert_eq!((&item.text, &item.rich_text), (&cleaned.0, &cleaned.1));
    });
    let saved = reopen(&workspace.project).get(id).unwrap().clone();
    let working = workspace.project.get(id).unwrap();
    assert_eq!(
        (&saved.text, &saved.rich_text),
        (&working.text, &working.rich_text)
    );
    saved
}

#[test]
fn tlt_t01_caret_strips_prefixes_and_round_trips() {
    history_round_trip(
        item("\t\tAlpha\tBeta\n \tGamma\n\t\n\t\t"),
        5..5,
        Command::LeadingTabs,
        "Alpha\tBeta\n \tGamma\n\n",
    );
}

#[test]
fn tlt_t02_selection_expands_to_paragraphs_with_exclusive_end() {
    let original = "\tAlpha\n\tBeta\n\tGamma";
    let mut doc = item(original);
    assert!(tidy_range(&mut doc, Command::LeadingTabs, 9..11, |_| true));
    assert_eq!(doc.text, "\tAlpha\nBeta\n\tGamma");
    let mut doc = item(original);
    assert!(tidy_range(&mut doc, Command::LeadingTabs, 9..13, |_| true));
    assert_eq!(doc.text, "\tAlpha\nBeta\n\tGamma");
    let mut doc = item(original);
    assert!(tidy_range(&mut doc, Command::LeadingTabs, 9..14, |_| true));
    assert_eq!(doc.text, "\tAlpha\nBeta\nGamma");
}

#[test]
fn tlt_t03_space_nbsp_and_imported_delimiters() {
    let mut doc = item(" \tA\n\u{a0}\tB\n\t\tC\tD");
    assert!(tidy(&mut doc, Command::LeadingTabs));
    assert_eq!(doc.text, " \tA\n\u{a0}\tB\nC\tD");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("text-tidying-import-{}.txt", Uuid::new_v4()));
    let text = "\tA\r\tB\n\tC\r\n\tD\u{2028}\tE\u{2029}\tF";
    std::fs::write(&path, text).unwrap();
    let imported = scribbler::interchange::import_file(&path);
    std::fs::remove_file(path).unwrap();
    let mut imported = imported.unwrap();
    assert_eq!(imported.text, text);
    assert!(tidy(&mut imported, Command::LeadingTabs));
    assert_eq!(imported.text, "A\rB\nC\r\nD\u{2028}\tE\u{2029}F");
}

#[test]
fn tlt_t04_formatting_anchors_and_list_prefix_survive() {
    let mut doc = item("\tBold Link Note\n\t• Entry");
    let id = doc.id;
    let format = ParagraphFormat {
        left_inset_twips: 480,
        first_line_offset_twips: 160,
        tab_stops: vec![ParagraphTabStop::left(720)],
        ..Default::default()
    };
    mark(&mut doc, 1..5, FormatChange::Bold(true));
    let rich = doc.rich_text.as_mut().unwrap();
    rich.apply_paragraph_style(0, format.clone());
    rich.set_link(&doc.text, 6..10, ReferenceTarget::Item(id));
    rich.add_annotation(&doc.text, 11..15, AnnotationKind::Comment, "Note")
        .unwrap();
    rich.add_annotation(&doc.text, 0..1, AnnotationKind::Comment, "Removed tab")
        .unwrap();
    assert!(rich.set_list_prefix(
        &doc.text,
        ListPrefix {
            range: 16..21,
            depth: 1,
            kind: ListKind::Bullet,
            list: None,
        }
    ));
    let cleaned = history_round_trip(doc, 0..0, Command::LeadingTabs, "Bold Link Note\n\t• Entry");
    let rich = cleaned.rich_text.unwrap();
    assert_eq!(rich.paragraph_style_at(0), Some(format));
    assert!(rich.format_at(0).bold);
    assert_eq!(&cleaned.text[rich.links()[0].range.clone()], "Link");
    assert_eq!(rich.annotations().len(), 1);
    assert_eq!(&cleaned.text[rich.annotations()[0].range.clone()], "Note");
    assert_eq!(&cleaned.text[rich.list_prefixes()[0].range.clone()], "\t• ");
}

pub(super) fn combined(children: [Item; 2]) -> (Workspace, Uuid, [Uuid; 2]) {
    let mut group = Item::new("Manuscript", Kind::Folder);
    let group_id = group.id;
    let ids = children.each_ref().map(|item| item.id);
    group.children.extend(children);
    let mut workspace = workspace_with([group]);
    workspace.preferences.scrivenings.show_titles = true;
    workspace.open_in_pane(Some(group_id), false);
    workspace.continuous[0] = true;
    (workspace, group_id, ids)
}

pub(super) fn draw(
    workspace: &mut Workspace,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let modifiers = events
        .iter()
        .find_map(|event| match event {
            egui::Event::Key { modifiers, .. } => Some(*modifiers),
            _ => None,
        })
        .unwrap_or_default();
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1300.0, 900.0),
            )),
            events,
            modifiers,
            ..Default::default()
        },
        |ui| {
            workspace.begin_formatting_finder(ui.ctx(), false);
            workspace.toolbar(ui);
            workspace.editor(ui, false);
        },
    )
}

pub(super) fn click_menu(workspace: &mut Workspace, ctx: &egui::Context, command: Command) {
    click_labels(workspace, ctx, ["Edit", "Text Tidying", command.label()]);
}

pub(super) fn click_labels<const N: usize>(
    workspace: &mut Workspace,
    ctx: &egui::Context,
    labels: [&str; N],
) {
    ctx.enable_accesskit();
    for label in labels {
        let frame = draw(workspace, ctx, Vec::new());
        let pos = crate::toolbar_icons::control_position(&frame, label)
            .or_else(|| {
                frame.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.pos + text.galley.size() / 2.0)
                    }
                    _ => None,
                })
            })
            .unwrap_or_else(|| panic!("Missing menu label {label}"));
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(
            workspace,
            ctx,
            vec![egui::Event::PointerMoved(pos), event(true)],
        );
        draw(workspace, ctx, vec![event(false)]);
    }
}

pub(super) fn initialize_selection(
    workspace: &mut Workspace,
    ctx: &egui::Context,
    id: Uuid,
    range: Range<usize>,
) {
    draw(workspace, ctx, Vec::new());
    let _ = ctx.run_ui(Default::default(), |ui| {
        select(workspace, ui, id, range.clone());
    });
    draw(workspace, ctx, Vec::new());
}

pub(super) fn span_into_second(
    workspace: &mut Workspace,
    ctx: &egui::Context,
    ids: [Uuid; 2],
    count: usize,
) {
    for _ in 0..=count {
        draw(
            workspace,
            ctx,
            vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::SHIFT,
            }],
        );
    }
    assert!(workspace.scrivenings_sessions[0].has_spanning_selection());
    assert!(ctx.memory(|memory| memory.has_focus(scrivenings::body_id(ids[1], false))));
}

#[test]
fn tlt_t05_real_menu_preserves_combined_selection_and_groups_undo() {
    for trial in ["caret", "local", "spanning"] {
        let mut first = item("\tAlpha\n\t• Protected");
        first.title = "First title".into();
        first.rich_text.insert(RichText::default()).set_list_prefix(
            &first.text,
            ListPrefix {
                range: 7..12,
                depth: 1,
                kind: ListKind::Bullet,
                list: None,
            },
        );
        let mut second = item("\tBeta\n\tGamma");
        second.title = "Second title".into();
        let original = [first.text.clone(), second.text.clone()];
        let (mut workspace, _, ids) = combined([first, second]);
        let ctx = egui::Context::default();
        let selection = match trial {
            "local" => 2..4,
            "spanning" => 2..original[0].len(),
            _ => 2..2,
        };
        initialize_selection(&mut workspace, &ctx, ids[0], selection);
        if trial == "spanning" {
            span_into_second(&mut workspace, &ctx, ids, 2);
        }
        click_menu(&mut workspace, &ctx, Command::LeadingTabs);
        let actual = |project: &Project| ids.map(|id| project.get(id).unwrap().text.clone());
        match trial {
            "caret" => assert_eq!(
                actual(&workspace.project),
                ["Alpha\n\t• Protected", "Beta\nGamma"]
            ),
            "local" => assert_eq!(
                actual(&workspace.project),
                ["Alpha\n\t• Protected", "\tBeta\n\tGamma"]
            ),
            _ => assert_eq!(
                actual(&workspace.project),
                ["Alpha\n\t• Protected", "Beta\n\tGamma"]
            ),
        }
        assert_eq!(
            ids.map(|id| workspace.project.get(id).unwrap().title.as_str()),
            ["First title", "Second title"]
        );
        for id in ids {
            assert!(
                ctx.read_response(scrivenings::title_id(id, false))
                    .is_some()
            );
        }
        if trial == "spanning" {
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert!(workspace.shared_text_history.replay_group(
                    ui,
                    &mut workspace.project,
                    ids[1],
                    false
                ));
            });
            assert_eq!(actual(&workspace.project), original);
        }
    }
}

#[test]
fn tlt_t06_noop_and_refusals_keep_history_and_other_prefixes() {
    check_noop(Command::LeadingTabs, "A\nB");
    let mut doc = item("\tA\n\tB");
    assert!(tidy_range(
        &mut doc,
        Command::LeadingTabs,
        0..5,
        |range| range.start != 0
    ));
    assert_eq!(doc.text, "\tA\nB");
}

#[test]
fn tst_t01_removes_two_runs_with_one_named_undo() {
    let mut doc = item("A alpha B beta C");
    strike(&mut doc, 2..7);
    strike(&mut doc, 10..14);
    history_round_trip(doc, 0..16, Command::StruckText, "A  B  C");
}

#[test]
fn tst_t02_selected_intersection_only() {
    let mut doc = item("abcdef");
    strike(&mut doc, 0..6);
    let cleaned = history_round_trip(doc, 2..4, Command::StruckText, "abef");
    let rich = cleaned.rich_text.unwrap();
    assert_eq!(rich.spans().len(), 1);
    assert_eq!(rich.spans()[0].range, 0..4);
    assert!(rich.spans()[0].format.strikethrough);
}

#[test]
fn tst_t03_color_does_not_determine_candidates() {
    let mut doc = item("red blue color");
    strike(&mut doc, 0..3);
    strike(&mut doc, 4..8);
    for (range, color) in [
        (0..3, TextColor::rgb(255, 0, 0)),
        (4..8, TextColor::rgb(0, 0, 255)),
        (9..14, TextColor::rgb(0, 255, 0)),
    ] {
        mark(&mut doc, range, FormatChange::Foreground(Some(color)));
    }
    assert!(tidy(&mut doc, Command::StruckText));
    assert_eq!(doc.text, "  color");
    assert_eq!(
        doc.rich_text.unwrap().format_at(2).foreground,
        Some(TextColor::rgb(0, 255, 0))
    );
}

#[test]
fn tst_t04_marked_break_partial_link_and_unicode_restore() {
    let mut doc = item("éX\npart link 🦉");
    strike(&mut doc, 2..8);
    mark(&mut doc, 0..2, FormatChange::Bold(true));
    let rich = doc.rich_text.as_mut().unwrap();
    rich.set_link(&doc.text, 4..13, ReferenceTarget::Item(doc.id));
    rich.add_annotation(&doc.text, 14..18, AnnotationKind::Comment, "Note")
        .unwrap();
    let cleaned = history_round_trip(doc, 2..12, Command::StruckText, "é link 🦉");
    let rich = cleaned.rich_text.unwrap();
    assert!(rich.format_at(0).bold);
    assert_eq!(&cleaned.text[rich.links()[0].range.clone()], " link");
    assert_eq!(&cleaned.text[rich.annotations()[0].range.clone()], "🦉");
}

#[test]
fn tst_t05_real_menu_deletes_independent_selected_runs_across_members() {
    for spanning in [false, true] {
        let mut first = item("A cut \u{c}");
        let mut second = item("cut B");
        strike(&mut first, 2..5);
        strike(&mut first, 6..7);
        strike(&mut second, 0..3);
        let end = if spanning { first.text.len() } else { 4 };
        let (mut workspace, _, ids) = combined([first, second]);
        let ctx = egui::Context::default();
        initialize_selection(&mut workspace, &ctx, ids[0], 2..end);
        if spanning {
            span_into_second(&mut workspace, &ctx, ids, 3);
        }
        click_menu(&mut workspace, &ctx, Command::StruckText);
        let actual = ids.map(|id| workspace.project.get(id).unwrap().text.as_str());
        if spanning {
            assert_eq!(actual, ["A  \u{c}", " B"]);
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert!(workspace.shared_text_history.replay_group(
                    ui,
                    &mut workspace.project,
                    ids[1],
                    false,
                ));
                assert_eq!(
                    ids.map(|id| workspace.project.get(id).unwrap().text.as_str()),
                    ["A cut \u{c}", "cut B"]
                );
                assert!(workspace.shared_text_history.replay_group(
                    ui,
                    &mut workspace.project,
                    ids[1],
                    true,
                ));
                assert_eq!(
                    ids.map(|id| workspace.project.get(id).unwrap().text.as_str()),
                    ["A  \u{c}", " B"]
                );
            });
        } else {
            assert_eq!(actual, ["A t \u{c}", "cut B"]);
        }
    }
}

#[test]
fn tst_t06_requires_marked_selection_and_refused_candidate_keeps_history() {
    let mut doc = item("Plain \u{c}");
    strike(&mut doc, 6..7);
    let id = doc.id;
    let empty = item("");
    let empty_id = empty.id;
    let mut workspace = workspace_with([doc, empty]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 0..0);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        let doc = workspace.project.get_mut(id).unwrap();
        let before = rich_view::TextSnapshot::capture(ui.ctx(), body, doc);
        doc.text.push('!');
        workspace
            .shared_text_history
            .record_action(ui, body, doc, before, Some("Prior edit"));
        for range in [6..6, 0..5] {
            select(&workspace, ui, id, range);
            let editor = workspace.text_tidying_target(ui).unwrap();
            assert!(!workspace.can_tidy(ui, editor, Command::StruckText));
        }
        select(&workspace, ui, id, 6..7);
        let editor = workspace.text_tidying_target(ui).unwrap();
        assert!(workspace.can_tidy(ui, editor, Command::StruckText));
        assert!(!run(&mut workspace, ui, id, body, Command::StruckText));
        let doc = workspace.project.get_mut(id).unwrap();
        assert_eq!(doc.text, "Plain \u{c}!");
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("Prior edit")
        );
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert_eq!(doc.text, "Plain \u{c}");
        ui.add_enabled_ui(false, |ui| {
            workspace.observe_text_tidying_editor(ui, id, body, None)
        });
        assert!(workspace.text_tidying_target(ui).is_none());
        let empty_body = select(&workspace, ui, empty_id, 0..0);
        workspace.observe_text_tidying_editor(ui, empty_id, empty_body, None);
        assert!(workspace.text_tidying_target(ui).is_none());
        ui.memory_mut(|memory| memory.request_focus(Id::new("plain-text field")));
        assert!(workspace.text_tidying_target(ui).is_none());
    });
}
