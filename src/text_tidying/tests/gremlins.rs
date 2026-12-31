use super::{
    more::{click_menu, combined, initialize_selection, span_into_second},
    *,
};

#[test]
fn tcc_t01_removes_exact_ascii_set_and_leaves_other_codepoints() {
    let mut original = String::new();
    let mut expected = String::new();
    for byte in 0..=31 {
        let marker = format!("[{byte}]");
        original.push_str(&marker);
        expected.push_str(&marker);
        original.push(char::from(byte));
        if [9, 10, 12, 13].contains(&byte) {
            expected.push(char::from(byte));
        }
    }
    original.push('\u{7f}');
    let retained = std::iter::once(' ')
        .chain('\u{80}'..='\u{9f}')
        .chain(['\u{200b}', '\u{2028}', '\u{2029}', 'é', '🦉'])
        .collect::<String>();
    original.push_str(&retained);
    expected.push_str(&retained);
    let doc = item(&original);
    let id = doc.id;
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 2..2);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert_eq!(workspace.project.get(id).unwrap().text, original);
        assert!(run(&mut workspace, ui, id, body, Command::Gremlins));
        assert_eq!(workspace.project.get(id).unwrap().text, expected);
    });
}

#[test]
fn tcc_t02_selected_and_caret_invocations_clean_entire_body() {
    for range in [2..2, 2..5] {
        let doc = item("\u{1}Alpha\u{2}\u{3} Beta\u{7f}");
        let id = doc.id;
        let mut workspace = workspace_with([doc]);
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let body = select(&workspace, ui, id, range.clone());
            workspace.observe_text_tidying_editor(ui, id, body, None);
            let cursor =
                rich_view::cursor_bytes(ui.ctx(), body, &workspace.project.get(id).unwrap().text);
            assert_eq!(cursor, Some(range.clone()));
            assert!(run(&mut workspace, ui, id, body, Command::Gremlins));
            assert_eq!(workspace.project.get(id).unwrap().text, "Alpha Beta");
            assert_eq!(
                rich_view::cursor_bytes(ui.ctx(), body, "Alpha Beta"),
                cursor
            );
        });
    }
}

#[test]
fn tcc_t03_clean_rich_content_round_trips_without_consuming_earlier_edit() {
    let mut doc = item("\u{1}é\u{2}🦉 link\u{3} note\u{7f}");
    let id = doc.id;
    let rich = doc.rich_text.insert(RichText::default());
    let label = |name: &str| {
        let start = doc.text.find(name).unwrap();
        start..start + name.len()
    };
    rich.apply(&doc.text, label("é\u{2}🦉"), FormatChange::Bold(true));
    rich.set_link(&doc.text, label("link"), ReferenceTarget::Item(id));
    rich.add_annotation(&doc.text, label("note"), AnnotationKind::Comment, "Keep")
        .unwrap();
    let at = doc.text.len();
    let image = rich
        .insert_image(
            &mut doc.text,
            at,
            "Object".into(),
            ImageSource::Embedded("AA==".into()),
        )
        .unwrap();
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 0..0);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        let doc = workspace.project.get_mut(id).unwrap();
        let before = rich_view::TextSnapshot::capture(ui.ctx(), body, doc);
        doc.text.push('!');
        workspace
            .shared_text_history
            .record_action(ui, body, doc, before, Some("Earlier edit"));
        let original = (doc.text.clone(), doc.rich_text.clone());
        assert!(run(&mut workspace, ui, id, body, Command::Gremlins));
        let doc = workspace.project.get_mut(id).unwrap();
        assert_eq!(doc.text, "é🦉 link note\n\u{fffc}!");
        let rich = doc.rich_text.as_ref().unwrap();
        assert!(rich.format_at(0).bold && rich.format_at(2).bold);
        assert_eq!(&doc.text[rich.links()[0].range.clone()], "link");
        assert_eq!(&doc.text[rich.annotations()[0].range.clone()], "note");
        assert_eq!(rich.images()[0].id, image);
        assert!(doc.text[rich.images()[0].anchor..].starts_with('\u{fffc}'));
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("Zap Gremlins")
        );
        let cleaned = (doc.text.clone(), doc.rich_text.clone());
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert_eq!((&doc.text, &doc.rich_text), (&original.0, &original.1));
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("Earlier edit")
        );
        assert!(workspace.shared_text_history.replay(ui, body, doc, true));
        let saved = reopen(&workspace.project);
        let doc = saved.get(id).unwrap();
        assert_eq!((&doc.text, &doc.rich_text), (&cleaned.0, &cleaned.1));
    });
}

