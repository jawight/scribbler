use crate::ui_language::tr;
use std::io;

use eframe::egui;

use super::{Item, Kind, Project, Workspace};

#[derive(Clone, Copy)]
pub(super) enum TutorialAction {
    Open,
    Reset,
}

pub(super) fn tutorial_project() -> io::Result<Project> {
    let source = tutorial_source()?;
    let mut project = Project::new("Interactive Tutorial");
    project.items[0].children.clear();
    for lesson in source.split("## ").skip(1) {
        if let Some((title, body)) = lesson.split_once('\n')
            && !title.trim().is_empty()
            && !body.trim().is_empty()
        {
            let mut item = Item::new(title.trim(), Kind::Text);
            item.text = body.trim().to_owned();
            project.items[0].children.push(item);
        }
    }
    if project.items[0].children.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "No tutorial lessons were found.",
        ));
    }
    Ok(project)
}

fn tutorial_source() -> io::Result<String> {
    if let Some(directory) = std::env::current_exe().ok().and_then(|executable| {
        let macos = executable.parent()?;
        let contents = macos.parent()?;
        (macos.ends_with("MacOS") && contents.ends_with("Contents"))
            .then(|| contents.join("Resources"))
    }) {
        return std::fs::read_to_string(directory.join("Tutorial.txt"));
    }
    Ok(include_str!("../resources/help/Tutorial.txt").to_owned())
}

pub(super) fn validated_copy(
    copy: &scribbler::preferences::TutorialCopy,
) -> Result<Option<Project>, String> {
    match copy.path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err("The tutorial location no longer contains a project file.".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    }
    let project = Project::read(&copy.path).map_err(|error| error.to_string())?;
    if project.id != copy.project {
        return Err("The tutorial location now contains a different project.".into());
    }
    Ok(Some(project))
}

impl Workspace {
    pub(super) fn help_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(tr("Help"), |ui| self.help_toolbar_commands(ui));
    }

    pub(super) fn help_toolbar_commands(&mut self, ui: &mut egui::Ui) {
        if ui.button(tr("Scribbler Manual")).clicked() {
            self.show_help = true;
            ui.close();
        }
        if let Some(window) = &mut self.window {
            if ui.button("Check for Updates…").clicked() {
                window.check_for_updates = true;
                ui.close();
            }
            if ui.button(tr("Interactive Tutorial…")).clicked() {
                window.tutorial_action = Some(TutorialAction::Open);
                ui.close();
            }
            if ui
                .add_enabled(
                    self.preferences.tutorial_copy.is_some(),
                    egui::Button::new("Reset Interactive Tutorial…"),
                )
                .clicked()
            {
                window.tutorial_action = Some(TutorialAction::Reset);
                ui.close();
            }
        }
    }

    pub(super) fn manual(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        let topic = if self.compile_selection.is_some() {
            "Compile a draft"
        } else if self.startup {
            "Create and open projects"
        } else {
            "Organize your work"
        };
        egui::Window::new(tr("Scribbler Manual"))
            .open(&mut self.show_help)
            .default_width(500.0)
            .default_height(360.0)
            .vscroll(true)
            .show(ctx, |ui| {
                for section in include_str!("../resources/help/Manual.txt")
                    .trim()
                    .split("\n\n")
                {
                    if let Some((heading, body)) = section.split_once('\n') {
                        if heading == topic {
                            ui.heading(egui::RichText::new(heading).color(super::ACCENT));
                        } else {
                            ui.heading(heading);
                        }
                        ui.label(body);
                        ui.add_space(8.0);
                    }
                }
            });
    }
}
