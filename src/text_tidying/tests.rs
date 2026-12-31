use super::*;

fn item(text: &str) -> Item {
    let mut item = Item::new("Manuscript", Kind::Text);
    item.text = text.to_owned();
    item
}

fn tidy(item: &mut Item, command: Command) -> bool {
    tidy_range(item, command, 0..item.text.len(), |_| true)
}

#[test]
fn tms_t02_selection_only_matches_inside_each_range() {
    let mut item = item("A    B  C");
    assert!(tidy_range(&mut item, Command::Spaces, 2..4, |_| true));
    assert_eq!(item.text, "A   B  C");
    assert!(!tidy_range(&mut item, Command::Spaces, 2..3, |_| true));
    assert_eq!(item.text, "A   B  C");
}

#[test]
fn tms_t03_space_classes_are_independent() {
    let mut item = item("  |   |    |  |  | | |\t\t|\n\n|  ");
    assert!(tidy(&mut item, Command::Spaces));
    assert_eq!(item.text, " | | |  |  | | |\t\t|\n\n|  ");
}

#[test]
fn tel_t01_newline_runs_at_edges_and_between_paragraphs() {
    for (text, expected) in [("\n\nA\n\n\nB\n", "A\nB"), ("\n\n", ""), ("\nA", "A")] {
        let mut item = item(text);
        assert!(tidy(&mut item, Command::EmptyLines));
        assert_eq!(item.text, expected);
    }
}

#[test]
fn tel_t02_selection_edges_are_exact() {
    let mut document = item("left\nA\n\nB\nright");
    assert!(tidy_range(
        &mut document,
        Command::EmptyLines,
        4..10,
        |_| true
    ));
    assert_eq!(document.text, "leftA\nBright");

    let mut document = item("A\n\n\nB");
    assert!(tidy_range(&mut document, Command::EmptyLines, 0..3, |_| {
        true
    }));
    assert_eq!(document.text, "A\nB");
}

use scribbler::{
    organization::ReferenceTarget,
    project::Project,
    rich_text::{AnnotationKind, FormatChange, ImageSource, ParagraphAlignment, ParagraphFormat},
};

fn workspace_with(items: impl IntoIterator<Item = Item>) -> Workspace {
    let mut workspace = Workspace::blank();
    let parent = workspace.project.items[0].id;
    for item in items {
        assert!(workspace.project.insert(item, parent, None));
    }
    workspace
}

fn select(workspace: &Workspace, ui: &egui::Ui, id: Uuid, range: Range<usize>) -> Id {
    let body = scrivenings::body_id(id, false);
    let text = &workspace.project.get(id).unwrap().text;
    crate::find_view::select_editor(ui.ctx(), body, text, range);
    ui.memory_mut(|memory| memory.request_focus(body));
    body
}

fn run(workspace: &mut Workspace, ui: &egui::Ui, id: Uuid, body: Id, command: Command) -> bool {
    let editor = workspace.text_tidying_target(ui).unwrap();
    assert_eq!((editor.document, editor.body), (id, body));
    workspace.tidy_text(ui, editor, command)
}

fn reopen(project: &Project) -> Project {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("text-tidying-{}.scbr", Uuid::new_v4()));
    project.write_new(&path).unwrap();
    let result = Project::read(&path);
    std::fs::remove_file(path).unwrap();
    result.unwrap()
}

#[test]
fn tms_t01_caret_cleans_both_sides_and_reopens() {
    let doc = item("A  B   C    D");
    let id = doc.id;
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 4..4);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert!(run(&mut workspace, ui, id, body, Command::Spaces));
        assert_eq!(
            rich_view::cursor_bytes(ui.ctx(), body, "A B C D"),
            Some(4..4)
        );
        assert_eq!(reopen(&workspace.project).get(id).unwrap().text, "A B C D");
    });
}

