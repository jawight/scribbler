use super::{
    more::{click_menu, combined, initialize_selection, span_into_second},
    *,
};
use scribbler::rich_text::{ListDefinition, ListKind, ListMarkerStyle, ListPrefix};

fn number(item: &mut Item) -> bool {
    renumber::Numbering::default().rewrite(item, 0..item.text.len(), |_| true)
}

fn protect_number(item: &mut Item, prefix: Range<usize>, number: usize) {
    let rich = item.rich_text.get_or_insert_with(RichText::default);
    assert!(rich.set_list_prefix(
        &item.text,
        ListPrefix {
            range: prefix,
            depth: 0,
            kind: ListKind::Numbered(number),
            list: None,
        }
    ));
}

#[test]
fn ace_t01_independent_counters_and_repeat_has_no_history_step() {
    let doc = item("7. Alpha\n42) Beta\n\nplain\n2. Gamma\n8)Delta");
    let original = doc.text.clone();
    let id = doc.id;
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 8..8);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert!(run(&mut workspace, ui, id, body, Command::Renumber));
        assert!(!run(&mut workspace, ui, id, body, Command::Renumber));
        let doc = workspace.project.get_mut(id).unwrap();
        assert_eq!(doc.text, "1. Alpha\n1) Beta\n\nplain\n2. Gamma\n2)Delta");
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert_eq!(doc.text, original);
        assert!(!workspace.shared_text_history.can_replay(doc, false));
    });
}

#[test]
fn ace_t02_literal_unicode_decimal_prefixes_and_generated_markers() {
    let mut doc =
        item("001. A\n٠٣) B\n２. C\n 4. D\n-5) E\n6x. F\nI. G\n9.H\n². Superscript\nⅣ) Roman");
    assert!(number(&mut doc));
    assert_eq!(
        doc.text,
        "1. A\n1) B\n2. C\n 4. D\n-5) E\n6x. F\nI. G\n3.H\n². Superscript\nⅣ) Roman"
    );

    let mut bare = item(". Bare\n) Bare");
    assert!(!number(&mut bare));
    assert_eq!(bare.text, ". Bare\n) Bare");

    let mut list = item("List entry\n7. Literal");
    let definition = ListDefinition {
        id: Uuid::new_v4(),
        start: 9,
        style: ListMarkerStyle::Decimal {
            prefix: String::new(),
            suffix: ".".into(),
        },
    };
    assert!(list.rich_text.insert(RichText::default()).set_list_prefix(
        &list.text,
        ListPrefix {
            range: 0..0,
            depth: 0,
            kind: ListKind::Numbered(9),
            list: Some(definition.clone())
        }
    ));
    assert!(number(&mut list));
    assert_eq!(list.text, "List entry\n1. Literal");
    let rich = list.rich_text.unwrap();
    let marker = &rich.list_prefixes()[0];
    assert_eq!(marker.range, 0..0);
    assert_eq!(marker.list, Some(definition.clone()));
    assert_eq!(definition.style.marker(9), "9.");
}

#[test]
fn ace_t03_partial_paragraph_selection_resists_length_changes() {
    let inside = (1..=11)
        .map(|index| {
            let original = if index <= 9 { "700" } else { "2" };
            format!("{original}. Paragraph {index}\n")
        })
        .collect::<String>();
    let original = format!("88. Before\n{inside}99. After");
    let start = original.find("Paragraph 1").unwrap() + 2;
    let end = original.find("Paragraph 11").unwrap() + 6;
    let doc = item(&original);
    let id = doc.id;
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, start..end);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert!(run(&mut workspace, ui, id, body, Command::Renumber));
        let text = &workspace.project.get(id).unwrap().text;
        let expected = (1..=11)
            .map(|index| format!("{index}. Paragraph {index}\n"))
            .collect::<String>();
        assert_eq!(text, &format!("88. Before\n{expected}99. After"));
        assert_eq!(
            egui::TextEdit::load_state(ui.ctx(), body)
                .unwrap()
                .cursor
                .char_range()
                .unwrap()
                .as_sorted_char_range(),
            start..end,
        );
    });
}

