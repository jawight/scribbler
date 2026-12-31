use super::*;
use crate::Workspace;
use egui::{Context, Event, PointerButton, RawInput, Shape, vec2};

struct Editor {
    workspace: Workspace,
    context: Context,
    group: Uuid,
    first: Uuid,
    folder: Uuid,
    nested: Uuid,
    last: Uuid,
    show_toolbar: bool,
}

impl Editor {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        let draft = &mut workspace.project.items[0];
        draft.children.clear();
        let mut group = Item::new("Manuscript Group", Kind::Folder);
        group.text = "Group body".into();
        let mut first = Item::new("First Document", Kind::Text);
        first.text = "Prefix ALPHA".into();
        let mut folder = Item::new("Nested Folder", Kind::Folder);
        folder.text = "Folder body".into();
        folder.expanded = false;
        let mut nested = Item::new("", Kind::Text);
        nested.text = "OMEGA suffix".into();
        let last = Item::new("Empty Document", Kind::Text);
        let (group_id, first_id, folder_id, nested_id, last_id) =
            (group.id, first.id, folder.id, nested.id, last.id);
        folder.children.push(nested);
        group.children.extend([first, folder, last]);
        draft.children.push(group);
        workspace.open_in_pane(Some(group_id), false);
        workspace.continuous[0] = true;
        Self {
            workspace,
            context: Context::default(),
            group: group_id,
            first: first_id,
            folder: folder_id,
            nested: nested_id,
            last: last_id,
            show_toolbar: false,
        }
    }

    fn draw(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                Event::Key { modifiers, .. } | Event::PointerButton { modifiers, .. } => {
                    Some(*modifiers)
                }
                _ => None,
            })
            .unwrap_or_default();
        self.context.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1450.0))),
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    if self.show_toolbar {
                        self.workspace.begin_formatting_finder(ui.ctx(), false);
                        self.workspace.toolbar(ui);
                    }
                    self.workspace.editor_content(ui, false);
                });
            },
        )
    }

    fn binder(&mut self) -> egui::FullOutput {
        let context = Context::default();
        context.run_ui(RawInput::default(), |ui| {
            egui::CentralPanel::default().show_inside(ui, |ui| self.workspace.navigator(ui));
        })
    }

    fn y(&self, id: Uuid) -> f32 {
        self.context
            .read_response(body_id(id, false))
            .unwrap()
            .rect
            .top()
    }

    fn text(&self, id: Uuid) -> &str {
        &self.workspace.project.get(id).unwrap().text
    }

    fn set_cursor(&mut self, id: Uuid, start: usize, end: usize) {
        let body = body_id(id, false);
        let mut state = egui::TextEdit::load_state(&self.context, body).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(start),
                egui::text::CCursor::new(end),
            )));
        state.store(&self.context, body);
        self.context.memory_mut(|memory| memory.request_focus(body));
    }

    fn body_position(&self, id: Uuid) -> Pos2 {
        self.context
            .read_response(body_id(id, false))
            .unwrap()
            .rect
            .left_center()
            + vec2(18.0, 0.0)
    }

    fn click(&mut self, pos: Pos2) -> egui::FullOutput {
        self.draw(vec![Event::PointerMoved(pos), pointer(pos, true)]);
        self.draw(vec![pointer(pos, false)])
    }

    fn click_text(&mut self, label: &str, frame: &egui::FullOutput) -> egui::FullOutput {
        let pos = frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text {label}"));
        self.click(pos)
    }

    fn action(&mut self, label: &str) {
        let frame = self.draw(vec![]);
        self.click_text("⋯", &frame);
        let menu = self.draw(vec![]);
        self.click_text(label, &menu);
        self.draw(vec![]);
    }
}

