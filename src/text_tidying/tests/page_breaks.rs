use super::{
    more::{click_labels, click_menu, combined, draw, initialize_selection, span_into_second},
    *,
};
use scribbler::{
    compile::{CompileSettings, SectionSeparator, SectionSeparators},
    preferences::{PageViewChoice, ScriveningsDivider},
    print::MANUSCRIPT_PAGE_BREAK,
    rich_text::ParagraphKeep,
};

#[test]
fn tpb_t01_caret_and_selection_remove_only_form_feeds_throughout_body() {
    for range in [2..2, 1..4] {
        let text = "\x0cA\x0c\x0cB\nC\rD\u{2028}E\u{2029}F\x0c";
        let expected = "AB\nC\rD\u{2028}E\u{2029}F";
        let doc = item(text);
        let id = doc.id;
        let mut workspace = workspace_with([doc]);
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let body = select(&workspace, ui, id, range.clone());
            workspace.observe_text_tidying_editor(ui, id, body, None);
            assert!(run(&mut workspace, ui, id, body, Command::PageBreaks));
            assert_eq!(workspace.project.get(id).unwrap().text, expected);
            assert_eq!(
                egui::TextEdit::load_state(ui.ctx(), body)
                    .unwrap()
                    .cursor
                    .char_range()
                    .unwrap()
                    .as_sorted_char_range(),
                range,
            );
        });
    }
}

#[test]
fn tpb_t02_removes_built_in_marker_and_preserves_pagination_settings() {
    let mut doc = item("First\nSecond");
    let id = doc.id;
    let paragraph = ParagraphFormat {
        keep_with_next: ParagraphKeep::Atomic,
        ..Default::default()
    };
    doc.rich_text
        .insert(RichText::default())
        .apply_paragraph_style(6, paragraph.clone());
    let mut separators = SectionSeparators::default();
    separators.text.between = SectionSeparator::PageBreak;
    let mut compile = CompileSettings::default();
    compile.section_separators = Some(separators);
    let mut workspace = workspace_with([doc]);
    workspace.project.compile_settings = Some(compile.clone());
    workspace.open_in_pane(Some(id), false);
    let ctx = egui::Context::default();
    initialize_selection(&mut workspace, &ctx, id, 2..2);
    click_labels(
        &mut workspace,
        &ctx,
        ["Writing Tools", "Insert Page Break"],
    );
    let assert_pagination_settings = |project: &Project, paragraph_start| {
        let doc = project.get(id).unwrap();
        assert_eq!(
            doc.rich_text
                .as_ref()
                .unwrap()
                .paragraph_style_at(paragraph_start),
            Some(paragraph.clone())
        );
        assert_eq!(project.compile_settings.as_ref(), Some(&compile));
    };
    let doc = workspace.project.get(id).unwrap();
    assert_eq!(MANUSCRIPT_PAGE_BREAK, "\x0c");
    assert_eq!(doc.text, format!("Fi{MANUSCRIPT_PAGE_BREAK}rst\nSecond"));
    assert_pagination_settings(&workspace.project, 7);
    // Focus the manuscript after using the header menu.
    initialize_selection(&mut workspace, &ctx, id, 3..3);
    click_menu(&mut workspace, &ctx, Command::PageBreaks);
    let doc = workspace.project.get(id).unwrap();
    assert_eq!(doc.text, "First\nSecond");
    assert_pagination_settings(&workspace.project, 6);

    let reopened = reopen(&workspace.project);
    assert_eq!(reopened.get(id).unwrap().text, "First\nSecond");
    assert_pagination_settings(&reopened, 6);
}

