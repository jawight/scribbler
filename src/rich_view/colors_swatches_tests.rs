use super::*;
use crate::{Workspace, scrivenings};
use egui::{
    Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape,
    text::{CCursor, CCursorRange},
};
use scribbler::{preferences::Preferences, project::Project};

struct Editor {
    workspace: Workspace,
    context: egui::Context,
    document: Uuid,
    body: Id,
}

impl Editor {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        let document = workspace.selected.unwrap();
        workspace.project.get_mut(document).unwrap().text = "alpha beta gamma".into();
        let context = egui::Context::default();
        context.enable_accesskit();
        context.global_style_mut(|style| style.animation_time = 0.0);
        Self {
            workspace,
            context,
            document,
            body: scrivenings::body_id(document, false),
        }
    }

    fn draw(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        self.context.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1100.0, 700.0))),
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                self.workspace.find.begin_window(ui.ctx());
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    self.workspace.editor(ui, false);
                });
                self.workspace.find.end_window(ui.ctx());
            },
        )
    }

    fn select(&mut self, start: usize, end: usize) {
        let mut state = TextEdit::load_state(&self.context, self.body).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(start),
            CCursor::new(end),
        )));
        state.store(&self.context, self.body);
        self.context
            .memory_mut(|memory| memory.request_focus(self.body));
        self.draw(vec![]);
    }

    fn click(&mut self, label: &str) {
        fn location(shape: &Shape, label: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.visual_bounding_rect().center())
                }
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| location(shape, label)),
                _ => None,
            }
        }
        let output = self.draw(vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| location(&shape.shape, label))
            .or_else(|| crate::toolbar_icons::control_position(&output, label))
            .unwrap_or_else(|| panic!("missing {label}"));
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.draw(vec![Event::PointerMoved(pos), button(true)]);
        self.draw(vec![button(false)]);
    }

    fn color(&mut self, menu: &str, command: &str) {
        self.click(menu);
        self.click(command);
    }

    fn history(&mut self, redo: bool) {
        let modifiers = if redo {
            Modifiers::COMMAND | Modifiers::SHIFT
        } else {
            Modifiers::COMMAND
        };
        self.draw(vec![Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
    }

    fn format(&self, at: usize) -> CharacterFormat {
        self.workspace
            .project
            .get(self.document)
            .unwrap()
            .rich_text
            .as_ref()
            .map_or_else(CharacterFormat::default, |rich| rich.format_at(at))
    }

    #[track_caller]
    fn check(&self, at: usize, foreground: Option<TextColor>, highlight: Option<TextColor>) {
        let format = self.format(at);
        assert_eq!(
            (format.foreground, format.highlight),
            (foreground, highlight)
        );
    }
}

#[test]
fn colors_swatches_a01_editor_menu_independence_reuse_persistence_and_keyboard_history() {
    let mut editor = Editor::new();
    let ink = TextColor::rgb(37, 63, 102);
    let marker = TextColor::rgb(231, 124, 194);
    editor
        .workspace
        .preferences
        .text_palette
        .set_swatch("Audit Ink", ink);
    editor
        .workspace
        .preferences
        .text_palette
        .set_swatch("Audit Marker", marker);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let project_path = dir.join("test.scribbler");
    let preferences_path = dir.join("preferences.json");
    editor.workspace.preferences_path = Some(preferences_path.clone());
    editor.draw(vec![]);
    editor.select(0, 5);
    editor.color("Text Color", "Audit Ink");
    editor.check(2, Some(ink), None);
    editor.color("Highlight", "Audit Marker");
    editor.check(2, Some(ink), Some(marker));
    editor.color("Highlight", "Clear Color");
    editor.check(2, Some(ink), None);

    let item = editor.workspace.project.get(editor.document).unwrap();
    assert!(
        editor.workspace.shared_text_history.can_replay(item, false),
        "palette change did not create an Undo entry"
    );
    assert!(
        editor
            .context
            .memory(|memory| memory.has_focus(editor.body)),
        "palette selection did not restore editor focus"
    );
    editor.history(false);
    editor.check(2, Some(ink), Some(marker));
    editor.history(true);
    editor.check(2, Some(ink), None);

    editor.select(6, 10);
    editor.color("Text Color", "Apply Last Color");
    editor.color("Highlight", "Apply Last Color");
    editor.check(7, Some(ink), Some(marker));
    editor.color("Text Color", "Clear Color");
    editor.check(7, None, Some(marker));
    editor.check(11, None, None);

    editor.workspace.project.write(&project_path).unwrap();
    let project = Project::read(project_path).unwrap();
    let preferences = Preferences::read(&preferences_path).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    editor.workspace.project = project;
    editor.workspace.preferences = preferences;
    editor.workspace.preferences_path = None;
    editor.check(2, Some(ink), None);
    editor.check(7, None, Some(marker));
    assert_eq!(
        editor.workspace.preferences.text_palette.foreground,
        Some(ink)
    );
    assert_eq!(
        editor.workspace.preferences.text_palette.highlight,
        Some(marker)
    );
    editor.select(11, 16);
    editor.color("Text Color", "Audit Ink");
    editor.color("Highlight", "Audit Marker");
    editor.check(12, Some(ink), Some(marker));
}