fn pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn scrivenings_boundaries_a01_order_and_presentation() {
    let mut editor = Editor::new();
    editor.draw(vec![]);
    assert!(editor.y(editor.group) < editor.y(editor.first));
    assert!(editor.y(editor.first) < editor.y(editor.folder));
    assert!(editor.y(editor.folder) < editor.y(editor.nested));
    editor.workspace.preferences.scrivenings.include_group_text = false;
    let frame = editor.draw(vec![]);
    assert!(!frame.shapes.iter().any(|shape| matches!(&shape.shape,
        Shape::Text(text) if text.galley.text() == "Group body")));
    editor.workspace.preferences.scrivenings.include_group_text = true;

    let styles = [
        Divider::Divider,
        Divider::DashedLine,
        Divider::Corner,
        Divider::Bookish,
    ];
    let mut height = Vec::new();
    let mut line_count = Vec::new();
    for style in styles {
        let context = Context::default();
        let frame = context.run_ui(RawInput::default(), |ui| {
            egui::CentralPanel::default().show_inside(ui, |ui| {
                let top = ui.cursor().top();
                divider(ui, style, false);
                height.push(ui.cursor().top() - top);
            });
        });
        line_count.push(
            frame
                .shapes
                .iter()
                .filter(|shape| matches!(shape.shape, Shape::LineSegment { .. }))
                .count(),
        );
        if style == Divider::Bookish {
            assert!(frame.shapes.iter().any(|shape| matches!(&shape.shape,
                Shape::Circle(circle) if circle.radius == 2.5)));
        }
    }
    assert_eq!(height[2], 0.0);
    assert!(line_count[1] > line_count[0]);
    assert!(line_count[2] >= 4);

    editor.workspace.preferences.scrivenings.prose_divider = Divider::Bookish;
    editor.workspace.preferences.scrivenings.script_divider = Divider::DashedLine;
    let frame = editor.draw(vec![]);
    assert!(frame.shapes.iter().any(|shape| matches!(&shape.shape,
        Shape::Circle(circle) if circle.radius == 2.5)));
    editor
        .workspace
        .project
        .get_mut(editor.last)
        .unwrap()
        .set_script_mode(true, &Default::default());
    let frame = editor.draw(vec![]);
    assert!(!frame.shapes.iter().any(|shape| matches!(&shape.shape,
        Shape::Circle(circle) if circle.radius == 2.5)));
    editor.workspace.set_page_choice(
        false,
        scribbler::preferences::PageViewChoice {
            enabled: true,
            facing: false,
        },
    );
    let has_page_break = |frame: &egui::FullOutput| {
        frame.shapes.iter().any(|shape| {
            matches!(&shape.shape,
            Shape::Rect(rect) if rect.fill == egui::Color32::from_rgb(91, 91, 91))
        })
    };
    let frame = editor.draw(vec![]);
    assert!(!has_page_break(&frame));
    editor.workspace.preferences.scrivenings.page_break_folders = true;
    let frame = editor.draw(vec![]);
    assert!(has_page_break(&frame));
    assert!(editor.y(editor.folder) > editor.y(editor.first));
    editor.workspace.preferences.scrivenings.page_break_folders = false;
    editor.workspace.preferences.scrivenings.page_break_text = true;
    let frame = editor.draw(vec![]);
    assert!(has_page_break(&frame));
    assert!(editor.y(editor.first) > editor.y(editor.group));
    editor.workspace.set_page_choice(false, Default::default());

    assert!(editor.workspace.project.move_by(&[editor.first], 1));
    let expected = [
        editor.group,
        editor.folder,
        editor.nested,
        editor.first,
        editor.last,
    ];
    assert_eq!(
        sections(editor.workspace.project.get(editor.group).unwrap(), true)
            .into_iter()
            .map(|section| section.id)
            .collect::<Vec<_>>(),
        expected,
    );
    editor.draw(vec![]);
    editor.draw(vec![]);
    assert!(editor.y(editor.nested) < editor.y(editor.first));
    assert!(editor.workspace.project.trash(&[editor.last]));
    editor.draw(vec![]);
    editor.draw(vec![]);
    assert!(
        editor
            .context
            .read_response(body_id(editor.last, false))
            .is_none()
    );
    editor.set_cursor(editor.first, 7, 7);
    editor.action("Split at Cursor");
    let items = &editor.workspace.project.get(editor.group).unwrap().children;
    let split = items.last().unwrap();
    assert_eq!(split.text, "ALPHA");
    assert_eq!(editor.text(editor.first), "Prefix");
    assert!(editor.y(editor.first) < editor.y(split.id));
}

