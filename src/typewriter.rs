use eframe::egui::{self, Id, Key, Modifiers, Rect, Ui, text::CCursor, text_edit::TextEditOutput};
use scribbler::preferences::{ScrollLine, TypewriterPreferences};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Editor {
    Pane(bool),
    Composition,
    Copyholder(usize),
}

pub(super) fn preferences(ui: &mut Ui, preferences: &mut TypewriterPreferences) -> bool {
    let previous = *preferences;
    let label = ScrollLine::CHOICES
        .iter()
        .find(|(value, _)| *value == preferences.scroll_line)
        .map(|(_, label)| *label)
        .unwrap_or_default();
    egui::ComboBox::from_label("Typewriter scroll line")
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (value, label) in ScrollLine::CHOICES {
                ui.selectable_value(&mut preferences.scroll_line, value, label);
            }
        });
    ui.checkbox(&mut preferences.fixed, "Use fixed scroll line");
    previous != *preferences
}

pub(super) fn commands(ui: &mut Ui, body: Id, available: bool, enabled: &mut bool) {
    if ui
        .add_enabled(
            available,
            egui::Checkbox::new(enabled, "Typewriter Scrolling"),
        )
        .on_hover_text("Control–Command–T")
        .changed()
    {
        reset(ui, body);
        ui.memory_mut(|memory| memory.request_focus(body));
        ui.close();
    }
    if ui
        .add_enabled(
            available && *enabled,
            egui::Button::new("Jump to Selection"),
        )
        .on_hover_text("Command–J")
        .clicked()
    {
        ui.data_mut(|data| data.insert_temp(body.with("typewriter jump"), true));
        ui.memory_mut(|memory| memory.request_focus(body));
        ui.close();
    }
}

pub(super) fn shortcut(ui: &Ui, id: Id, available: bool, enabled: &mut bool) {
    if !available || !ui.is_enabled() || !ui.memory(|memory| memory.has_focus(id)) {
        return;
    }
    if ui.input_mut(|input| input.consume_key(Modifiers::CTRL | Modifiers::COMMAND, Key::T)) {
        *enabled = !*enabled;
        reset(ui, id);
    }
}

fn reset(ui: &Ui, id: Id) {
    ui.data_mut(|data| data.remove::<Target>(id.with("typewriter target")));
}

#[derive(Clone, Copy, Default)]
pub(super) struct Scroll(Option<TypewriterPreferences>);

impl Scroll {
    pub(super) fn new(enabled: bool, preferences: TypewriterPreferences) -> Self {
        Self(enabled.then_some(preferences))
    }

