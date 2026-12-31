use eframe::egui::{self, Id, Key, Ui};

const PRESETS: [f32; 12] = [
    50.0, 75.0, 90.0, 100.0, 110.0, 125.0, 150.0, 175.0, 200.0, 250.0, 300.0, 400.0,
];
const MIN: f32 = 10.0;
const MAX: f32 = 800.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Mode {
    #[default]
    Scale,
    Width,
    Page,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    In,
    Out,
    Width,
    Page,
}

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub id: Id,
    zoom_in: bool,
    zoom_out: bool,
    fit: bool,
    frame: u64,
}

fn workspace_key(ui: &Ui) -> Id {
    Id::new((ui.ctx().viewport_id(), "zoom workspace"))
}

pub(super) fn workspace(ui: &Ui, project: uuid::Uuid, default: u16) {
    let key = workspace_key(ui);
    ui.data_mut(|data| data.insert_temp(key, (project, default)));
}

pub(super) fn default_text(ui: &Ui) -> f32 {
    let key = workspace_key(ui);
    ui.data(|data| data.get_temp::<(uuid::Uuid, u16)>(key))
        .map_or(100.0, |(_, percent)| f32::from(percent))
}

pub(super) fn pane(ui: &Ui, secondary: bool, composition: bool) -> Id {
    let key = workspace_key(ui);
    key.with((
        ui.data(|data| {
            data.get_temp::<(uuid::Uuid, u16)>(key)
                .map(|(project, _)| project)
        }),
        secondary && !composition,
        composition,
    ))
}

pub(super) fn copyholder(ui: &Ui, index: usize) -> Id {
    pane(ui, false, false).with(("copyholder", index))
}

pub(super) fn register(ui: &Ui, id: Id, focus: Id, manual: bool, fit: bool) {
    register_target(ui, id, focus, manual, manual, fit);
}

pub(super) fn register_corkboard(ui: &Ui, id: Id, zoom_in: bool, zoom_out: bool) {
    register_target(ui, id, ui.id(), zoom_in, zoom_out, false);
}

fn register_target(ui: &Ui, id: Id, focus: Id, zoom_in: bool, zoom_out: bool, fit: bool) {
    if ui.is_enabled() {
        let target = Target {
            id,
            zoom_in,
            zoom_out,
            fit,
            frame: ui.ctx().cumulative_frame_nr(),
        };
        ui.data_mut(|data| {
            data.insert_temp(id.with("zoom target"), target);
            data.insert_temp(focus.with("zoom target"), target);
        });
    }
}

fn target(ui: &Ui, id: Id) -> Option<Target> {
    let entry = ui.data(|data| data.get_temp::<Target>(id.with("zoom target")))?;
    (ui.ctx().cumulative_frame_nr().saturating_sub(entry.frame) <= 1).then_some(entry)
}

fn focused(ui: &Ui) -> Option<Target> {
    ui.memory(|memory| memory.focused())
        .and_then(|focus| target(ui, focus))
}

fn remembered_id(ui: &Ui) -> Id {
    workspace_key(ui).with("last focused zoom target")
}

pub(super) fn remember(ui: &Ui, id: Id) {
    let key = remembered_id(ui);
    ui.data_mut(|data| data.insert_temp(key, id));
}

fn remembered(ui: &Ui) -> Option<Target> {
    let key = remembered_id(ui);
    let id = ui.data(|data| data.get_temp::<Id>(key))?;
    target(ui, id)
}

impl Target {
    fn accepts(self, command: Command) -> bool {
        match command {
            Command::In => self.zoom_in,
            Command::Out => self.zoom_out,
            Command::Width | Command::Page => self.fit,
        }
    }

    fn queue(self, ui: &Ui, command: Command) {
        if self.accepts(command) {
            ui.data_mut(|data| {
                data.get_temp_mut_or_default::<Vec<Command>>(self.id.with("zoom commands"))
                    .push(command);
            });
            ui.ctx().request_repaint();
        }
    }
}

pub(super) fn shortcuts(ui: &Ui, fallback: Id) {
    pane_shortcuts(ui, fallback, false);
}