#[test]
fn scrivenings_boundaries_a02_titles_and_ownership() {
    let mut editor = Editor::new();
    editor.draw(vec![]);
    editor.workspace.preferences.scrivenings.show_titles = true;
    editor.draw(vec![]);
    let first_title = title_id(editor.first, false);
    let folder_title = title_id(editor.folder, false);
    let adaptive = title_id(editor.nested, false);
    let assigned_height = editor
        .context
        .read_response(first_title)
        .unwrap()
        .rect
        .height();
    let adaptive_response = editor.context.read_response(adaptive).unwrap();
    assert!(adaptive_response.rect.height() < assigned_height);
    let body_end = editor
        .context
        .read_response(body_id(editor.folder, false))
        .unwrap()
        .rect
        .bottom();
    let title_gap = editor
        .context
        .read_response(folder_title)
        .unwrap()
        .rect
        .top()
        - editor
            .context
            .read_response(body_id(editor.first, false))
            .unwrap()
            .rect
            .bottom();
    assert!(adaptive_response.rect.top() - body_end > title_gap);

    editor.workspace.preferences.scrivenings.folders_only = true;
    let frame = editor.draw(vec![]);
    let frame_titles = frame
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(frame_titles.contains(&"Nested Folder"));
    assert!(!frame_titles.contains(&"First Document"));
    editor.workspace.preferences.scrivenings.folders_only = false;
    editor.draw(vec![]);
    editor
        .context
        .memory_mut(|memory| memory.request_focus(first_title));
    editor.draw(vec![
        key(Key::A, Modifiers::COMMAND),
        Event::Text("Revised title".into()),
    ]);
    assert_eq!(
        editor.workspace.project.get(editor.first).unwrap().title,
        "Revised title"
    );

    editor.set_cursor(editor.first, 0, editor.text(editor.first).chars().count());
    editor.draw(vec![Event::Text("Revised body".into())]);
    let path =
        std::env::temp_dir().join(format!("scribbler-scrivenings-{}.project", Uuid::new_v4()));
    editor.workspace.project.write_new(&path).unwrap();
    let reopened = Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(reopened.get(editor.first).unwrap().title, "Revised title");
    assert_eq!(reopened.get(editor.first).unwrap().text, "Revised body");
    assert_eq!(reopened.get(editor.nested).unwrap().text, "OMEGA suffix");

    let preferences = serde_json::to_string(&editor.workspace.preferences).unwrap();
    let restored: scribbler::preferences::Preferences = serde_json::from_str(&preferences).unwrap();
    assert_eq!(
        restored.scrivenings,
        editor.workspace.preferences.scrivenings
    );
}