#[test]
fn ace_t04_prefix_style_and_anchors_round_trip_with_prior_edit() {
    let mut doc = item("007. Styled\n99) Other");
    let id = doc.id;
    let format = ParagraphFormat {
        alignment: ParagraphAlignment::Center,
        left_inset_twips: 480,
        ..Default::default()
    };
    let rich = doc.rich_text.insert(RichText::default());
    rich.apply_paragraph_style(0, format.clone());
    rich.apply(&doc.text, 0..1, FormatChange::Bold(true));
    rich.apply(&doc.text, 1..3, FormatChange::Italic(true));
    rich.apply(&doc.text, 3..4, FormatChange::Underline(true));
    rich.apply(&doc.text, 5..11, FormatChange::Bold(true));
    rich.set_link(&doc.text, 0..3, ReferenceTarget::Item(id));
    rich.add_annotation(&doc.text, 5..11, AnnotationKind::Comment, "Survivor")
        .unwrap();
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 2..2);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        let doc = workspace.project.get_mut(id).unwrap();
        let before = rich_view::TextSnapshot::capture(ui.ctx(), body, doc);
        doc.text.push('!');
        workspace
            .shared_text_history
            .record_action(ui, body, doc, before, Some("Earlier edit"));
        let original = (doc.text.clone(), doc.rich_text.clone());
        assert!(run(&mut workspace, ui, id, body, Command::Renumber));
        let doc = workspace.project.get_mut(id).unwrap();
        assert_eq!(doc.text, "1. Styled\n1) Other!");
        let rich = doc.rich_text.as_ref().unwrap();
        assert_eq!(rich.paragraph_style_at(0), Some(format.clone()));
        assert!(rich.format_at(0).bold && !rich.format_at(0).italic);
        assert!(rich.format_at(1).underline && rich.format_at(3).bold);
        assert_eq!(&doc.text[rich.links()[0].range.clone()], "1");
        assert_eq!(&doc.text[rich.annotations()[0].range.clone()], "Styled");
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("Renumber Paragraphs")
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
fn ace_t05_combined_shared_counters_include_refused_candidates_in_display_order() {
    for (spanning, numbered_title) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut first = item("7. Alpha\n6. Protected\n8) Beta");
        first.title = "First title".into();
        protect_number(&mut first, 9..12, 6);
        let mut second = item("5. Gamma\n9) Delta");
        second.title = if numbered_title {
            "42. Second title"
        } else {
            "Second title"
        }
        .into();
        let title = second.title.clone();
        let original = [first.text.clone(), second.text.clone()];
        let (mut workspace, group, ids) = combined([first, second]);
        let ctx = egui::Context::default();
        let selection = if spanning { 3..original[0].len() } else { 3..3 };
        initialize_selection(&mut workspace, &ctx, ids[0], selection);
        if spanning {
            span_into_second(&mut workspace, &ctx, ids, original[1].chars().count());
        }
        click_menu(&mut workspace, &ctx, Command::Renumber);
        let manuscript = |project: &Project| ids.map(|id| project.get(id).unwrap().text.clone());
        let expected = [
            "1. Alpha\n6. Protected\n1) Beta",
            if numbered_title {
                "4. Gamma\n2) Delta"
            } else {
                "3. Gamma\n2) Delta"
            },
        ];
        assert_eq!(manuscript(&workspace.project), expected);
        let group_item = workspace.project.get(group).unwrap();
        assert_eq!(
            group_item
                .children
                .iter()
                .map(|doc| doc.id)
                .collect::<Vec<_>>(),
            ids
        );
        assert_eq!(group_item.children[1].title, title);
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
            assert_eq!(manuscript(&workspace.project), expected);
        });
    }
}

#[test]
fn ace_t06_empty_no_candidate_and_refused_edits_preserve_history() {
    check_noop(Command::Renumber, "Plain text");

    let mut doc = item("7. Protected");
    protect_number(&mut doc, 0..3, 7);
    let id = doc.id;
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 0..0);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        let doc = workspace.project.get_mut(id).unwrap();
        for (character, label) in [('A', "First edit"), ('B', "Second edit")] {
            let before = rich_view::TextSnapshot::capture(ui.ctx(), body, doc);
            doc.text.push(character);
            workspace
                .shared_text_history
                .record_action(ui, body, doc, before, Some(label));
        }
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert!(!run(&mut workspace, ui, id, body, Command::Renumber));
        let doc = workspace.project.get(id).unwrap();
        assert_eq!(doc.text, "7. ProtectedA");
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
    });
}