pub(super) fn pane_shortcuts(ui: &Ui, fallback: Id, active_pane_only: bool) {
    if !ui.is_enabled() {
        return;
    }
    let focused = if active_pane_only { None } else { focused(ui) };
    if let Some(target) = focused {
        remember(ui, target.id);
    }
    let target = focused.or_else(|| target(ui, fallback));
    let mut commands = Vec::new();
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if !modifiers.command || !modifiers.shift || modifiers.alt {
                return true;
            }
            let key = physical_key.unwrap_or(*key);
            let command = match key {
                Key::Period => Command::In,
                Key::Comma => Command::Out,
                _ => return true,
            };
            if let Some(target) = target.filter(|target| target.accepts(command)) {
                commands.push((target, command));
                return false;
            }
            true
        });
    });
    for (target, command) in commands {
        target.queue(ui, command);
    }
}

pub(super) fn commands(ui: &mut Ui, fallback: Id) {
    pane_commands(ui, fallback, false);
}

pub(super) fn pane_commands(ui: &mut Ui, fallback: Id, active_pane_only: bool) {
    // Opening a menu can take keyboard focus from the editor.
    let target = if active_pane_only {
        target(ui, fallback)
    } else {
        focused(ui)
            .or_else(|| remembered(ui))
            .or_else(|| target(ui, fallback))
    };
    for (command, label, shortcut) in [
        (Command::In, "Zoom In", "⌘>"),
        (Command::Out, "Zoom Out", "⌘<"),
        (Command::Width, "Fit Width", ""),
        (Command::Page, "Fit Page", ""),
    ] {
        if ui
            .add_enabled(
                target.is_some_and(|target| target.accepts(command)),
                egui::Button::new(label).shortcut_text(shortcut),
            )
            .clicked()
            && let Some(target) = target
        {
            target.queue(ui, command);
            ui.close();
        }
    }
}

pub(super) fn take_commands(ui: &Ui, id: Id) -> Vec<Command> {
    ui.data_mut(|data| {
        data.remove_temp(id.with("zoom commands"))
            .unwrap_or_default()
    })
}

pub(super) fn step(percent: f32, up: bool) -> f32 {
    let rounded = (percent * 100.0).round() / 100.0;
    if up {
        PRESETS.iter().copied().find(|preset| *preset > rounded)
    } else {
        PRESETS
            .iter()
            .rev()
            .copied()
            .find(|preset| *preset < rounded)
    }
    .unwrap_or(percent)
}

fn valid(percent: f32) -> Option<f32> {
    (MIN..=MAX).contains(&percent).then_some(percent)
}

fn parse_custom(input: &str) -> Option<f32> {
    let percent = input.trim().parse::<f32>().ok().and_then(valid)?;
    Some((percent * 100.0).round() / 100.0)
}

pub(super) fn text(
    ui: &mut Ui,
    id: Id,
    focus: Id,
    stored: &mut Option<u32>,
    default: f32,
    controls: bool,
    pages: bool,
) -> (f32, Mode) {
    register(ui, id, focus, true, pages);
    let default = valid(default).unwrap_or(100.0);
    let mode_id = id.with("zoom mode");
    let old_mode = ui.data(|data| data.get_temp::<Mode>(mode_id).unwrap_or_default());
    let mut mode = if pages { old_mode } else { Mode::Scale };
    let mut percent = stored
        .and_then(|value| valid(value as f32 / 100.0))
        .unwrap_or(default);
    let fitted = ui.data(|data| data.get_temp::<f32>(focus.with("fit magnification")));
    for command in take_commands(ui, id) {
        match command {
            Command::In | Command::Out => {
                let current = if mode == Mode::Scale {
                    percent
                } else {
                    fitted.unwrap_or(percent)
                };
                percent = valid(step(current, command == Command::In)).unwrap_or(percent);
                mode = Mode::Scale;
            }
            Command::Width if pages => mode = Mode::Width,
            Command::Page if pages => mode = Mode::Page,
            _ => {}
        }
    }
    let original = stored
        .and_then(|value| valid(value as f32 / 100.0))
        .unwrap_or(default);
    if controls {
        ui.horizontal(|ui| {
            let old = percent;
            let selected = match mode {
                Mode::Scale => format!("{percent}%"),
                Mode::Width => "Fit Width".into(),
                Mode::Page => "Fit Page".into(),
            };
            egui::ComboBox::from_id_salt(id.with("magnification presets"))
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for preset in PRESETS {
                        if ui
                            .selectable_label(
                                mode == Mode::Scale && percent == preset,
                                format!("{preset}%"),
                            )
                            .clicked()
                        {
                            percent = preset;
                            mode = Mode::Scale;
                        }
                    }
                    if pages {
                        ui.separator();
                        ui.selectable_value(&mut mode, Mode::Width, "Fit Width");
                        ui.selectable_value(&mut mode, Mode::Page, "Fit Page");
                    }
                    if ui.button("Other…").clicked() {
                        let draft = id.with("custom magnification");
                        ui.data_mut(|data| data.insert_temp(draft, old.to_string()));
                        ui.memory_mut(|memory| memory.request_focus(draft));
                        ui.close();
                    }
                });
            let draft_id = id.with("custom magnification");
            if let Some(mut draft) = ui.data(|data| data.get_temp::<String>(draft_id)) {
                let input = ui.add(
                    egui::TextEdit::singleline(&mut draft)
                        .id(draft_id)
                        .desired_width(64.0)
                        .hint_text("Percent"),
                );
                let custom = parse_custom(&draft);
                let submitted = ui
                    .add_enabled(custom.is_some(), egui::Button::new("Apply"))
                    .clicked()
                    || (input.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)));
                let applied = if let Some(custom) = custom.filter(|_| submitted) {
                    percent = custom;
                    mode = Mode::Scale;
                    true
                } else {
                    false
                };
                if custom.is_none() {
                    ui.label("Enter 10–800%.");
                }
                if applied || ui.button("Cancel").clicked() {
                    ui.data_mut(|data| data.remove_temp::<String>(draft_id));
                } else {
                    ui.data_mut(|data| data.insert_temp(draft_id, draft));
                }
            }
        });
    }
    if percent != original {
        *stored = Some((percent * 100.0).round() as u32);
        percent = stored.unwrap() as f32 / 100.0;
    }
    ui.data_mut(|data| data.insert_temp(mode_id, mode));
    (percent / 100.0, mode)
}

