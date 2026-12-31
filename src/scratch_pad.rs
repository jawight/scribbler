use crate::ToolbarIcon;
#[cfg(target_os = "macos")]
mod macos;
mod store;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use eframe::egui::{self, Id, Key, Modifiers, ViewportBuilder, ViewportCommand, ViewportId};
use scribbler::project::{Item, Kind, Project};
use serde::{Deserialize, Serialize};
use store::{Body, Format, Migration, Note, Separator, Settings};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Shortcut {
    modifiers: u32,
    key: u32,
}

impl Default for Shortcut {
    fn default() -> Self {
        Self {
            modifiers: (1 << 8) | (1 << 9),
            key: 36,
        }
    }
}

impl Shortcut {
    fn from_event(key: Key, modifiers: Modifiers) -> Option<Self> {
        let command = if cfg!(target_os = "macos") {
            modifiers.mac_cmd
        } else {
            modifiers.command && !modifiers.ctrl
        };
        if !(command || modifiers.ctrl || modifiers.alt) {
            return None;
        }
        let key = match key {
            Key::A => 0,
            Key::B => 11,
            Key::C => 8,
            Key::D => 2,
            Key::E => 14,
            Key::F => 3,
            Key::G => 5,
            Key::H => 4,
            Key::I => 34,
            Key::J => 38,
            Key::K => 40,
            Key::L => 37,
            Key::M => 46,
            Key::N => 45,
            Key::O => 31,
            Key::P => 35,
            Key::Q => 12,
            Key::R => 15,
            Key::S => 1,
            Key::T => 17,
            Key::U => 32,
            Key::V => 9,
            Key::W => 13,
            Key::X => 7,
            Key::Y => 16,
            Key::Z => 6,
            Key::Enter => 36,
            Key::Space => 49,
            Key::F1 => 122,
            Key::F2 => 120,
            Key::F3 => 99,
            Key::F4 => 118,
            Key::F5 => 96,
            Key::F6 => 97,
            Key::F7 => 98,
            Key::F8 => 100,
            Key::F9 => 101,
            Key::F10 => 109,
            Key::F11 => 103,
            Key::F12 => 111,
            _ => return None,
        };
        Some(Self {
            key,
            modifiers: (u32::from(command) << 8)
                | (u32::from(modifiers.shift) << 9)
                | (u32::from(modifiers.alt) << 11)
                | (u32::from(modifiers.ctrl) << 12),
        })
    }

    fn label(self) -> String {
        let mut label = String::new();
        for (bit, glyph) in [(12, "⌃"), (11, "⌥"), (9, "⇧"), (8, "⌘")] {
            if self.modifiers & (1 << bit) != 0 {
                label.push_str(glyph);
            }
        }
        label.push_str(match self.key {
            0 => "A",
            11 => "B",
            8 => "C",
            2 => "D",
            14 => "E",
            3 => "F",
            5 => "G",
            4 => "H",
            34 => "I",
            38 => "J",
            40 => "K",
            37 => "L",
            46 => "M",
            45 => "N",
            31 => "O",
            35 => "P",
            12 => "Q",
            15 => "R",
            1 => "S",
            17 => "T",
            32 => "U",
            9 => "V",
            13 => "W",
            7 => "X",
            16 => "Y",
            6 => "Z",
            36 => "Return",
            49 => "Space",
            122 => "F1",
            120 => "F2",
            99 => "F3",
            118 => "F4",
            96 => "F5",
            97 => "F6",
            98 => "F7",
            100 => "F8",
            101 => "F9",
            109 => "F10",
            103 => "F11",
            111 => "F12",
            _ => "?",
        });
        label
    }
}

fn open_id() -> Id {
    Id::new("open application Scratch Pad")
}

pub(super) fn open_menu_item(ui: &mut egui::Ui) {
    if ui.button("Scratch Pad").clicked() {
        request_open(ui.ctx());
        ui.close();
    }
}

pub(super) fn request_open(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(open_id(), true));
    ctx.request_repaint_of(ViewportId::ROOT);
}

#[derive(Clone, Copy)]
enum TransferKind {
    Append,
    Import,
}

#[derive(Clone, Copy)]
pub(super) struct Transfer {
    pub project: Uuid,
    target: Uuid,
    kind: TransferKind,
}