#[test]
fn scrivenings_boundaries_a03_editing_across_boundaries() {
    use scribbler::project_search::{ProjectReplacement, ReplaceOptions};

    let mut editor = Editor::new();
    let group = editor.workspace.project.get_mut(editor.group).unwrap();
    let nested = group.children[1].children.remove(0);
    group.children[1] = nested;
    editor.draw(vec![]);
    let first = editor.body_position(editor.first);
    let second = editor.body_position(editor.nested);
    editor.draw(vec![Event::PointerMoved(first), pointer(first, true)]);
    editor.draw(vec![Event::PointerMoved(second)]);
    editor.draw(vec![pointer(second, false)]);
    editor.draw(vec![key(Key::Delete, Modifiers::NONE)]);
    editor.draw(vec![Event::Text("X".into())]);
    editor.draw(vec![Event::Cut]);
    assert_eq!(editor.text(editor.first), "Prefix ALPHA");
    assert_eq!(editor.text(editor.nested), "OMEGA suffix");

    let mut replacement = ProjectReplacement::prepare(
        &editor.workspace.project,
        "ALPHAOMEGA".into(),
        "joined".into(),
        ReplaceOptions::default(),
        &[],
    )
    .unwrap();
    while replacement.step() {}
    assert!(replacement.finish().unwrap().1.is_empty());

    editor.click(first);
    editor.set_cursor(editor.first, 7, 12);
    let cut = editor.draw(vec![Event::Cut]);
    assert!(
        cut.platform_output
            .commands
            .iter()
            .any(|command| matches!(command,
        egui::OutputCommand::CopyText(text) if text == "ALPHA"))
    );
    editor.set_cursor(editor.nested, 0, 0);
    editor.draw(vec![Event::Paste("ALPHA".into())]);
    assert_eq!(editor.text(editor.first), "Prefix ");
    assert_eq!(editor.text(editor.nested), "ALPHAOMEGA suffix");

    editor.set_cursor(editor.first, 7, 7);
    editor.draw(vec![key(Key::Delete, Modifiers::NONE)]);
    editor.set_cursor(editor.nested, 0, 0);
    editor.draw(vec![key(Key::Backspace, Modifiers::NONE)]);
    assert_eq!(editor.text(editor.first), "Prefix ");
    assert_eq!(editor.text(editor.nested), "ALPHAOMEGA suffix");

    let end = editor.text(editor.nested).chars().count();
    editor.set_cursor(editor.nested, end, end);
    editor.draw(vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
    editor.draw(vec![Event::Text("blocked".into())]);
    assert_eq!(editor.text(editor.last), "");
    assert_eq!(editor.text(editor.nested), "ALPHAOMEGA suffix");
}

#[test]
fn scrivenings_boundaries_a04_header_selection_and_binder_tracking() {
    let mut editor = Editor::new();
    editor.draw(vec![]);
    editor.click(editor.body_position(editor.first));
    assert_eq!(
        editor.workspace.scrivenings_sessions[0].current,
        Some(editor.first)
    );
    assert_eq!(editor.workspace.selected, Some(editor.group));
    assert!(editor.workspace.tree_reveal.is_none());

    let marker = |frame: &egui::FullOutput| {
        frame.shapes.iter().any(|shape| {
            matches!(&shape.shape,
            Shape::Circle(circle) if circle.radius == 2.5)
        })
    };
    assert!(marker(&editor.binder()));

    let end = editor.text(editor.first).chars().count();
    editor.set_cursor(editor.first, end, end);
    editor.draw(vec![key(Key::ArrowRight, Modifiers::NONE)]);
    assert_eq!(
        editor.workspace.scrivenings_sessions[0].current,
        Some(editor.folder)
    );
    editor.click(editor.body_position(editor.nested));
    assert_eq!(
        editor.workspace.scrivenings_sessions[0].current,
        Some(editor.nested)
    );
    assert!(
        !editor
            .workspace
            .project
            .get(editor.folder)
            .unwrap()
            .expanded
    );
    assert!(!marker(&editor.binder()));
    editor.workspace.project.get_mut(editor.last).unwrap().text = "More text
"
    .repeat(170);
    editor.draw(vec![]);
    editor.draw(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        delta: vec2(0.0, -120.0),
        modifiers: Modifiers::NONE,
    }]);
    assert_eq!(
        editor.workspace.scrivenings_sessions[0].current,
        Some(editor.nested)
    );
    assert_eq!(editor.workspace.selected, Some(editor.group));
    assert!(editor.workspace.tree_reveal.is_none());

    editor.action("Select Current Text");
    let body = body_id(editor.nested, false);
    let state = egui::TextEdit::load_state(&editor.context, body).unwrap();
    assert_eq!(
        state.cursor.char_range().unwrap().as_sorted_char_range(),
        0..editor.text(editor.nested).chars().count()
    );
    editor.action("Reveal in Binder");
    assert_eq!(editor.workspace.selected, Some(editor.nested));
    assert_eq!(
        editor.workspace.tree_reveal.as_ref().unwrap().0.last(),
        Some(&editor.nested)
    );
    editor.binder();
    assert!(
        editor
            .workspace
            .project
            .get(editor.folder)
            .unwrap()
            .expanded
    );
}

#[test]
fn document_split_ds_t03_title_shortcut_keeps_selected_content_and_focus() {
    let mut editor = Editor::new();
    let source = editor.workspace.project.get_mut(editor.first).unwrap();
    source.text = "Lead First\n  Second tail".into();
    source.title = "Source".into();
    editor
        .workspace
        .project
        .get_mut(editor.folder)
        .unwrap()
        .title = "First Second".into();
    editor.workspace.project.get_mut(editor.last).unwrap().title = "SOURCE (2)".into();
    editor.draw(vec![]);
    editor.set_cursor(editor.first, 5, 19);

    let mut ordinary = editor.workspace.project.clone();
    let ordinary_id = ordinary.split_text(editor.first, 5..5, false).unwrap();
    assert_eq!(ordinary.get(ordinary_id).unwrap().title, "Source (3)");

    editor.draw(vec![key(
        Key::K,
        Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT,
    )]);
    editor.draw(vec![]);
    let group = editor.workspace.project.get(editor.group).unwrap();
    let suffix = &group.children[1];
    assert_eq!(suffix.title, "First Second");
    assert_eq!(suffix.text, "First\n  Second tail");
    assert_eq!(editor.text(editor.first), "Lead");
    let body = body_id(suffix.id, false);
    let selection = egui::TextEdit::load_state(&editor.context, body)
        .unwrap()
        .cursor
        .char_range()
        .unwrap()
        .as_sorted_char_range();
    assert_eq!(selection, 0..14);
    assert!(editor.context.memory(|memory| memory.has_focus(body)));
    assert!(editor.y(editor.first) < editor.y(suffix.id));
}