pub(super) fn scale_job(job: &mut egui::text::LayoutJob, scale: f32) {
    for paragraph in &mut job.paragraph_tabs {
        if let Some(interval) = &mut paragraph.interval {
            *interval *= scale;
        }
        paragraph.tail *= scale;
        for stop in &mut paragraph.stops {
            stop.position *= scale;
        }
    }
    for section in &mut job.sections {
        section.leading_space *= scale;
        section.format.font_id.size *= scale;
        section.format.line_height = section.format.line_height.map(|height| height * scale);
        section.format.extra_letter_spacing *= scale;
        section.format.underline.width *= scale;
        section.format.strikethrough.width *= scale;
    }
}

pub(super) fn configure(ui: &Ui, body: Id, scale: f32, mode: Mode) {
    ui.data_mut(|data| data.insert_temp(body.with("display magnification"), (scale, mode)));
}

pub(super) fn configured(ui: &Ui, body: Id) -> Option<(f32, Mode)> {
    ui.data(|data| data.get_temp(body.with("display magnification")))
}

pub(super) fn temporary(ui: &mut Ui, id: Id, focus: Id, default: f32) -> f32 {
    let key = id.with("temporary magnification");
    let mut stored = ui.data(|data| data.get_temp::<u32>(key));
    let (scale, _) = text(ui, id, focus, &mut stored, default, false, false);
    if let Some(percent) = stored {
        ui.data_mut(|data| data.insert_temp(key, percent));
    }
    scale
}

pub(super) fn body_font(ui: &Ui, scale: f32) -> egui::FontId {
    let mut font = egui::TextStyle::Body.resolve(ui.style());
    font.size *= scale;
    font
}