struct Editing {
    note: Note,
    body: Body,
    dirty: bool,
}

#[derive(Clone, Copy)]
struct OpeningGeometry {
    position: Option<[f32; 2]>,
    size: [f32; 2],
}

#[derive(Default)]
pub(super) struct ScratchPad {
    settings: Settings,
    settings_path: Option<PathBuf>,
    open: bool,
    opening_geometry: Option<OpeningGeometry>,
    notes: Vec<Note>,
    selected: Vec<PathBuf>,
    editing: Option<Editing>,
    renaming: Option<String>,
    removing: bool,
    settings_open: bool,
    extension_draft: String,
    recording: bool,
    destination: Option<PathBuf>,
    problem: Option<String>,
    focus_list: bool,
    save_at: Option<std::time::Instant>,
    #[cfg(target_os = "macos")]
    native: macos::Native,
}

impl ScratchPad {
    pub fn new(settings_path: Option<PathBuf>) -> Self {
        let settings_path = settings_path.map(|path| path.with_file_name("scratch-pad.json"));
        let mut pad = Self {
            settings_path,
            ..Self::default()
        };
        if let Some(path) = &pad.settings_path {
            match Settings::read(path) {
                Ok(settings) => pad.settings = settings,
                Err(error) => {
                    pad.problem = Some(format!("Cannot read Scratch Pad settings: {error}"))
                }
            }
        }
        pad
    }