#[test]
fn document_split_ds_t04_rejects_cross_member_selection_and_supports_editor_modes() {
    let mut editor = Editor::new();
    editor.draw(vec![]);
    editor.set_cursor(editor.first, 4, editor.text(editor.first).chars().count());
    let before = editor.workspace.project.clone();
    editor.draw(vec![key(Key::K, Modifiers::COMMAND | Modifiers::ALT)]);
    assert_eq!(editor.workspace.project, before);

    let mut editor = Editor::new();
    let group = editor.workspace.project.get_mut(editor.group).unwrap();
    let nested = group.children[1].children.remove(0);
    group.children[1] = nested;
    let before = editor.workspace.project.clone();
    editor.draw(vec![]);
    let first = editor.body_position(editor.first);
    let second = editor.body_position(editor.nested);
    editor.draw(vec![Event::PointerMoved(first), pointer(first, true)]);
    editor.draw(vec![Event::PointerMoved(second)]);
    editor.draw(vec![pointer(second, false)]);
    assert!(editor.workspace.scrivenings_sessions[0].has_spanning_selection());
    for modifiers in [
        Modifiers::COMMAND | Modifiers::ALT,
        Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT,
    ] {
        editor.draw(vec![key(Key::K, modifiers)]);
        assert_eq!(editor.workspace.project, before);
    }

    for mode in ["prose", "script", "focus"] {
        let mut editor = Editor::new();
        editor.workspace.open_in_pane(Some(editor.first), false);
        match mode {
            "script" => editor
                .workspace
                .project
                .get_mut(editor.first)
                .unwrap()
                .set_script_mode(true, &Default::default()),
            "focus" => {
                editor.workspace.focus = Some(crate::FocusView {
                    previous_fullscreen: false,
                    paper_width: 700.0,
                    dim: 0.65,
                })
            }
            _ => {}
        }
        editor.draw(vec![]);
        editor.set_cursor(editor.first, 7, 12);
        editor.draw(vec![key(
            Key::K,
            Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT,
        )]);
        editor.draw(vec![]);
        let next = editor.workspace.selected.unwrap();
        assert_ne!(next, editor.first, "{mode}");
        assert_eq!(editor.text(editor.first), "Prefix", "{mode}");
        assert_eq!(editor.text(next), "ALPHA", "{mode}");
        assert!(
            editor
                .context
                .memory(|memory| memory.has_focus(body_id(next, false))),
            "{mode}"
        );
    }
}

#[test]
fn document_split_ds_t05_undo_cannot_restore_the_original_body() {
    let mut editor = Editor::new();
    editor.draw(vec![]);
    editor.set_cursor(editor.first, 0, 0);
    editor.draw(vec![Event::Text("Edited ".into())]);
    assert_eq!(editor.text(editor.first), "Edited Prefix ALPHA");
    let split_at = "Edited Prefix ".len();
    editor.set_cursor(editor.first, split_at, split_at);
    editor.draw(vec![key(Key::K, Modifiers::COMMAND | Modifiers::ALT)]);
    let suffix = editor.workspace.project.get(editor.group).unwrap().children[1].id;
    assert_eq!(editor.text(suffix), "ALPHA");
    for id in [editor.first, suffix] {
        editor.set_cursor(id, 0, 0);
        editor.draw(vec![key(Key::Z, Modifiers::COMMAND)]);
    }
    assert_eq!(editor.text(editor.first), "Edited Prefix");
    assert_eq!(editor.text(suffix), "ALPHA");
}

#[test]
fn mop_t04_paragraph_moves_stay_inside_one_scrivenings_member() {
    let mut editor = Editor::new();
    let group = editor.workspace.project.get_mut(editor.group).unwrap();
    let mut second = group.children[1].children.remove(0);
    second.text = "Fourth\nFifth\nSixth".into();
    group.children.truncate(1);
    group.children.push(second);
    group.children[0].text = "First\nSecond\nThird".into();
    let modifiers = Modifiers::CTRL
        | Modifiers::COMMAND
        | if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD
        } else {
            Modifiers::ALT
        };
    editor.draw(vec![]);
    editor.set_cursor(editor.first, 8, 8);
    editor.draw(vec![key(Key::ArrowUp, modifiers)]);
    let first = "Second\nFirst\nThird";
    let second = "Fourth\nFifth\nSixth";
    assert_eq!(editor.text(editor.first), first);
    assert_eq!(editor.text(editor.nested), second);
    for (document, offset, arrow) in [
        (editor.first, first.len(), Key::ArrowDown),
        (editor.nested, 0, Key::ArrowUp),
    ] {
        editor.set_cursor(document, offset, offset);
        editor.draw(vec![key(arrow, modifiers)]);
        assert_eq!(editor.text(editor.first), first);
        assert_eq!(editor.text(editor.nested), second);
    }
    editor.set_cursor(editor.first, first.len(), first.len());
    editor.draw(vec![]);
    editor.draw(vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
    assert!(editor.workspace.scrivenings_sessions[0].has_spanning_selection());
    editor.draw(vec![key(Key::ArrowDown, modifiers)]);
    assert_eq!(editor.text(editor.first), first);
    assert_eq!(editor.text(editor.nested), second);
    assert_eq!(
        editor
            .workspace
            .project
            .get(editor.group)
            .unwrap()
            .children
            .len(),
        2
    );
}

