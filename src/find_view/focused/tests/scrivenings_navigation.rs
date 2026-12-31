use super::*;
use crate::{Workspace, scrivenings};

fn manuscript(texts: &[&str]) -> (Workspace, Vec<uuid::Uuid>) {
    let mut workspace = Workspace::blank();
    let first = workspace.selected.unwrap();
    workspace.project.get_mut(first).unwrap().text = texts[0].into();
    let mut documents = vec![first];
    for text in &texts[1..] {
        let child = item(text);
        documents.push(child.id);
        workspace.project.items[0].children.push(child);
    }
    (workspace, documents)
}

fn draw(workspace: &mut Workspace, ui: &mut egui::Ui, documents: &[uuid::Uuid]) {
    workspace.find.begin_window(ui.ctx());
    workspace.continuous_editor(ui, documents.to_vec(), "Scrivenings Find", false);
    workspace.find.end_window(ui.ctx());
}

fn selected(
    workspace: &Workspace,
    ctx: &egui::Context,
    document: uuid::Uuid,
    secondary: bool,
    title: bool,
    expected: &str,
) -> Range<usize> {
    let item = workspace.project.get(document).unwrap();
    let (editor, text) = if title {
        (scrivenings::title_id(document, secondary), &item.title)
    } else {
        (scrivenings::body_id(document, secondary), &item.text)
    };
    let range = editor_selection(ctx, editor, text);
    assert_eq!(text.get(range.clone()), Some(expected));
    assert_eq!(
        workspace.scrivenings_sessions[usize::from(secondary)].current,
        Some(document)
    );
    assert_eq!(workspace.find.focused.target.unwrap().editor, editor);
    range
}

fn assert_unchanged(workspace: &Workspace, before: &[u8], dirty: bool) {
    assert_eq!(serde_json::to_vec(&workspace.project).unwrap(), before);
    assert_eq!(workspace.dirty(), dirty);
    for session in &workspace.scrivenings_sessions {
        assert!(session.history.document(false).is_none());
        assert!(session.history.document(true).is_none());
    }
}

#[test]
fn sofn_t01_next_reaches_and_reveals_offscreen_members_then_wraps() {
    let long = format!("orbit and orbit\n{}", "Spacer line.\n".repeat(900));
    let (mut workspace, ids) = manuscript(&[&long, "orbit", "orbit"]);
    let before = serde_json::to_vec(&workspace.project).unwrap();
    let dirty = workspace.dirty();
    let context = egui::Context::default();
    context.global_style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
    let c_editor = scrivenings::body_id(ids[2], false);
    frame(&context, ViewportId::ROOT, true, vec![], |ui| {
        select_and_scroll(
            ui.ctx(),
            scrivenings::body_id(ids[0], false),
            &long,
            0..5,
            true,
        );
        draw(&mut workspace, ui, &ids);
        assert!(ui.ctx().read_response(c_editor).unwrap().rect.top() > ui.clip_rect().bottom());
    });
    workspace.find.query = "orbit".into();
    workspace.find.visible = true;
    for (index, range) in [(0, 10..15), (1, 0..5), (2, 0..5), (0, 0..5)] {
        frame(&context, ViewportId::ROOT, false, vec![], |ui| {
            workspace
                .find
                .queue(ui.ctx(), Command::Navigate(FindDirection::Forward), false);
            draw(&mut workspace, ui, &ids);
            assert_eq!(
                selected(&workspace, ui.ctx(), ids[index], false, false, "orbit"),
                range
            );
        });
        if index == 2 {
            frame(&context, ViewportId::ROOT, false, vec![], |ui| {
                draw(&mut workspace, ui, &ids);
                let body = ui.ctx().read_response(c_editor).unwrap().rect;
                assert!(
                    body.intersects(ui.clip_rect()),
                    "{body:?} outside {:?}",
                    ui.clip_rect()
                );
            });
        }
    }
    assert_unchanged(&workspace, &before, dirty);
}

#[test]
fn sofn_t02_previous_wraps_and_advances_with_find_open_or_closed() {
    for visible in [true, false] {
        let (mut workspace, ids) = manuscript(&["orbit and orbit", "orbit", "orbit"]);
        let before = serde_json::to_vec(&workspace.project).unwrap();
        let dirty = workspace.dirty();
        let context = egui::Context::default();
        frame(&context, ViewportId::ROOT, true, vec![], |ui| {
            select_and_scroll(
                ui.ctx(),
                scrivenings::body_id(ids[0], false),
                "orbit and orbit",
                0..0,
                true,
            );
            draw(&mut workspace, ui, &ids);
        });
        workspace.find.query = "orbit".into();
        workspace.find.visible = visible;
        for (index, range, direction) in [
            (2, 0..5, FindDirection::Backward),
            (1, 0..5, FindDirection::Backward),
            (0, 10..15, FindDirection::Backward),
            (0, 0..5, FindDirection::Backward),
            (0, 10..15, FindDirection::Forward),
        ] {
            let modifiers = if direction == FindDirection::Backward {
                Modifiers::COMMAND | Modifiers::SHIFT
            } else {
                Modifiers::COMMAND
            };
            let events = (!visible)
                .then(|| keyboard(Key::G, modifiers))
                .into_iter()
                .collect();
            frame(&context, ViewportId::ROOT, !visible, events, |ui| {
                if visible {
                    workspace
                        .find
                        .queue(ui.ctx(), Command::Navigate(direction), true);
                }
                draw(&mut workspace, ui, &ids);
                assert_eq!(
                    selected(&workspace, ui.ctx(), ids[index], false, false, "orbit"),
                    range
                );
                assert_eq!(workspace.find.visible, visible);
            });
        }
        assert_unchanged(&workspace, &before, dirty);
    }
}