    pub(super) fn before(self, ui: &Ui, id: Id) -> Input {
        if self.0.is_none() {
            reset(ui, id);
            return Input::default();
        }
        let jump = ui
            .data_mut(|data| data.remove_temp::<bool>(id.with("typewriter jump")))
            .unwrap_or(false)
            || (ui.is_enabled()
                && ui.memory(|memory| memory.has_focus(id))
                && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::J)));
        let previous = egui::text_edit::TextEditState::load(ui.ctx(), id)
            .and_then(|state| state.cursor.char_range())
            .map(|range| range.primary);
        Input { previous, jump }
    }

    pub(super) fn after(
        self,
        ui: &Ui,
        viewport: Option<Viewport>,
        input: Input,
        output: &TextEditOutput,
    ) {
        let Some(Viewport {
            rect: viewport,
            offset,
            pending,
        }) = viewport
        else {
            return;
        };
        let Some(preferences) = self.0 else { return };
        if !ui.is_enabled() || !output.response.has_focus() || viewport.height() <= 0.0 {
            return;
        }
        let Some(cursor) = output.state.cursor.char_range() else {
            return;
        };
        let caret = output
            .galley
            .pos_from_cursor(cursor.primary)
            .translate(output.galley_pos.to_vec2());
        let active_y = caret.center().y;
        let edited = output.response.changed();
        let pointer_relocation = output.response.clicked() || output.response.dragged();
        let multi_line_relocation = !edited
            && ui.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: Key::ArrowUp
                                | Key::ArrowDown
                                | Key::ArrowLeft
                                | Key::ArrowRight
                                | Key::Home
                                | Key::End
                                | Key::PageUp
                                | Key::PageDown,
                            pressed: true,
                            ..
                        }
                    )
                })
            })
            && input.previous.is_some_and(|previous| {
                let previous_row = output.galley.layout_from_cursor(previous).row;
                let active_row = output.galley.layout_from_cursor(cursor.primary).row;
                previous_row.abs_diff(active_row) > 1
            });

        let id = output.response.id.with("typewriter target");
        let mut target = ui
            .data(|data| data.get_temp::<Target>(id))
            .filter(|target| target.preferences == preferences)
            .unwrap_or(Target {
                preferences,
                fraction: preferences.scroll_line.fraction(),
                following: false,
            });
        if input.jump {
            target.fraction = preferences.scroll_line.fraction();
            target.following = true;
        } else if pointer_relocation || multi_line_relocation {
            target.following = preferences.fixed;
            if !preferences.fixed {
                target.fraction = ((active_y - viewport.top()) / viewport.height()).clamp(0.0, 1.0);
            }
        }

        let target_y = viewport.top() + target.fraction * viewport.height();
        if input.jump
            || ((pointer_relocation || multi_line_relocation) && preferences.fixed)
            || (edited && (target.following || active_y >= target_y))
        {
            target.following = true;
            // The text layout determines the offset for the next scroll-area pass.
            let desired = (offset + active_y - target_y).max(0.0);
            ui.data_mut(|data| data.insert_temp(pending, desired));
            ui.ctx().request_repaint();
        }
        ui.data_mut(|data| data.insert_temp(id, target));
    }
}

#[derive(Default)]
pub(super) struct Input {
    previous: Option<CCursor>,
    jump: bool,
}