#[test]
fn tms_t04_rich_ranges_and_objects_survive_one_named_undo_and_redo() {
    let mut doc = item("é  🦉   link note");
    let rich = doc.rich_text.insert(RichText::default());
    rich.apply(&doc.text, 0..2, FormatChange::Underline(true));
    rich.apply(&doc.text, 2..3, FormatChange::Bold(true));
    rich.apply(&doc.text, 3..4, FormatChange::Italic(true));
    rich.apply(&doc.text, 8..10, FormatChange::Italic(true));
    rich.apply(&doc.text, 10..14, FormatChange::Bold(true));
    rich.set_link(&doc.text, 14..18, ReferenceTarget::Item(doc.id));
    let note = rich
        .add_annotation(&doc.text, 19..23, AnnotationKind::Comment, "Note")
        .unwrap();
    let end = doc.text.len();
    let image = rich
        .insert_image(
            &mut doc.text,
            end,
            "Object".into(),
            ImageSource::Embedded("AA==".into()),
        )
        .unwrap();
    let id = doc.id;
    let original = (doc.text.clone(), doc.rich_text.clone());
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 4..4);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert!(run(&mut workspace, ui, id, body, Command::Spaces));
        let doc = workspace.project.get(id).unwrap();
        assert!(doc.text.starts_with("é 🦉 link note"));
        let rich = doc.rich_text.as_ref().unwrap();
        assert!(rich.format_at(0).underline);
        assert!(rich.format_at(2).bold);
        assert!(!rich.format_at(2).italic);
        assert!(rich.format_at(7).italic);
        assert!(!rich.format_at(7).bold);
        assert_eq!(&doc.text[rich.links()[0].range.clone()], "link");
        assert_eq!(
            &doc.text[rich
                .annotations()
                .iter()
                .find(|entry| entry.id == note)
                .unwrap()
                .range
                .clone()],
            "note"
        );
        assert_eq!(rich.images()[0].id, image);
        assert!(doc.text.is_char_boundary(rich.images()[0].anchor));
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("Clean Spaces")
        );
        let cleaned = (doc.text.clone(), doc.rich_text.clone());
        let doc = workspace.project.get_mut(id).unwrap();
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert_eq!((&doc.text, &doc.rich_text), (&original.0, &original.1));
        assert!(!workspace.shared_text_history.can_replay(doc, false));
        assert!(workspace.shared_text_history.replay(ui, body, doc, true));
        assert_eq!((&doc.text, &doc.rich_text), (&cleaned.0, &cleaned.1));
    });
}

fn check_noop(command: Command, text: &str) {
    let doc = item(text);
    let id = doc.id;
    let empty = item("");
    let empty_id = empty.id;
    let mut workspace = workspace_with([doc, empty]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 0..0);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        let doc = workspace.project.get_mut(id).unwrap();
        let prior = rich_view::TextSnapshot::capture(ui.ctx(), body, doc);
        doc.text.push('X');
        workspace
            .shared_text_history
            .record_action(ui, body, doc, prior, Some("Previous edit"));
        assert!(!run(&mut workspace, ui, id, body, command));
        let doc = workspace.project.get_mut(id).unwrap();
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("Previous edit")
        );
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert!(!run(&mut workspace, ui, id, body, command));
        let doc = workspace.project.get(id).unwrap();
        assert_eq!(doc.text, text);
        assert_eq!(
            workspace.shared_text_history.action(doc, true),
            Some("Previous edit")
        );

        ui.add_enabled_ui(false, |ui| {
            workspace.observe_text_tidying_editor(ui, id, body, None)
        });
        assert!(workspace.text_tidying_target(ui).is_none());
        let empty_body = select(&workspace, ui, empty_id, 0..0);
        workspace.observe_text_tidying_editor(ui, empty_id, empty_body, None);
        assert!(workspace.text_tidying_target(ui).is_none());
        let plain = Id::new("plain-text field");
        ui.memory_mut(|memory| memory.request_focus(plain));
        assert!(workspace.text_tidying_target(ui).is_none());
        assert!(!workspace.shared_text_history.contains(empty_id));
        assert_eq!(workspace.project.get(id).unwrap().text, text);
    });
}

#[test]
fn tms_t05_no_match_preserves_undo_and_redo_and_requires_editable_nonempty_body() {
    check_noop(Command::Spaces, "A B");
}

#[test]
fn tel_t06_no_match_preserves_undo_and_redo_and_requires_editable_nonempty_body() {
    check_noop(Command::EmptyLines, "A\nB");
}

#[test]
fn tms_t06_protected_pair_stays_and_eligible_pair_alone_enters_history() {
    let mut doc = item("A  B  C");
    let id = doc.id;
    let rich = doc.rich_text.insert(RichText::default());
    rich.add_annotation(&doc.text, 2..3, AnnotationKind::Comment, "Protected anchor")
        .unwrap();
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 0..0);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert!(run(&mut workspace, ui, id, body, Command::Spaces));
        let doc = workspace.project.get_mut(id).unwrap();
        assert_eq!(doc.text, "A  B C");
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert_eq!(doc.text, "A  B  C");
        assert!(!workspace.shared_text_history.can_replay(doc, false));
    });

    let mut doc = item("A     B");
    assert!(tidy_range(&mut doc, Command::Spaces, 0..7, |pair| *pair != (2..4)));
    assert_eq!(doc.text, "A   B");
}