fn history_step(editor: &mut Editor, redo: bool) {
    let modifiers = if redo {
        Modifiers::COMMAND | Modifiers::SHIFT
    } else {
        Modifiers::COMMAND
    };
    editor.draw(vec![key(Key::Z, modifiers)]);
}

fn history_focus(editor: &Editor, item: Uuid, cursor: usize) {
    let body = body_id(item, false);
    assert!(editor.context.memory(|memory| memory.has_focus(body)));
    assert_eq!(
        body_cursor(editor, body).as_sorted_char_range(),
        cursor..cursor
    );
    assert_eq!(editor.workspace.scrivenings_sessions[0].current, Some(item));
}

fn body_cursor(editor: &Editor, body: Id) -> egui::text::CCursorRange {
    egui::TextEdit::load_state(&editor.context, body)
        .unwrap()
        .cursor
        .char_range()
        .unwrap()
}

#[test]
fn soh_t01_shared_history_replays_in_order_and_groups_typing_bursts() {
    for chunks in [&["1"][..], &["1", "2"][..]] {
        let mut editor = Editor::new();
        editor.draw(vec![]);
        let first_end = editor.text(editor.first).len();
        let second_end = editor.text(editor.nested).len();
        editor.set_cursor(editor.first, first_end, first_end);
        for chunk in chunks {
            editor.draw(vec![Event::Text(chunk.to_string())]);
        }
        let first = editor.text(editor.first).to_owned();
        editor.set_cursor(editor.nested, second_end, second_end);
        for chunk in chunks {
            editor.draw(vec![Event::Text(chunk.to_string())]);
        }
        let second = editor.text(editor.nested).to_owned();
        editor.set_cursor(editor.first, 0, 0);
        history_step(&mut editor, false);
        assert_eq!(editor.text(editor.nested), "OMEGA suffix");
        assert_eq!(editor.text(editor.first), first);
        history_focus(&editor, editor.nested, second_end);
        history_step(&mut editor, false);
        assert_eq!(editor.text(editor.first), "Prefix ALPHA");
        history_focus(&editor, editor.first, first_end);
        history_step(&mut editor, true);
        assert_eq!(editor.text(editor.first), first);
        history_focus(&editor, editor.first, first.len());
        history_step(&mut editor, true);
        assert_eq!(editor.text(editor.nested), second);
        history_focus(&editor, editor.nested, second.len());
    }
}

#[test]
fn soh_t02_cut_and_paste_into_another_body_are_independent() {
    let mut editor = Editor::new();
    editor.show_toolbar = true;
    editor.draw(vec![]);
    editor.set_cursor(editor.first, 7, 12);
    let cut = editor.draw(vec![Event::Cut]);
    assert!(cut.platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text) if text == "ALPHA")
    }));
    editor.set_cursor(editor.nested, 0, 0);
    editor.draw(vec![Event::Paste("ALPHA".into())]);
    assert_eq!(editor.text(editor.first), "Prefix ");
    assert_eq!(editor.text(editor.nested), "ALPHAOMEGA suffix");
    assert_eq!(
        editor
            .workspace
            .scrivenings_history_target(0, false)
            .unwrap()
            .1,
        Some("Paste")
    );
    editor.set_cursor(editor.first, 0, 0);
    let frame = editor.draw(vec![]);
    editor.click_text("Edit", &frame);
    let menu = editor.draw(vec![]);
    editor.click_text("Undo Paste", &menu);
    history_focus(&editor, editor.nested, 0);
    assert_eq!(editor.text(editor.nested), "OMEGA suffix");
    assert_eq!(editor.text(editor.first), "Prefix ");
    assert_eq!(
        editor
            .workspace
            .scrivenings_history_target(0, false)
            .unwrap()
            .1,
        Some("Cut")
    );
    history_step(&mut editor, false);
    assert_eq!(editor.text(editor.first), "Prefix ALPHA");
    assert_eq!(
        body_cursor(&editor, body_id(editor.first, false)).as_sorted_char_range(),
        7..12
    );
    history_step(&mut editor, true);
    assert_eq!(editor.text(editor.first), "Prefix ");
    history_step(&mut editor, true);
    assert_eq!(editor.text(editor.nested), "ALPHAOMEGA suffix");
}