#[derive(Clone, Copy)]
struct Target {
    preferences: TypewriterPreferences,
    fraction: f32,
    following: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Viewport {
    rect: Rect,
    offset: f32,
    pending: Id,
}

pub(super) fn show<R>(
    ui: &mut Ui,
    salt: impl std::hash::Hash + Copy,
    draw: impl FnOnce(&mut Ui, Viewport) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    let pending = ui.make_persistent_id(("typewriter pending offset", salt));
    let mut scroll = egui::ScrollArea::vertical().id_salt(salt);
    if let Some(offset) = ui.data_mut(|data| data.remove_temp::<f32>(pending)) {
        scroll = scroll.vertical_scroll_offset(offset);
    }
    scroll.show_viewport(ui, |ui, viewport| {
        let rect = viewport
            .translate(ui.max_rect().min.to_vec2())
            .intersect(ui.clip_rect());
        draw(
            ui,
            Viewport {
                rect,
                offset: viewport.min.y,
                pending,
            },
        )
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use egui::{Context, Event, PointerButton, RawInput, TextEdit, pos2, vec2};
    use scribbler::preferences::EditorTypewriterSettings;

    struct Editors {
        context: Context,
        settings: EditorTypewriterSettings,
        preferences: TypewriterPreferences,
        text: [String; 2],
        size: egui::Vec2,
    }

    impl Editors {
        fn new() -> Self {
            Self {
                context: Context::default(),
                settings: EditorTypewriterSettings {
                    panes: [true, false],
                    ..Default::default()
                },
                preferences: TypewriterPreferences::default(),
                text: std::array::from_fn(|_| {
                    "Long enough to select and wrap when narrow\n".repeat(90)
                }),
                size: vec2(900.0, 440.0),
            }
        }

        fn frame(&mut self, events: Vec<Event>) -> [Measurement; 2] {
            let mut measurements = [Measurement::default(); 2];
            let width = self.size.x;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), self.size)),
                events,
                ..Default::default()
            };
            let _ = self.context.run_ui(input, |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        for (index, measurement) in measurements.iter_mut().enumerate() {
                            let id = Id::new(("typewriter test editor", index));
                            ui.allocate_ui_with_layout(
                                vec2(width / 2.0 - 24.0, ui.available_height()),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_max_width(width / 2.0 - 24.0);
                                    shortcut(ui, id, true, &mut self.settings.panes[index]);
                                    let scroll =
                                        Scroll::new(self.settings.panes[index], self.preferences);
                                    let output = show(ui, id, |ui, viewport| {
                                        let input = scroll.before(ui, id);
                                        let output = TextEdit::multiline(&mut self.text[index])
                                            .id(id)
                                            .desired_width(f32::INFINITY)
                                            .show(ui);
                                        scroll.after(ui, Some(viewport), input, &output);
                                        measurement.viewport = viewport.rect;
                                        measurement.rows = output.galley.rows.len();
                                        if let Some(cursor) = output.cursor_range {
                                            measurement.caret = output.galley_pos
                                                + output
                                                    .galley
                                                    .pos_from_cursor(cursor.primary)
                                                    .center()
                                                    .to_vec2();
                                        }
                                    });
                                    measurement.offset = output.state.offset.y;
                                },
                            );
                        }
                    });
                });
            });
            measurements
        }

        fn click(&mut self, pos: egui::Pos2) {
            for pressed in [true, false] {
                self.frame(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ]);
            }
        }

        fn focus_start(&mut self) -> Measurement {
            let [initial, _] = self.frame(vec![]);
            self.click(initial.viewport.left_top() + vec2(5.0, 7.0));
            self.frame(vec![])[0]
        }
    }

    #[derive(Clone, Copy)]
    struct Measurement {
        viewport: Rect,
        caret: egui::Pos2,
        offset: f32,
        rows: usize,
    }

    impl Default for Measurement {
        fn default() -> Self {
            Self {
                viewport: Rect::NOTHING,
                caret: egui::Pos2::ZERO,
                offset: 0.0,
                rows: 0,
            }
        }
    }

    impl Measurement {
        fn fraction(self) -> f32 {
            (self.caret.y - self.viewport.top()) / self.viewport.height()
        }

        fn assert_fraction(self, fraction: f32) {
            assert!(
                (self.fraction() - fraction).abs() < 0.015,
                "caret fraction {}, expected {fraction}, offset {}, caret {:?}, viewport {:?}",
                self.fraction(),
                self.offset,
                self.caret,
                self.viewport,
            );
        }
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    pub(crate) fn toggle() -> Event {
        let modifiers = if cfg!(target_os = "macos") {
            Modifiers::CTRL | Modifiers::COMMAND | Modifiers::MAC_CMD
        } else {
            Modifiers::CTRL | Modifiers::COMMAND
        };
        key(Key::T, modifiers)
    }

    #[test]
    fn typewriter_scrolling_a01_all_positions_and_split_isolation() {
        for (position, _) in ScrollLine::CHOICES {
            let mut editors = Editors::new();
            editors.settings.panes[0] = false;
            editors.preferences.scroll_line = position;
            let first = editors.focus_start();
            let second_text = editors.text[1].clone();
            editors.frame(vec![toggle()]);
            assert_eq!(editors.settings.panes, [true, false]);
            let first_step = editors.frame(vec![key(Key::Enter, Modifiers::NONE)])[0];
            assert_eq!(first_step.offset, 0.0);
            assert!(first_step.caret.y > first.caret.y);
            for _ in 0..35 {
                editors.frame(vec![key(Key::Enter, Modifiers::NONE)]);
            }
            let [first, second] = editors.frame(vec![]);
            first.assert_fraction(position.fraction());
            assert!(first.offset > 0.0);
            assert_eq!(second.offset, 0.0);
            assert_eq!(editors.text[1], second_text);
            editors.frame(vec![key(Key::Enter, Modifiers::NONE)]);
            let continued = editors.frame(vec![])[0];
            continued.assert_fraction(position.fraction());
            assert!(continued.offset > first.offset);
        }
    }

    #[test]
    fn typewriter_scrolling_a02_adaptive_fixed_and_jump() {
        let mut editors = Editors::new();
        editors.settings.panes[0] = false;
        editors.focus_start();
        editors.frame(vec![toggle()]);
        for _ in 0..35 {
            editors.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        }
        let base = editors.frame(vec![])[0];
        base.assert_fraction(0.5);
        editors.click(base.viewport.left_top() + vec2(7.0, 110.0));
        let clicked = editors.frame(vec![])[0];
        assert!(clicked.fraction() < 0.4);
        editors.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        editors.frame(vec![])[0].assert_fraction(clicked.fraction());

        let moved = editors.frame(vec![key(Key::ArrowDown, Modifiers::NONE); 3])[0];
        assert!(moved.fraction() > clicked.fraction() + 0.06);
        editors.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        editors.frame(vec![])[0].assert_fraction(moved.fraction());

        let before_single = editors.frame(vec![])[0];
        let text_before_single = editors.text.clone();
        let single = editors.frame(vec![key(Key::ArrowDown, Modifiers::NONE)])[0];
        assert!((single.caret.y - before_single.caret.y - 15.0).abs() < 1.0);
        assert_eq!(single.offset, before_single.offset);
        assert_eq!(editors.text, text_before_single);
        editors.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        editors.frame(vec![])[0].assert_fraction(moved.fraction());

        let text = editors.text.clone();
        editors.frame(vec![key(Key::J, Modifiers::COMMAND)]);
        editors.frame(vec![])[0].assert_fraction(0.5);
        editors.preferences.fixed = true;
        editors.click(base.viewport.left_top() + vec2(7.0, 110.0));
        editors.frame(vec![])[0].assert_fraction(0.5);
        editors.frame(vec![key(Key::ArrowDown, Modifiers::NONE); 3]);
        editors.frame(vec![])[0].assert_fraction(0.5);
        assert_eq!(editors.text, text);
    }
    pub(crate) fn workspace_frame(
        context: &Context,
        events: Vec<Event>,
        mut draw: impl FnMut(&mut Ui),
    ) {
        let _ = context.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1100.0, 850.0))),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| draw(ui));
            },
        );
    }

    #[test]
    fn typewriter_scrolling_a03_page_view_reopen_resize_zoom_and_wrap() {
        let mut workspace = crate::Workspace::blank();
        let id = workspace.selected.unwrap();
        let body = Id::new(("body", id, false));
        let context = Context::default();
        let mut frame = |events| {
            workspace_frame(&context, events, |ui| {
                ui.memory_mut(|memory| memory.request_focus(body));
                workspace.edit_text_item(ui, id, false);
            });
        };
        frame(vec![]);
        frame(vec![toggle()]);
        assert_eq!(workspace.project.editor_typewriter.panes, [true, false]);

        let mut pages = workspace.page_choice(false);
        pages.enabled = true;
        workspace.set_page_choice(false, pages);
        workspace_frame(&context, vec![toggle()], |ui| {
            workspace.edit_text_item(ui, id, false);
        });
        assert!(workspace.project.editor_typewriter.panes[0]);

        pages.enabled = false;
        workspace.set_page_choice(false, pages);
        workspace_frame(&context, vec![toggle()], |ui| {
            workspace.edit_text_item(ui, id, false);
        });
        assert!(!workspace.project.editor_typewriter.panes[0]);
        workspace_frame(&context, vec![toggle()], |ui| {
            workspace.edit_text_item(ui, id, false);
        });
        assert!(workspace.project.editor_typewriter.panes[0]);

        let path =
            std::env::temp_dir().join(format!("typewriter-{}.scbr", uuid::Uuid::new_v4()));
        workspace.project.write(&path).unwrap();
        let reopened = scribbler::project::Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(reopened.editor_typewriter.panes, [true, false]);

        let mut editors = Editors::new();
        editors.settings.panes[0] = false;
        editors.focus_start();
        editors.frame(vec![toggle()]);
        for _ in 0..35 {
            editors.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        }
        let before = editors.frame(vec![])[0];
        before.assert_fraction(0.5);
        editors.size = vec2(480.0, 610.0);
        editors.context.set_zoom_factor(1.25);
        editors.frame(vec![]);
        editors.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        let after = editors.frame(vec![])[0];
        assert!(after.rows > before.rows);
        assert!(after.viewport.height() > before.viewport.height());
        after.assert_fraction(0.5);
    }

    #[test]
    fn typewriter_scrolling_a03_edit_command_targets_focused_pane_and_respects_page_view() {
        let mut workspace = crate::Workspace::blank();
        let id = workspace.selected.unwrap();
        let body = Id::new(("body", id, true));
        let context = Context::default();
        workspace.secondary = Some(id);
        let draw = |workspace: &mut crate::Workspace, events| {
            let output = context.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1800.0, 740.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::Panel::top("toolbar").show_inside(ui, |ui| workspace.toolbar(ui));
                    egui::CentralPanel::default().show_inside(ui, |ui| {
                        workspace.edit_text_item(ui, id, true);
                    });
                },
            );
            let label = |label| {
                output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
            };
            (label("Edit").unwrap(), label("Typewriter Scrolling"))
        };
        let input = |pos, pressed| {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]
        };
        let _ = draw(&mut workspace, vec![]);
        context.memory_mut(|memory| memory.request_focus(body));
        let (edit, _) = draw(&mut workspace, vec![]);
        draw(&mut workspace, input(edit, true));
        draw(&mut workspace, input(edit, false));
        let (_, command) = draw(&mut workspace, vec![]);
        let command = command.unwrap();
        draw(&mut workspace, input(command, true));
        draw(&mut workspace, input(command, false));
        assert_eq!(workspace.project.editor_typewriter.panes, [false, true]);

        let mut pages = workspace.page_choice(true);
        pages.enabled = true;
        workspace.set_page_choice(true, pages);
        let (edit, _) = draw(&mut workspace, vec![]);
        draw(&mut workspace, input(edit, true));
        draw(&mut workspace, input(edit, false));
        let (_, command) = draw(&mut workspace, vec![]);
        let command = command.unwrap();
        draw(&mut workspace, input(command, true));
        draw(&mut workspace, input(command, false));
        assert_eq!(workspace.project.editor_typewriter.panes, [false, true]);
    }

    #[test]
    fn typewriter_scrolling_a04_composition_toggle_persists_without_changing_main() {
        let mut workspace = crate::Workspace::blank();
        let context = Context::default();
        let id = workspace.selected.unwrap();
        let body = Id::new(("body", id, false));
        assert!(workspace.project.editor_typewriter.composition);
        assert_eq!(workspace.project.editor_typewriter.panes, [false, false]);
        workspace.focus = Some(crate::FocusView {
            previous_fullscreen: false,
            paper_width: 700.0,
            dim: 0.65,
        });
        workspace_frame(&context, vec![], |ui| {
            ui.memory_mut(|memory| memory.request_focus(body));
            workspace.edit_text_item(ui, id, false);
        });
        workspace_frame(&context, vec![toggle()], |ui| {
            workspace.edit_text_item(ui, id, false);
        });
        assert!(!workspace.project.editor_typewriter.composition);
        assert_eq!(workspace.project.editor_typewriter.panes, [false, false]);
        let encoded = serde_json::to_string(&workspace.project).unwrap();
        let reopened: scribbler::project::Project = serde_json::from_str(&encoded).unwrap();
        assert!(!reopened.editor_typewriter.composition);
        assert_eq!(reopened.editor_typewriter.panes, [false, false]);
    }
}