#[test]
fn sofn_t03_find_targets_the_last_active_split_or_independent_notes() {
    let (mut workspace, ids) =
        manuscript(&["primary", "orbit", "secondary", "orbit", "orbit outside"]);
    let before = serde_json::to_vec(&workspace.project).unwrap();
    let dirty = workspace.dirty();
    let context = egui::Context::default();
    let notes_id = Id::new("Inspector notes");
    let mut notes = "orbit in notes".to_owned();
    let draw = |workspace: &mut Workspace, ui: &mut egui::Ui, notes: &mut String| {
        workspace.find.begin_window(ui.ctx());
        ui.columns(2, |column| {
            workspace.continuous_editor(&mut column[0], ids[..2].to_vec(), "primary Find", false);
            workspace.continuous_editor(&mut column[1], ids[2..4].to_vec(), "secondary Find", true);
        });
        workspace.find.metadata(ui, notes_id, notes, true);
        ui.add(TextEdit::multiline(notes).id(notes_id));
        workspace.find.end_window(ui.ctx());
    };
    workspace.find.query = "orbit".into();
    workspace.find.visible = true;
    for (secondary, start, hit) in [(true, 2, 3), (false, 0, 1)] {
        frame(&context, ViewportId::ROOT, true, vec![], |ui| {
            ui.memory_mut(|memory| {
                memory.request_focus(scrivenings::body_id(ids[start], secondary))
            });
            draw(&mut workspace, ui, &mut notes);
        });
        frame(&context, ViewportId::ROOT, false, vec![], |ui| {
            workspace
                .find
                .queue(ui.ctx(), Command::Navigate(FindDirection::Forward), false);
            draw(&mut workspace, ui, &mut notes);
            assert_eq!(workspace.active_secondary, secondary);
            assert_eq!(
                selected(&workspace, ui.ctx(), ids[hit], secondary, false, "orbit"),
                0..5
            );
            assert!(
                editor_selection(
                    ui.ctx(),
                    scrivenings::body_id(ids[4], secondary),
                    "orbit outside"
                )
                .is_empty()
            );
        });
    }
    frame(&context, ViewportId::ROOT, true, vec![], |ui| {
        ui.memory_mut(|memory| memory.request_focus(notes_id));
        draw(&mut workspace, ui, &mut notes);
    });
    frame(&context, ViewportId::ROOT, false, vec![], |ui| {
        workspace.find.query = "notes".into();
        workspace
            .find
            .queue(ui.ctx(), Command::Navigate(FindDirection::Forward), false);
        draw(&mut workspace, ui, &mut notes);
        assert_eq!(workspace.find.focused.target.unwrap().editor, notes_id);
        assert_eq!(
            &notes[editor_selection(ui.ctx(), notes_id, &notes)],
            "notes"
        );
        assert_eq!(workspace.scrivenings_sessions[0].current, Some(ids[1]));
        assert_eq!(workspace.scrivenings_sessions[1].current, Some(ids[3]));
    });
    assert_unchanged(&workspace, &before, dirty);
}