#[test]
fn tpb_t03_rich_content_and_earlier_edit_survive_undo_redo_and_reopen() {
    let mut doc = item("é\x0c🦉 li\x0cnk no\x0cte\x0c");
    let id = doc.id;
    let rich = doc.rich_text.insert(RichText::default());
    let label = |name: &str| {
        let start = doc.text.find(name).unwrap();
        start..start + name.len()
    };
    rich.apply(&doc.text, label("é\x0c🦉"), FormatChange::Bold(true));
    rich.set_link(&doc.text, label("li\x0cnk"), ReferenceTarget::Item(id));
    rich.add_annotation(
        &doc.text,
        label("no\x0cte"),
        AnnotationKind::Comment,
        "Keep",
    )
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
    doc.text.push('\x0c');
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
        assert!(run(&mut workspace, ui, id, body, Command::PageBreaks));
        let doc = workspace.project.get_mut(id).unwrap();
        assert_eq!(doc.text, "é🦉 link note\n\u{fffc}!");
        let rich = doc.rich_text.as_ref().unwrap();
        assert!(rich.format_at(0).bold && rich.format_at(2).bold);
        assert_eq!(&doc.text[rich.links()[0].range.clone()], "link");
        assert_eq!(&doc.text[rich.annotations()[0].range.clone()], "note");
        assert_eq!(rich.images()[0].id, image);
        assert!(doc.text[rich.images()[0].anchor..].starts_with('\u{fffc}'));
        let cleaned = (doc.text.clone(), doc.rich_text.clone());
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("Remove Page Breaks")
        );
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
fn tpb_t04_refuses_one_adjacent_break_and_continues() {
    let mut doc = item("A\x0c\x0cB\x0cC");
    let id = doc.id;
    doc.rich_text
        .insert(RichText::default())
        .add_annotation(&doc.text, 1..2, AnnotationKind::Comment, "Protected")
        .unwrap();
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 0..0);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert!(run(&mut workspace, ui, id, body, Command::PageBreaks));
        let doc = workspace.project.get_mut(id).unwrap();
        assert_eq!(doc.text, "A\x0cBC");
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert_eq!(doc.text, "A\x0c\x0cB\x0cC");
        assert!(workspace.shared_text_history.replay(ui, body, doc, true));
        assert_eq!(doc.text, "A\x0cBC");
    });
}

#[test]
fn tpb_t05_combined_menu_retains_generated_page_divider_with_caret_and_span() {
    for spanning in [false, true] {
        let mut first = item("Al\x0cpha");
        first.title = "First title".into();
        let mut second = item("Be\x0cta");
        second.title = "Second title".into();
        let original = [first.text.clone(), second.text.clone()];
        let (mut workspace, group, ids) = combined([first, second]);
        workspace.preferences.scrivenings.include_group_text = false;
        workspace.preferences.scrivenings.page_break_text = true;
        workspace.set_page_choice(
            false,
            PageViewChoice {
                enabled: true,
                facing: false,
            },
        );
        let ctx = egui::Context::default();
        let selection = if spanning { 1..original[0].len() } else { 1..1 };
        initialize_selection(&mut workspace, &ctx, ids[0], selection);
        if spanning {
            span_into_second(&mut workspace, &ctx, ids, 3);
        }
        let has_divider = |frame: &egui::FullOutput| {
            frame.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == egui::Color32::from_rgb(91, 91, 91))
        })
        };
        assert!(has_divider(&draw(&mut workspace, &ctx, Vec::new())));
        click_menu(&mut workspace, &ctx, Command::PageBreaks);
        assert!(has_divider(&draw(&mut workspace, &ctx, Vec::new())));
        let manuscript = |project: &Project| ids.map(|id| project.get(id).unwrap().text.clone());
        assert_eq!(manuscript(&workspace.project), ["Alpha", "Beta"]);
        let settings = workspace.preferences.scrivenings;
        assert!(matches!(
            scrivenings::section_break(
                workspace.project.get(ids[1]).unwrap(),
                settings,
                true,
                ScriveningsDivider::Corner
            ),
            scrivenings::SectionBreak::Page
        ));
        let group = workspace.project.get(group).unwrap();
        assert_eq!(
            group
                .children
                .iter()
                .map(|doc| (doc.id, doc.title.as_str()))
                .collect::<Vec<_>>(),
            [(ids[0], "First title"), (ids[1], "Second title")]
        );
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
            assert_eq!(manuscript(&workspace.project), ["Alpha", "Beta"]);
        });
    }
}

#[test]
fn tpb_t06_noop_disabled_and_fully_refused_preserve_undo_and_redo() {
    check_noop(Command::PageBreaks, "Clean");
    for refused in [false, true] {
        let text = if refused { "A\x0c" } else { "A" };
        let mut doc = item(text);
        if refused {
            doc.rich_text
                .insert(RichText::default())
                .add_annotation(&doc.text, 1..2, AnnotationKind::Comment, "Protected")
                .unwrap();
        }
        let id = doc.id;
        let mut workspace = workspace_with([doc]);
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let body = select(&workspace, ui, id, 0..0);
            workspace.observe_text_tidying_editor(ui, id, body, None);
            let doc = workspace.project.get_mut(id).unwrap();
            for (character, label) in [('B', "First edit"), ('C', "Second edit")] {
                let before = rich_view::TextSnapshot::capture(ui.ctx(), body, doc);
                doc.text.push(character);
                workspace
                    .shared_text_history
                    .record_action(ui, body, doc, before, Some(label));
            }
            assert!(workspace.shared_text_history.replay(ui, body, doc, false));
            assert!(!run(&mut workspace, ui, id, body, Command::PageBreaks));
            let doc = workspace.project.get(id).unwrap();
            assert_eq!(doc.text, format!("{text}B"));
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
}