#[test]
fn tel_t03_raw_breaks_space_and_tab_lines_and_manuscript_page_break() {
    for (text, expected) in [
        ("A\r\n\u{2028}B\u{2029}C", "A\rB\u{2029}C"),
        ("A\u{b}\u{85}\nB", "A\u{b}B"),
        ("A\n \n\t\nB", "A\n \n\t\nB"),
        ("A\n\n\u{c}\n\nB", "A\n\u{c}\nB"),
    ] {
        let mut doc = item(text);
        tidy(&mut doc, Command::EmptyLines);
        assert_eq!(doc.text, expected);
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("text-tidying-{}.txt", Uuid::new_v4()));
    std::fs::write(&path, b"A\r\nB").unwrap();
    let imported = scribbler::interchange::import_file(&path);
    std::fs::remove_file(path).unwrap();
    let mut imported = imported.unwrap();
    assert_eq!(imported.text.as_bytes(), b"A\r\nB");
    assert!(tidy(&mut imported, Command::EmptyLines));
    assert_eq!(imported.text, "A\rB");
}

#[test]
fn tel_t04_break_and_surviving_styles_and_link_round_trip() {
    let mut doc = item("\nAlpha\n\nBeta\n\nGamma");
    let id = doc.id;
    let rich = doc.rich_text.insert(RichText::default());
    let blank = ParagraphFormat {
        alignment: ParagraphAlignment::Right,
        ..Default::default()
    };
    let alpha = ParagraphFormat {
        alignment: ParagraphAlignment::Center,
        ..Default::default()
    };
    let beta = ParagraphFormat {
        alignment: ParagraphAlignment::Justified,
        ..Default::default()
    };
    rich.apply_paragraph_style(0, blank);
    rich.apply_paragraph_style(1, alpha.clone());
    rich.apply_paragraph_style(8, beta.clone());
    rich.apply(&doc.text, 1..7, FormatChange::Bold(true));
    rich.set_link(&doc.text, 5..10, ReferenceTarget::Item(id));
    let original = (doc.text.clone(), doc.rich_text.clone());
    let mut workspace = workspace_with([doc]);
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let body = select(&workspace, ui, id, 0..0);
        workspace.observe_text_tidying_editor(ui, id, body, None);
        assert!(run(&mut workspace, ui, id, body, Command::EmptyLines));
        let doc = workspace.project.get(id).unwrap();
        assert_eq!(doc.text, "Alpha\nBeta\nGamma");
        let rich = doc.rich_text.as_ref().unwrap();
        assert_eq!(rich.paragraph_style_at(0), Some(alpha.clone()));
        assert_eq!(rich.paragraph_style_at(6), Some(beta.clone()));
        assert!(rich.format_at(5).bold);
        assert_eq!(&doc.text[rich.links()[0].range.clone()], "a\nBe");
        let cleaned = (doc.text.clone(), doc.rich_text.clone());
        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("Clean Line Breaks")
        );
        let doc = workspace.project.get_mut(id).unwrap();
        assert!(workspace.shared_text_history.replay(ui, body, doc, false));
        assert_eq!((&doc.text, &doc.rich_text), (&original.0, &original.1));
        assert!(!workspace.shared_text_history.can_replay(doc, false));
        assert!(workspace.shared_text_history.replay(ui, body, doc, true));
        let reopened = reopen(&workspace.project);
        let doc = reopened.get(id).unwrap();
        assert_eq!((&doc.text, &doc.rich_text), (&cleaned.0, &cleaned.1));
    });
}