#[test]
fn soh_t03_new_edit_discards_the_cross_member_redo_branch() {
    let mut editor = Editor::new();
    editor.draw(vec![]);
    editor.set_cursor(editor.first, 0, 0);
    editor.draw(vec![Event::Text("1".into())]);
    editor.set_cursor(editor.nested, 0, 0);
    editor.draw(vec![Event::Text("2".into())]);
    history_step(&mut editor, false);
    assert!(
        editor
            .workspace
            .scrivenings_history_target(0, true)
            .is_some()
    );
    editor.set_cursor(editor.last, 0, 0);
    editor.draw(vec![Event::Text("3".into())]);
    assert!(
        editor
            .workspace
            .scrivenings_history_target(0, true)
            .is_none()
    );
    history_step(&mut editor, true);
    assert_eq!(editor.text(editor.first), "1Prefix ALPHA");
    assert_eq!(editor.text(editor.nested), "OMEGA suffix");
    assert_eq!(editor.text(editor.last), "3");
}

#[test]
fn soh_t04_only_changed_members_lose_standalone_undo_and_redo() {
    let mut editor = Editor::new();
    for document in [editor.first, editor.nested] {
        editor.workspace.open_in_pane(Some(document), false);
        editor.draw(vec![]);
        editor.set_cursor(document, 0, 0);
        editor.draw(vec![Event::Paste("first ".into())]);
        editor.draw(vec![Event::Paste("second ".into())]);
        history_step(&mut editor, false);
        let item = editor.workspace.project.get(document).unwrap();
        assert!(editor.workspace.shared_text_history.can_replay(item, true));
        assert!(editor.workspace.shared_text_history.can_replay(item, false));
    }

    editor.workspace.open_in_pane(Some(editor.group), false);
    editor.draw(vec![]);
    editor.set_cursor(editor.first, 0, 0);
    editor.draw(vec![Event::Text("Group ".into())]);
    editor.workspace.open_in_pane(Some(editor.first), false);
    editor.draw(vec![]);
    editor.set_cursor(editor.first, 0, 0);
    history_step(&mut editor, false);
    history_step(&mut editor, true);
    assert_eq!(editor.text(editor.first), "Group first Prefix ALPHA");

    editor.workspace.open_in_pane(Some(editor.nested), false);
    editor.draw(vec![]);
    editor.set_cursor(editor.nested, 0, 0);
    history_step(&mut editor, true);
    assert_eq!(editor.text(editor.nested), "first second OMEGA suffix");
    history_step(&mut editor, false);
    history_step(&mut editor, false);
    assert_eq!(editor.text(editor.nested), "OMEGA suffix");
}

#[test]
fn soh_t05_return_and_tab_from_title_enter_the_empty_body() {
    for enter in [Key::Enter, Key::Tab] {
        let mut editor = Editor::new();
        editor.workspace.preferences.scrivenings.show_titles = true;
        editor
            .workspace
            .project
            .get_mut(editor.folder)
            .unwrap()
            .text
            .clear();
        editor.draw(vec![]);
        let title = title_id(editor.folder, false);
        editor
            .context
            .memory_mut(|memory| memory.request_focus(title));
        editor.draw(vec![key(enter, Modifiers::NONE)]);
        history_focus(&editor, editor.folder, 0);
        assert_eq!(editor.text(editor.folder), "");
        editor.draw(vec![Event::Text("E".into())]);
        assert_eq!(editor.text(editor.folder), "E");
        assert_eq!(
            editor.workspace.project.get(editor.folder).unwrap().title,
            "Nested Folder"
        );
        history_step(&mut editor, false);
        assert_eq!(editor.text(editor.folder), "");
        history_focus(&editor, editor.folder, 0);
        history_step(&mut editor, true);
        assert_eq!(editor.text(editor.folder), "E");
        history_focus(&editor, editor.folder, 1);
    }
}