    pub fn handle_open(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        {
            if let Err(error) = self.native.update(ctx, self.settings.shortcut) {
                self.problem = Some(error);
            }
        }
        let mut requested =
            ctx.data_mut(|data| data.remove_temp::<bool>(open_id()).unwrap_or(false));
        #[cfg(target_os = "macos")]
        {
            requested |= macos::take_open();
        }
        #[cfg(not(target_os = "macos"))]
        if let Some(shortcut) = self.settings.shortcut {
            requested |= ctx.input_mut(|input| {
                let count = input.events.len();
                input.events.retain(|event| {
                    !matches!(event, egui::Event::Key { key, modifiers, pressed: true, repeat: false, .. }
                        if Shortcut::from_event(*key, *modifiers) == Some(shortcut))
                });
                input.events.len() != count
            });
        }
        if !requested {
            return;
        }
        self.open_panel();
        #[cfg(target_os = "macos")]
        macos::activate();
        ctx.send_viewport_cmd_to(viewport(), ViewportCommand::Focus);
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn open_panel(&mut self) {
        if !self.open {
            if self.settings.folder.is_none()
                && let Some(folder) = Settings::default_folder()
            {
                match std::fs::create_dir_all(&folder) {
                    Ok(()) => self.settings.folder = Some(folder),
                    Err(error) => {
                        self.problem =
                            Some(format!("Cannot set up the default notes folder: {error}"))
                    }
                }
            }
            self.refresh();
            self.persist();
            self.focus_list = true;
            self.open = true;
        }
    }

    fn persist(&mut self) {
        if let Some(path) = &self.settings_path
            && let Err(error) = self.settings.write(path)
        {
            self.problem = Some(format!("Cannot save Scratch Pad settings: {error}"));
        }
    }

    fn refresh(&mut self) {
        match self.settings.scan() {
            Ok(notes) => {
                self.notes = notes;
                if self.editing.as_ref().is_some_and(|editing| editing.dirty) {
                    return;
                }
                let selected = self
                    .settings
                    .selection
                    .clone()
                    .filter(|path| self.notes.iter().any(|note| note.path == *path))
                    .or_else(|| self.notes.first().map(|note| note.path.clone()));
                self.editing = None;
                self.selected.clear();
                if let Some(path) = selected {
                    self.select(&path, false);
                }
            }
            Err(error) => self.problem = Some(format!("Cannot read the notes folder: {error}")),
        }
    }

    fn select(&mut self, path: &PathBuf, extend: bool) {
        if !self.save() {
            return;
        }
        let Some(note) = self.notes.iter().find(|note| &note.path == path).cloned() else {
            return;
        };
        match note.read() {
            Ok(body) => {
                self.editing = Some(Editing {
                    note,
                    body,
                    dirty: false,
                });
                self.settings.selection = Some(path.clone());
                if !extend {
                    self.selected.clear();
                }
                if extend && self.selected.contains(path) {
                    self.selected.retain(|selected| selected != path);
                } else if !self.selected.contains(path) {
                    self.selected.push(path.clone());
                }
            }
            Err(error) => self.problem = Some(format!("Cannot read the note: {error}")),
        }
    }

    pub(super) fn blocks_automatic_quit(&self) -> bool {
        self.open
            && (self.renaming.is_some()
                || self.removing
                || self.settings_open
                || self.destination.is_some()
                || self.problem.is_some())
    }

    pub fn prepare_quit(&mut self, ctx: &egui::Context) -> bool {
        if self.save() {
            return true;
        }
        self.open = true;
        ctx.send_viewport_cmd_to(viewport(), ViewportCommand::Focus);
        ctx.request_repaint_of(ViewportId::ROOT);
        false
    }

    fn save(&mut self) -> bool {
        self.save_at = None;
        if let Some(editing) = &mut self.editing
            && editing.dirty
        {
            match editing.note.save(&editing.body) {
                Ok(()) => editing.dirty = false,
                Err(error) => {
                    self.problem = Some(format!("Cannot save the note: {error}"));
                    return false;
                }
            }
        }
        true
    }

    fn add(&mut self) {
        if !self.save() {
            return;
        }
        match self.settings.create() {
            Ok(note) => {
                self.settings.selection = Some(note.path);
                self.refresh();
            }
            Err(error) => self.problem = Some(format!("Cannot create a note: {error}")),
        }
    }

    fn begin_rename(&mut self) {
        self.renaming = self.editing.as_ref().map(|editing| editing.note.title());
    }

    fn rename(&mut self, title: &str) {
        if !self.save() {
            return;
        }
        let Some(editing) = &self.editing else { return };
        match editing.note.rename(title) {
            Ok(note) => {
                self.settings.selection = Some(note.path);
                self.refresh();
                self.renaming = None;
                self.focus_list = true;
            }
            Err(error) => self.problem = Some(format!("Cannot rename the note: {error}")),
        }
    }

    fn trash(&mut self) {
        if !self.save() {
            return;
        }
        let Some(editing) = &self.editing else { return };
        match trash_file(&editing.note.path) {
            Ok(()) => {
                self.refresh();
                self.focus_list = true;
            }
            Err(error) => self.problem = Some(format!("Cannot move the note to Trash: {error}")),
        }
    }

    fn change_folder(&mut self, path: PathBuf, migration: Migration) {
        if !self.save() {
            return;
        }
        match self.settings.change_folder(&path, migration) {
            Ok(()) => self.refresh(),
            Err(error) => self.problem = Some(error.to_string()),
        }
    }

    fn opening_builder(&mut self) -> ViewportBuilder {
        // Keep builder coordinates fixed for this native viewport's lifetime.
        // Egui applies changes to a live builder as window commands.
        let opening = self.opening_geometry.get_or_insert(OpeningGeometry {
            position: self.settings.position,
            size: self.settings.size,
        });
        let mut builder = ViewportBuilder::default()
            .with_title("Scratch Pad")
            .with_min_inner_size([410.0, 285.0])
            .with_inner_size(opening.size)
            .with_active(true)
            .with_always_on_top()
            .with_taskbar(false);
        if let Some(position) = opening.position {
            builder = builder.with_position(position);
        }
        builder
    }

    fn remember_geometry(&mut self, viewport: &egui::ViewportInfo) {
        if let Some(rect) = viewport.outer_rect {
            self.settings.position = Some([rect.left(), rect.top()]);
        }
        if let Some(rect) = viewport.inner_rect {
            self.settings.size = [rect.width(), rect.height()];
        }
    }

    fn close_panel(&mut self) {
        self.open = false;
        self.opening_geometry = None;
    }

    pub fn draw(&mut self, ctx: &egui::Context, projects: &[&Project]) -> Option<Transfer> {
        if !self.open {
            return None;
        }
        if self
            .save_at
            .is_some_and(|deadline| std::time::Instant::now() >= deadline)
        {
            self.save();
        }
        let mut command = None;
        let builder = self.opening_builder();
        let prior = self.settings.clone();
        ctx.show_viewport_immediate(viewport(), builder, |ui, class| {
            let embedded = class == egui::ViewportClass::EmbeddedWindow;
            if embedded {
                let mut open = self.open;
                egui::Window::new("Scratch Pad")
                    .open(&mut open)
                    .show(ui.ctx(), |ui| {
                        command = self.panel(ui, projects);
                    });
                if !open && self.save() {
                    self.close_panel();
                }
            } else {
                #[cfg(target_os = "macos")]
                macos::float(ui.ctx());
                if ui.input(|input| input.viewport().close_requested()) {
                    if self.save() {
                        self.close_panel();
                    } else {
                        ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
                    }
                }
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    command = self.panel(ui, projects);
                });
                ui.input(|input| self.remember_geometry(input.viewport()));
            }
        });
        if self.settings != prior {
            self.persist();
        }
        command
    }

    fn panel(&mut self, ui: &mut egui::Ui, projects: &[&Project]) -> Option<Transfer> {
        #[cfg(target_os = "macos")]
        let native_save = crate::project_open::take_toolbar_save(ui.ctx()).is_some();
        #[cfg(not(target_os = "macos"))]
        let native_save = false;
        let mut transfer = None;
        ui.horizontal_wrapped(|ui| {
            if ToolbarIcon::Plus.action(ui, "Add Note", true).clicked() {
                self.add();
            }
            let has_note = self.editing.is_some();
            if ui
                .add_enabled(has_note, egui::Button::new("Move to Trash…"))
                .clicked()
            {
                self.removing = true;
            }
            if ui
                .add_enabled(
                    self.editing.as_ref().is_some_and(|editing| editing.dirty),
                    egui::Button::new("Save Note"),
                )
                .clicked()
            {
                self.save();
            }
            if ui.button("Refresh").clicked() {
                self.refresh();
            }
            ui.add_enabled_ui(!self.selected.is_empty(), |ui| {
                ui.menu_button("Send to Project", |ui| {
                    if projects.is_empty() {
                        ui.label("No open projects");
                    }
                    for project in projects {
                        ui.menu_button(&project.title, |ui| {
                            for (kind, label) in [
                                (TransferKind::Append, "Append Text To"),
                                (
                                    TransferKind::Import,
                                    if self.selected.len() > 1 {
                                        "Import as Subdocuments Of"
                                    } else {
                                        "Import as Subdocument Of"
                                    },
                                ),
                            ] {
                                ui.menu_button(label, |ui| {
                                    egui::ScrollArea::vertical()
                                        .max_height(360.0)
                                        .show(ui, |ui| {
                                            transfer_menu(
                                                ui,
                                                &project.items,
                                                0,
                                                project.id,
                                                kind,
                                                &mut transfer,
                                            );
                                        });
                                });
                            }
                        });
                    }
                });
            });
            if ui.button("Settings…").clicked() {
                self.settings_open = true;
                self.extension_draft = self.settings.extension.clone();
            }
        });
        if let Some(problem) = self.problem.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().error_fg_color, problem);
                if ui.button("Dismiss").clicked() {
                    self.problem = None;
                }
            });
        }
        ui.separator();

        let list = Id::new("scratch pad list");
        let editor = Id::new("scratch pad editor");
        if self.focus_list {
            ui.memory_mut(|memory| memory.request_focus(list));
            self.focus_list = false;
        }
        let list_focused = ui.memory(|memory| memory.has_focus(list));
        let editor_focused = ui.memory(|memory| memory.has_focus(editor));
        if self.renaming.is_none()
            && !self.settings_open
            && !self.removing
            && (list_focused || editor_focused)
        {
            if ui.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::Tab)) {
                ui.memory_mut(|memory| {
                    memory.request_focus(if list_focused && self.editing.is_some() {
                        editor
                    } else {
                        list
                    })
                });
            }
            if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
                self.begin_rename();
            }
            if list_focused {
                if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter)) {
                    self.add();
                }
                for (key, step) in [(Key::ArrowUp, -1isize), (Key::ArrowDown, 1)] {
                    if ui.input_mut(|input| input.consume_key(Modifiers::NONE, key))
                        && !self.notes.is_empty()
                    {
                        let index =
                            self.settings.selection.as_ref().and_then(|path| {
                                self.notes.iter().position(|note| &note.path == path)
                            });
                        let next = index.map_or(0, |index| {
                            index.saturating_add_signed(step).min(self.notes.len() - 1)
                        });
                        let path = self.notes[next].path.clone();
                        self.select(&path, false);
                    }
                }
            }
        }
        super::editor_zoom::shortcuts(ui, editor);
        super::editor_zoom::register(ui, editor, editor, true, false);
        for command in super::editor_zoom::take_commands(ui, editor) {
            let factor = match command {
                super::editor_zoom::Command::In => 1.1,
                super::editor_zoom::Command::Out => 1.0 / 1.1,
                _ => 1.0,
            };
            self.settings.zoom = (self.settings.zoom * factor).clamp(10.0, 800.0);
        }
        ui.horizontal_top(|ui| {
            let list_width = self
                .settings
                .divider
                .clamp(95.0, (ui.available_width() - 150.0).max(95.0));
            let height = ui.available_height();
            let response = ui
                .allocate_ui_with_layout(
                    egui::vec2(list_width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(list_width);
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for note in self.notes.clone() {
                                let response = ui.selectable_label(
                                    self.selected.contains(&note.path),
                                    note.title(),
                                );
                                if response.clicked() {
                                    self.select(
                                        &note.path,
                                        ui.input(|input| input.modifiers.command),
                                    );
                                    ui.memory_mut(|memory| memory.request_focus(list));
                                }
                                if response.double_clicked() {
                                    self.begin_rename();
                                }
                            }
                        });
                    },
                )
                .response;
            let _ = ui.interact(response.rect, list, egui::Sense::focusable_noninteractive());
            let (rect, divider) =
                ui.allocate_exact_size(egui::vec2(7.0, height), egui::Sense::drag());
            ui.painter().vline(
                rect.center().x,
                rect.y_range(),
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
            if divider.dragged() {
                self.settings.divider = (list_width + divider.drag_delta().x).max(95.0);
            }
            if let Some(editing) = &mut self.editing {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let before = editing.body.text.clone();
                    let clipboard = crate::smart_clipboard::prepare(
                        ui,
                        editor,
                        &before,
                        editing.body.rich.as_ref(),
                        false,
                        &[],
                    );
                    if ui
                        .add(
                            egui::TextEdit::multiline(&mut editing.body.text)
                                .id(editor)
                                .clipboard_cut(clipboard.as_ref().and_then(|edit| edit.cut.clone()))
                                .clipboard_undo(true)
                                .font(egui::FontId::proportional(
                                    14.0 * self.settings.zoom / 100.0,
                                ))
                                .desired_width(f32::INFINITY)
                                .desired_rows(((height / 20.0) as usize).max(2)),
                        )
                        .changed()
                    {
                        if let Some(edit) =
                            clipboard.filter(|edit| edit.matches(&before, &editing.body.text))
                            && (editing.body.rich.is_some()
                                || edit
                                    .paste
                                    .as_ref()
                                    .is_some_and(|paste| paste.rich.is_some()))
                        {
                            editing.body.rich =
                                Some(edit.apply_rich(&before, editing.body.rich.as_ref()));
                        } else if let Some(rich) = &mut editing.body.rich {
                            rich.reconcile(&before, &editing.body.text);
                        }
                        editing.dirty = true;
                        let delay = std::time::Duration::from_millis(500);
                        self.save_at = Some(std::time::Instant::now() + delay);
                        ui.ctx().request_repaint_after_for(delay, ViewportId::ROOT);
                    }
                });
                if editing.dirty
                    && (native_save
                        || ui.input(|input| input.key_pressed(Key::S) && input.modifiers.command)
                        || before_focus_lost(ui, editor, editor_focused))
                {
                    self.save();
                }
            } else {
                ui.label("Select or add a note.");
            }
        });
        if self.renaming.is_some() {
            self.rename_dialog(ui.ctx());
        }
        if self.removing {
            self.trash_dialog(ui.ctx());
        }
        if self.settings_open {
            self.settings_dialog(ui.ctx());
        }
        if self.destination.is_some() {
            self.migration_dialog(ui.ctx());
        }
        transfer
    }

    fn rename_dialog(&mut self, ctx: &egui::Context) {
        let mut title = self.renaming.take().unwrap_or_default();
        egui::Modal::new(Id::new("rename scratch note")).show(ctx, |ui| {
            ui.heading("Rename Note");
            let response = ui.text_edit_singleline(&mut title);
            if !response.has_focus() && !response.lost_focus() {
                response.request_focus();
            }
            ui.horizontal(|ui| {
                if ui.button("Rename").clicked()
                    || (response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)))
                {
                    self.renaming = Some(title.clone());
                    self.rename(&title);
                } else if !ui.button("Cancel").clicked()
                    && !ui.input(|input| input.key_pressed(Key::Escape))
                {
                    self.renaming = Some(title.clone());
                } else {
                    self.focus_list = true;
                }
            });
            if let Some(problem) = &self.problem {
                ui.label(problem);
            }
        });
    }

    fn trash_dialog(&mut self, ctx: &egui::Context) {
        egui::Modal::new(Id::new("trash scratch note")).show(ctx, |ui| {
            ui.heading("Move Note to Trash?");
            ui.label(
                "This action cannot be undone in the application. Recover the note from Trash.",
            );
            ui.horizontal(|ui| {
                if ui.button("Move to Trash").clicked() {
                    self.trash();
                    self.removing = false;
                }
                if ui.button("Cancel").clicked() {
                    self.removing = false;
                }
            });
        });
    }

    fn settings_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        egui::Window::new("Scratch Pad Settings")
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(self.settings.folder.as_ref().map_or_else(
                    || "Choose a notes folder.".into(),
                    |path| path.display().to_string(),
                ));
                if ui.button("Choose Folder…").clicked()
                    && let Some(destination) = rfd::FileDialog::new().pick_folder()
                {
                    if self.settings.scan().is_ok_and(|notes| notes.is_empty())
                        || self.settings.folder.is_none()
                    {
                        self.change_folder(destination, Migration::Switch);
                    } else {
                        self.destination = Some(destination);
                    }
                }
                egui::ComboBox::from_label("New Note Format")
                    .selected_text(self.settings.format.label())
                    .show_ui(ui, |ui| {
                        for format in Format::ALL {
                            ui.selectable_value(&mut self.settings.format, format, format.label());
                        }
                    });
                ui.horizontal(|ui| {
                    ui.label("Plain Text Extension");
                    let response = ui.text_edit_singleline(&mut self.extension_draft);
                    if response.lost_focus() && self.settings.extension != self.extension_draft {
                        match self.settings.set_extension(self.extension_draft.clone()) {
                            Ok(()) => {
                                self.extension_draft = self.settings.extension.clone();
                                self.refresh();
                            }
                            Err(error) => self.problem = Some(error.to_string()),
                        }
                    }
                });
                egui::ComboBox::from_label("Append Separator")
                    .selected_text(self.settings.separator.label())
                    .show_ui(ui, |ui| {
                        for separator in Separator::ALL {
                            ui.selectable_value(
                                &mut self.settings.separator,
                                separator,
                                separator.label(),
                            );
                        }
                    });
                if self.settings.separator == Separator::Custom {
                    ui.text_edit_multiline(&mut self.settings.custom_separator);
                }
                ui.horizontal(|ui| {
                    ui.label("Global Shortcut");
                    if ui
                        .button(if self.recording {
                            "Press a shortcut".into()
                        } else {
                            self.settings
                                .shortcut
                                .map_or_else(|| "Record Shortcut".into(), Shortcut::label)
                        })
                        .clicked()
                    {
                        self.recording = !self.recording;
                    }
                    if ui.button("Clear").clicked() {
                        self.settings.shortcut = None;
                        self.recording = false;
                    }
                });
                if self.recording {
                    let shortcut = ui.input_mut(|input| {
                        let index = input.events.iter().position(|event| {
                            matches!(
                                event,
                                egui::Event::Key {
                                    pressed: true,
                                    repeat: false,
                                    ..
                                }
                            )
                        })?;
                        let egui::Event::Key { key, modifiers, .. } = input.events.remove(index)
                        else {
                            return None;
                        };
                        Shortcut::from_event(key, modifiers)
                    });
                    if let Some(shortcut) = shortcut {
                        self.settings.shortcut = Some(shortcut);
                        self.recording = false;
                    }
                }
            });
        self.settings_open = open;
        if !open {
            self.recording = false;
        }
    }

    fn migration_dialog(&mut self, ctx: &egui::Context) {
        egui::Modal::new(Id::new("migrate scratch notes")).show(ctx, |ui| {
            ui.heading("Change Notes Folder");
            ui.label("Copy or move existing notes to the new folder, or leave them in the current folder.");
            ui.horizontal_wrapped(|ui| {
                for (label, migration) in [("Copy", Migration::Copy), ("Move", Migration::Move), ("Leave in Place", Migration::Switch)] {
                    if ui.button(label).clicked()
                        && let Some(path) = self.destination.take()
                    {
                        self.change_folder(path, migration);
                    }
                }
                if ui.button("Cancel").clicked() { self.destination = None; }
            });
        });
    }

    pub fn transfer(&mut self, transfer: Transfer, project: &mut Project) -> bool {
        if !self.save() {
            return false;
        }
        let bodies: std::io::Result<Vec<_>> = self
            .notes
            .iter()
            .filter(|note| self.selected.contains(&note.path))
            .map(|note| note.read().map(|body| (note.title(), body)))
            .collect();
        let result = bodies
            .map_err(|error| error.to_string())
            .and_then(|bodies| {
                transfer_notes(
                    project,
                    transfer,
                    bodies,
                    self.settings
                        .separator
                        .text(&self.settings.custom_separator),
                )
            });
        match result {
            Ok(changed) => changed,
            Err(error) => {
                self.problem = Some(format!("Cannot send to project: {error}"));
                false
            }
        }
    }
}