pub(super) fn selectable_text(ui: &mut Ui, id: Id, label: &str) -> egui::Response {
    let scale = temporary(ui, id, ui.next_auto_id(), default_text(ui));
    let response = ui.add(
        egui::Label::new(egui::RichText::new(label).font(body_font(ui, scale)))
            .selectable(true)
            .sense(egui::Sense::click()),
    );
    register(ui, id, response.id, true, false);
    if response.clicked() {
        response.request_focus();
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::{
        preferences::Preferences,
        project::{Item, Kind, Project},
        rich_text::FormatChange,
    };

    fn key(key: Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn editor_magnification_a01_presets_shortcuts_and_saved_editor_scope() {
        let ctx = egui::Context::default();
        let mut project = Project::new("Zoom project");
        project.editor_magnification.panes = [Some(9000), Some(15000)];
        let mut document = Item::new("Scene", Kind::Text);
        document.text = "An authored passage".into();
        document
            .rich_text
            .get_or_insert_with(Default::default)
            .apply(&document.text, 0..2, FormatChange::Bold(true));
        let manuscript = document.clone();
        let bodies = ["primary", "secondary", "composition", "notes"].map(Id::new);
        let mut scales = Vec::new();
        let mut draw = |input, focused: usize, project: &mut Project| {
            let _ = ctx.run_ui(input, |ui| {
                workspace(ui, project.id, 100);
                ui.memory_mut(|memory| memory.request_focus(bodies[focused]));
                let targets = [
                    pane(ui, false, false),
                    pane(ui, true, false),
                    pane(ui, false, true),
                    Id::new("notes zoom"),
                ];
                shortcuts(ui, targets[0]);
                let state = &mut project.editor_magnification;
                let [primary, secondary] = &mut state.panes;
                scales = [primary, secondary, &mut state.composition, &mut state.notes]
                    .into_iter()
                    .enumerate()
                    .map(|(index, stored)| {
                        let control = text(
                            ui,
                            targets[index],
                            bodies[index],
                            stored,
                            100.0,
                            index < 3,
                            false,
                        );
                        ui.add(egui::TextEdit::singleline(&mut String::new()).id(bodies[index]));
                        control.0
                    })
                    .collect();
            });
        };

        let shortcut = |key_code| egui::RawInput {
            events: vec![key(
                key_code,
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            )],
            ..Default::default()
        };
        draw(Default::default(), 0, &mut project);
        draw(shortcut(Key::Period), 0, &mut project);
        assert_eq!(
            project.editor_magnification.panes,
            [Some(10000), Some(15000)]
        );
        draw(shortcut(Key::Comma), 1, &mut project);
        assert_eq!(
            project.editor_magnification.panes,
            [Some(10000), Some(12500)]
        );
        draw(shortcut(Key::Period), 2, &mut project);
        draw(shortcut(Key::Comma), 3, &mut project);
        assert_eq!(project.editor_magnification.composition, Some(11000));
        assert_eq!(project.editor_magnification.notes, Some(9000));

        let mut reopened: Project =
            serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        draw(Default::default(), 0, &mut reopened);
        assert_eq!(scales, [1.0, 1.25, 1.1, 0.9]);

        let mut before = egui::text::LayoutJob::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            before.append(
                &document.text,
                0.0,
                crate::rich_view::appearance(ui, document.rich_text.as_ref().unwrap().format_at(0)),
            );
        });
        let mut after = before.clone();
        scale_job(&mut after, 1.25);
        assert_eq!(after.sections[0].format.font_id.size, 20.0);
        assert_eq!(before.sections[0].format.font_id.size, 16.0);
        assert_eq!(document.text, manuscript.text);
        assert_eq!(document.rich_text, manuscript.rich_text);
    }

    #[test]
    fn editor_magnification_a02_default_and_custom_percentages() {
        let ctx = egui::Context::default();
        let mut preferences = Preferences::default();
        preferences.default_text_zoom = 137;
        let default = f32::from(preferences.default_text_zoom);
        let id = Id::new("custom test");
        let draft = id.with("custom magnification");
        let mut stored = None;
        let mut displayed = 0.0;
        let mut draw = |events| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    displayed = text(ui, id, id, &mut stored, default, true, false).0;
                },
            );
            (stored, displayed)
        };
        assert_eq!(draw(vec![]), (None, 1.37));
        for (input, accepted) in [
            ("133", Some(13300)),
            ("133.375", Some(13338)),
            ("", None),
            ("9", None),
            ("801", None),
            ("NaN", None),
        ] {
            let previous = draw(vec![]).0;
            ctx.data_mut(|data| data.insert_temp(draft, input.to_owned()));
            ctx.memory_mut(|memory| memory.request_focus(draft));
            draw(vec![]);
            let (actual, scale) = draw(vec![key(Key::Enter, egui::Modifiers::NONE)]);
            assert_eq!(actual, accepted.or(previous), "input {input:?}");
            assert!((scale - actual.unwrap() as f32 / 10000.0).abs() < 0.0001);
            ctx.data_mut(|data| data.remove_temp::<String>(draft));
        }
        assert_eq!(parse_custom("10"), Some(10.0));
        assert_eq!(parse_custom("800"), Some(800.0));
        assert_eq!(step(133.38, true), 150.0);
        assert_eq!(step(133.38, false), 125.0);
    }
}