#[test]
fn tcc_t04_checks_independent_candidates_forward_and_undoes_accepted_edits_only() {
    let mut doc = item("\u{1}\u{2}\u{3}A");
    let visits = std::cell::RefCell::new(Vec::new());
    assert!(delete_characters(&mut doc, is_gremlin, |range| {
        visits.borrow_mut().push(range.clone());
        range.start != 0
    }));
    assert_eq!(visits.into_inner(), [0..1, 1..2, 1..2]);
    assert_eq!(doc.text, "\u{1}A");

    let mut doc = item("\u{1}\u{2}A");
    doc.rich_text
        .insert(RichText::default())
        .add_annotation(&doc.text, 0..1, AnnotationKind::Comment, "Protected")
        .unwrap();
    let id = doc.id;
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 0..0);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert!(run(&mut workspace, ui, id, body, Command::Gremlins));
        let doc = workspace.project.get_mut(id).unwrap();
        assert_eq!(doc.text, "\u{1}A");
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert_eq!(doc.text, "\u{1}\u{2}A");
        assert!(workspace.shared_text_history.replay(ui, body, doc, true));
        assert_eq!(doc.text, "\u{1}A");
    });
}

#[test]
fn tcc_t05_combined_editor_caret_and_spanning_selection_clean_all_members() {
    for spanning in [false, true] {
        let mut first = item("\u{1}Alpha\u{2}");
        first.title = "First\u{7f} title".into();
        first
            .rich_text
            .insert(RichText::default())
            .add_annotation(&first.text, 0..1, AnnotationKind::Comment, "Protected")
            .unwrap();
        let mut second = item("\u{3}Beta\u{7f}");
        second.title = "Second title".into();
        let original = [first.text.clone(), second.text.clone()];
        let end = original[0].len();
        let (mut workspace, group, ids) = combined([first, second]);
        let ctx = egui::Context::default();
        initialize_selection(
            &mut workspace,
            &ctx,
            ids[0],
            if spanning { 2..end } else { 2..2 },
        );
        if spanning {
            span_into_second(&mut workspace, &ctx, ids, 2);
        }
        click_menu(&mut workspace, &ctx, Command::Gremlins);
        let manuscript = |project: &Project| ids.map(|id| project.get(id).unwrap().text.clone());
        assert_eq!(manuscript(&workspace.project), ["\u{1}Alpha", "Beta"]);
        assert_eq!(
            workspace
                .project
                .get(group)
                .unwrap()
                .children
                .iter()
                .map(|doc| (doc.id, doc.title.as_str()))
                .collect::<Vec<_>>(),
            [(ids[0], "First\u{7f} title"), (ids[1], "Second title")]
        );
        for id in ids {
            assert!(
                ctx.read_response(scrivenings::title_id(id, false))
                    .is_some()
            );
        }
        let active = ids[usize::from(spanning)];
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert!(workspace.shared_text_history.replay_group(
                ui,
                &mut workspace.project,
                active,
                false
            ));
            assert_eq!(manuscript(&workspace.project), original);
            assert!(workspace.shared_text_history.replay_group(
                ui,
                &mut workspace.project,
                active,
                true
            ));
            assert_eq!(manuscript(&workspace.project), ["\u{1}Alpha", "Beta"]);
        });
    }
}

#[test]
fn tcc_t06_ineligible_and_fully_refused_cases_leave_history_intact() {
    check_noop(Command::Gremlins, "Clean");

    let mut doc = item("A\u{1}");
    doc.rich_text
        .insert(RichText::default())
        .add_annotation(&doc.text, 1..2, AnnotationKind::Comment, "Protected")
        .unwrap();
    let id = doc.id;
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 0..0);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        let doc = workspace.project.get_mut(id).unwrap();
        for (text, label) in [('B', "First edit"), ('C', "Second edit")] {
            let before = rich_view::TextSnapshot::capture(ui.ctx(), body, doc);
            doc.text.push(text);
            workspace
                .shared_text_history
                .record_action(ui, body, doc, before, Some(label));
        }
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert!(!run(&mut workspace, ui, id, body, Command::Gremlins));
        let doc = workspace.project.get(id).unwrap();
        assert_eq!(doc.text, "A\u{1}B");
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("First edit")
        );
        assert_eq!(
            workspace.shared_text_history.action(doc, true),
            Some("Second edit")
        );
        ui.add_enabled_ui(false, |ui| {
            workspace.observe_text_tidying_editor(ui, id, body, None)
        });
        assert!(workspace.text_tidying_target(ui).is_none());
        assert_eq!(workspace.project.get(id).unwrap().text, "A\u{1}B");
    });
}