fn before_focus_lost(ui: &egui::Ui, id: Id, focused: bool) -> bool {
    focused && !ui.memory(|memory| memory.has_focus(id))
}

fn viewport() -> ViewportId {
    ViewportId::from_hash_of("application Scratch Pad")
}

fn transfer_menu(
    ui: &mut egui::Ui,
    items: &[Item],
    depth: usize,
    project: Uuid,
    kind: TransferKind,
    command: &mut Option<Transfer>,
) {
    for item in items.iter().filter(|item| item.kind != Kind::Trash) {
        if !matches!(kind, TransferKind::Append) || text_capable(item) {
            ui.horizontal(|ui| {
                ui.add_space(depth as f32 * 12.0);
                if ui.button(&item.title).clicked() {
                    *command = Some(Transfer {
                        project,
                        target: item.id,
                        kind,
                    });
                    ui.close();
                }
            });
        }
        transfer_menu(ui, &item.children, depth + 1, project, kind, command);
    }
}

fn text_capable(item: &Item) -> bool {
    matches!(item.kind, Kind::Text | Kind::Folder)
        && !item.has_linked_media()
        && item.replaceable_media_kind().is_none()
        && item.script.is_none()
}

fn transfer_notes(
    project: &mut Project,
    transfer: Transfer,
    notes: Vec<(String, Body)>,
    separator: &str,
) -> Result<bool, String> {
    let target = project
        .get_mut(transfer.target)
        .ok_or("The destination is unavailable.")?;
    match transfer.kind {
        TransferKind::Append => {
            if !text_capable(target) {
                return Err("Choose a text destination.".into());
            }
            let mut changed = false;
            for (_, body) in notes.into_iter().filter(|(_, body)| !body.text.is_empty()) {
                if !target.text.is_empty() {
                    target.text.push_str(separator);
                }
                let offset = target.text.len();
                if let Some(rich) = body.rich {
                    target
                        .rich_text
                        .get_or_insert_with(Default::default)
                        .append_at(offset, rich);
                }
                target.text.push_str(&body.text);
                changed = true;
            }
            if changed {
                target.mark_body_modified();
            }
            Ok(changed)
        }
        TransferKind::Import => {
            let changed = !notes.is_empty();
            for (title, body) in notes {
                let mut child = Item::new(title, Kind::Text);
                child.text = body.text;
                child.rich_text = body.rich;
                if !project.insert(child, transfer.target, None) {
                    return Err("Cannot create a child at the destination.".into());
                }
            }
            Ok(changed)
        }
    }
}

pub(super) fn trash_file(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::trash(path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let status = std::process::Command::new("gio")
            .arg("trash")
            .arg("--")
            .arg(path)
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other("The system Trash service failed."))
        }
    }
}