#[test]
fn soh_t06_detaching_reloading_and_changing_presentation_clear_history() {
    for invalidation in 0..5 {
        let mut editor = Editor::new();
        editor.workspace.set_page_choice(
            false,
            scribbler::preferences::PageViewChoice {
                enabled: true,
                facing: false,
            },
        );
        editor.draw(vec![]);
        editor.set_cursor(editor.first, 0, 0);
        editor.draw(vec![Event::Text("X".into())]);
        assert!(
            editor
                .workspace
                .scrivenings_history_target(0, false)
                .is_some()
        );
        match invalidation {
            0 => {
                editor.workspace.open_in_pane(Some(editor.first), false);
                editor.draw(vec![]);
                editor.workspace.open_in_pane(Some(editor.group), false);
            }
            1 => {
                editor.workspace.continuous[0] = false;
                editor.draw(vec![]);
                editor.workspace.continuous[0] = true;
            }
            2 => editor.workspace.preferences.scrivenings.show_titles = true,
            3 => editor.workspace.preferences.scrivenings.prose_divider = Divider::Bookish,
            4 => editor.workspace.preferences.scrivenings.page_break_text = true,
            _ => unreachable!(),
        }
        editor.draw(vec![]);
        editor.set_cursor(editor.first, 0, 0);
        assert!(
            editor
                .workspace
                .scrivenings_history_target(0, false)
                .is_none()
        );
        history_step(&mut editor, false);
        assert_eq!(editor.text(editor.first), "XPrefix ALPHA");
    }
}

#[test]
fn soh_t07_spanning_and_endpoint_edits_preserve_document_boundaries() {
    for blocked in [
        Event::Cut,
        key(Key::Delete, Modifiers::NONE),
        Event::Text("overwrite".into()),
    ] {
        let mut editor = Editor::new();
        editor.draw(vec![]);
        let start = editor.text(editor.first).len();
        editor.set_cursor(editor.first, start - 3, start);
        editor.draw(vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
        assert!(editor.workspace.scrivenings_sessions[0].has_spanning_selection());
        let output = editor.draw(vec![blocked]);
        assert!(
            output
                .platform_output
                .commands
                .iter()
                .all(|command| { !matches!(command, egui::OutputCommand::CopyText(_)) })
        );
        assert!(
            editor
                .workspace
                .scrivenings_history_target(0, false)
                .is_none()
        );
        editor.click(editor.body_position(editor.first));
        editor.set_cursor(editor.first, start, start);
        editor.draw(vec![key(Key::Delete, Modifiers::NONE)]);
        editor.set_cursor(editor.folder, 0, 0);
        editor.draw(vec![key(Key::Backspace, Modifiers::NONE)]);
        assert_eq!(editor.text(editor.first), "Prefix ALPHA");
        assert_eq!(editor.text(editor.folder), "Folder body");
        assert!(
            editor
                .workspace
                .scrivenings_history_target(0, false)
                .is_none()
        );
    }
}

#[test]
fn soh_t08_empty_body_targeting_and_structural_refresh_have_local_effects() {
    for show_titles in [false, true] {
        for adjacent in [false, true] {
            let mut editor = Editor::new();
            editor.workspace.preferences.scrivenings.show_titles = show_titles;
            editor
                .workspace
                .project
                .get_mut(editor.folder)
                .unwrap()
                .text
                .clear();
            if adjacent {
                editor
                    .workspace
                    .project
                    .get_mut(editor.nested)
                    .unwrap()
                    .text
                    .clear();
            }
            editor.draw(vec![]);
            editor.click(editor.body_position(editor.folder));
            history_focus(&editor, editor.folder, 0);
            editor.draw(vec![Event::Text("B".into())]);
            assert_eq!(editor.text(editor.folder), "B");
            history_step(&mut editor, false);
            let end = editor.text(editor.first).len();
            editor.set_cursor(editor.first, end, end);
            editor.draw(vec![key(Key::ArrowRight, Modifiers::NONE)]);
            history_focus(&editor, editor.folder, 0);
            editor.draw(vec![key(Key::ArrowRight, Modifiers::NONE)]);
            history_focus(&editor, editor.nested, 0);
            editor.draw(vec![Event::Text("C".into())]);
            assert_eq!(editor.text(editor.folder), "");
            assert!(editor.text(editor.nested).starts_with("C"));
            assert!(
                editor
                    .workspace
                    .scrivenings_history_target(0, false)
                    .is_some()
            );
            let group = editor.workspace.project.get_mut(editor.group).unwrap();
            if adjacent {
                group.children.swap(0, 1);
            } else {
                group.children.remove(0);
            }
            editor.draw(vec![]);
            assert!(
                editor
                    .workspace
                    .scrivenings_history_target(0, false)
                    .is_none()
            );
            history_step(&mut editor, false);
            assert!(editor.text(editor.nested).starts_with("C"));
        }
    }
}