#[test]
fn sofn_t04_ordinary_case_whole_word_and_diacritic_options_apply_across_members() {
    type Case = (bool, bool, bool, &'static [(usize, &'static str)]);
    let configurations: &[Case] = &[
        (
            false,
            false,
            false,
            &[(1, "cafe"), (2, "cafe"), (3, "CAFE")],
        ),
        (false, true, false, &[(1, "cafe"), (2, "cafe")]),
        (true, false, false, &[(1, "cafe"), (3, "CAFE")]),
        #[cfg(target_os = "macos")]
        (
            false,
            false,
            true,
            &[(0, "Café"), (1, "cafe\u{301}"), (2, "cafe"), (3, "CAFE")],
        ),
        #[cfg(target_os = "macos")]
        (false, true, true, &[(1, "cafe\u{301}"), (2, "cafe")]),
        #[cfg(target_os = "macos")]
        (
            true,
            false,
            true,
            &[(0, "Café"), (1, "cafe\u{301}"), (3, "CAFE")],
        ),
        #[cfg(target_os = "macos")]
        (true, true, true, &[(1, "cafe\u{301}")]),
    ];
    for &(whole_word, case_sensitive, ignore_diacritics, expected) in configurations {
        let (mut workspace, ids) = manuscript(&["Café", "cafe\u{301}", "cafeteria", "CAFE"]);
        let before = serde_json::to_vec(&workspace.project).unwrap();
        let dirty = workspace.dirty();
        let context = egui::Context::default();
        workspace.find.mode = if whole_word {
            FindMode::WholeWords
        } else {
            FindMode::Contains
        };
        workspace.find.options = DocumentFindOptions {
            case_sensitive,
            whole_word,
        };
        workspace.find.ignore_diacritics = ignore_diacritics;
        frame(&context, ViewportId::ROOT, true, vec![], |ui| {
            select_and_scroll(
                ui.ctx(),
                scrivenings::body_id(ids[0], false),
                "Café",
                0..0,
                true,
            );
            draw(&mut workspace, ui, &ids);
        });
        workspace.find.query = "cafe".into();
        for &(index, text) in expected.iter().chain(&expected[..1]) {
            frame(
                &context,
                ViewportId::ROOT,
                true,
                vec![keyboard(Key::G, Modifiers::COMMAND)],
                |ui| {
                    draw(&mut workspace, ui, &ids);
                    selected(&workspace, ui.ctx(), ids[index], false, false, text);
                },
            );
        }
        assert_unchanged(&workspace, &before, dirty);
    }
}

#[test]
fn sofn_t05_visible_titles_and_enclosing_body_join_the_navigation_order() {
    for (group_visible, titles_visible) in
        [(true, true), (false, true), (true, false), (false, false)]
    {
        let (mut workspace, ids) = manuscript(&["No body hit", "", "orbit"]);
        let group = &mut workspace.project.items[0];
        group.text = "orbit in enclosing group".into();
        let group_id = group.id;
        group.children[0].title = "orbit in title".into();
        workspace.preferences.scrivenings.show_titles = titles_visible;
        workspace.preferences.scrivenings.folders_only = false;
        let sections: Vec<_> = scrivenings::sections(group, group_visible)
            .into_iter()
            .map(|section| section.id)
            .collect();
        let before = serde_json::to_vec(&workspace.project).unwrap();
        let dirty = workspace.dirty();
        let context = egui::Context::default();
        let start = sections[0];
        let editor = if titles_visible {
            scrivenings::title_id(start, false)
        } else {
            scrivenings::body_id(start, false)
        };
        frame(&context, ViewportId::ROOT, true, vec![], |ui| {
            select_and_scroll(ui.ctx(), editor, "", 0..0, true);
            draw(&mut workspace, ui, &sections);
        });
        workspace.find.query = "orbit".into();
        let expected: Vec<_> = [
            (group_visible, group_id, false),
            (titles_visible, ids[0], true),
            (true, ids[2], false),
        ]
        .into_iter()
        .filter(|(visible, _, _)| *visible)
        .collect();
        for &(_, id, title) in expected.iter().chain(&expected[..1]) {
            frame(
                &context,
                ViewportId::ROOT,
                true,
                vec![keyboard(Key::G, Modifiers::COMMAND)],
                |ui| {
                    draw(&mut workspace, ui, &sections);
                    assert_eq!(
                        selected(&workspace, ui.ctx(), id, false, title, "orbit"),
                        0..5
                    );
                },
            );
        }
        assert_unchanged(&workspace, &before, dirty);
    }
}

#[test]
fn sofn_t06_empty_absent_and_cross_boundary_find_leave_content_and_undo_unchanged() {
    let (mut workspace, ids) = manuscript(&["first", "orbit"]);
    workspace.preferences.scrivenings.prose_divider =
        scribbler::preferences::ScriveningsDivider::Corner;
    let before = serde_json::to_vec(&workspace.project).unwrap();
    let dirty = workspace.dirty();
    let context = egui::Context::default();
    let editor = scrivenings::body_id(ids[0], false);
    frame(&context, ViewportId::ROOT, true, vec![], |ui| {
        select_and_scroll(ui.ctx(), editor, "first", 0..0, true);
        draw(&mut workspace, ui, &ids);
    });
    for (query, expected, range) in [
        ("absent", "Not found", 0..0),
        ("", "Not found", 0..0),
        ("first\norbit", "Match selected", 0..5),
    ] {
        workspace.find.query = query.into();
        frame(
            &context,
            ViewportId::ROOT,
            true,
            vec![keyboard(Key::G, Modifiers::COMMAND)],
            |ui| {
                draw(&mut workspace, ui, &ids);
                assert_eq!(workspace.find.message, expected);
                assert_eq!(editor_selection(ui.ctx(), editor, "first"), range);
            },
        );
    }
    workspace.find.replacement = "Changed".into();
    for command in [Command::Replace, Command::ReplaceAll] {
        frame(&context, ViewportId::ROOT, true, vec![], |ui| {
            workspace.find.queue(ui.ctx(), command, false);
            draw(&mut workspace, ui, &ids);
            assert_unchanged(&workspace, &before, dirty);
        });
    }
}