#[test]
fn tel_t05_combined_scopes_keep_titles_and_dividers_and_group_undo() {
    for trial in ["caret", "local", "spanning", "unchanged focused member"] {
        let mut group = Item::new("Manuscript", Kind::Folder);
        let mut first = item("\nA\n\nB\n");
        first.title = "First title".into();
        if trial == "unchanged focused member" {
            first.text = "A\nB".into();
        }
        let mut second = item("\nC\n\nD\n");
        second.title = "Second title".into();
        let ids = [first.id, second.id];
        let titles = [first.title.clone(), second.title.clone()];
        let originals = [first.text.clone(), second.text.clone()];
        group.children = vec![first, second];
        let group_id = group.id;
        let mut workspace = workspace_with([group]);
        workspace.preferences.scrivenings.show_titles = true;
        workspace.open_in_pane(Some(group_id), false);
        workspace.continuous[0] = true;
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| workspace.editor_content(ui, false));
        let settings = workspace.preferences.scrivenings;
        let divider = |project: &Project| {
            let item = project.get(ids[1]).unwrap();
            std::mem::discriminant(&scrivenings::section_break(
                item,
                settings,
                false,
                scribbler::preferences::ScriveningsDivider::Corner,
            ))
        };
        let original_divider = divider(&workspace.project);
        let modifiers = egui::Modifiers::SHIFT;
        let input = if trial == "spanning" {
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                modifiers,
                ..Default::default()
            }
        } else {
            Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            workspace.begin_formatting_finder(ui.ctx(), false);
            let selection = match trial {
                "local" => 1..5,
                "spanning" => originals[0].len()..originals[0].len(),
                _ => 0..0,
            };
            let mut active = ids[0];
            let mut body = select(&workspace, ui, active, selection);
            if trial == "spanning" {
                let sections =
                    scrivenings::sections(workspace.project.get(group_id).unwrap(), false);
                let session = &mut workspace.scrivenings_sessions[0];
                session.current = Some(active);
                session.navigate(ui, &sections, &workspace.project, false);
                assert!(session.has_spanning_selection());
                active = ids[1];
                body = scrivenings::body_id(active, false);
            }
            workspace.observe_text_tidying_editor(ui, active, body, Some(false));
            assert_eq!(
                run(&mut workspace, ui, active, body, Command::EmptyLines),
                trial != "spanning"
            );
            let manuscript =
                |project: &Project| ids.map(|id| project.get(id).unwrap().text.clone());
            match trial {
                "caret" | "unchanged focused member" => {
                    assert_eq!(manuscript(&workspace.project), ["A\nB", "C\nD"]);
                    let focused = workspace.project.get(active).unwrap();
                    assert_eq!(
                        workspace.shared_text_history.action(focused, false),
                        Some("Clean Line Breaks")
                    );
                    assert!(workspace.shared_text_history.replay_group(
                        ui,
                        &mut workspace.project,
                        active,
                        false
                    ));
                    assert_eq!(manuscript(&workspace.project), originals);
                    assert!(workspace.shared_text_history.replay_group(
                        ui,
                        &mut workspace.project,
                        active,
                        true
                    ));
                    assert_eq!(manuscript(&workspace.project), ["A\nB", "C\nD"]);
                }
                "local" => assert_eq!(manuscript(&workspace.project), ["\nA\nB\n", "\nC\n\nD\n"]),
                _ => {
                    assert_eq!(manuscript(&workspace.project), originals);
                    assert!(!workspace.shared_text_history.contains(active));
                }
            }
            assert_eq!(
                ids.map(|id| workspace.project.get(id).unwrap().title.clone()),
                titles
            );
            assert_eq!(divider(&workspace.project), original_divider);
        });
    }
}

#[test]
fn edit_menu_applies_cleanup_after_popup_takes_editor_focus() {
    let doc = item("A  B   C");
    let id = doc.id;
    let mut workspace = workspace_with([doc]);
    workspace.open_in_pane(Some(id), false);
    let ctx = egui::Context::default();
    let mut draw = |events| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1300.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                workspace.toolbar(ui);
                workspace.edit_text_item(ui, id, false);
            },
        )
    };
    let body = scrivenings::body_id(id, false);
    ctx.memory_mut(|memory| memory.request_focus(body));
    let shape_position = |label: &str, output: egui::FullOutput| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            _ => None,
        })
    };
    for label in ["Edit", "Text Tidying", Command::Spaces.label()] {
        let frame = draw(Vec::new());
        let pos = shape_position(label, frame).unwrap_or_else(|| panic!("missing {label}"));
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(vec![egui::Event::PointerMoved(pos), event(true)]);
        draw(vec![event(false)]);
    }
    assert_eq!(workspace.project.get(id).unwrap().text, "A B C");
}

mod more;

mod gremlins;

mod numbered;

mod page_breaks;

mod links;
