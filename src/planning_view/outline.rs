use std::{fmt::Write, path::PathBuf};

use eframe::egui;
use scribbler::{
    planning::{Plotline, Scene, Timeline},
    project::Project,
    writing,
};
use uuid::Uuid;

use super::{Command, Page, PlanningView, manuscript, scene_synopsis, scene_title};
use crate::{Workspace, confirm_file_replacement};

impl PlanningView {
    pub(super) fn show_outline(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
    ) -> Option<Command> {
        let mut command = None;
        let timeline = ui.horizontal_wrapped(|ui| {
            self.show_scope(ui, project);
            let timeline = project.planning_timeline(self.scope)?;
            if self
                .outline_plotline
                .is_some_and(|id| !timeline.plotlines.iter().any(|line| line.id == id))
            {
                self.outline_plotline = None;
            }
            let selected = timeline
                .plotlines
                .iter()
                .find(|line| Some(line.id) == self.outline_plotline)
                .map_or("All plotlines", |line| line.title.as_str());
            crate::compact_dropdown(ui, "outline plotline", selected, "Plotline", |ui| {
                ui.selectable_value(&mut self.outline_plotline, None, "All plotlines");
                for line in &timeline.plotlines {
                    ui.selectable_value(&mut self.outline_plotline, Some(line.id), &line.title);
                }
            });
            if ui.button("Export Outline…").clicked() {
                command = Some(Command::ExportOutline);
            }
            Some(timeline)
        }).inner;
        let Some(timeline) = timeline else {
            ui.add_space(16.0);
            ui.label("Arrange scenes by plotline and chapter, episode, or beat.");
            if ui.button("Create Timeline").clicked() {
                return Some(Command::Create);
            }
            return None;
        };
        ui.separator();

        let sections = sections(timeline, self.outline_plotline);
        egui::ScrollArea::vertical()
            .id_salt("planning outline")
            .show(ui, |ui| {
                for (heading, entries) in sections {
                    ui.heading(heading);
                    if entries.is_empty() {
                        ui.weak("No scenes in this section.");
                    }
                    for (scene, line) in entries {
                        ui.push_id(scene.id, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let card = ui.link(scene_title(project, scene));
                                if card.clicked() {
                                    self.page = Page::Timeline;
                                    self.reveal(scene.id);
                                }
                                ui.weak(&line.title);
                                if ui.button("Edit Scene").clicked() {
                                    self.edit_linked_scene(project, scene);
                                }
                                if let Some(id) = scene.manuscript {
                                    if let Some(item) = manuscript(project, id) {
                                        if ui
                                            .button("Open Document")
                                            .on_hover_text(&item.title)
                                            .clicked()
                                        {
                                            command = Some(Command::OpenManuscript(id));
                                        }
                                    } else {
                                        ui.weak("Linked document unavailable");
                                    }
                                }
                            });
                            let synopsis = scene_synopsis(project, scene);
                            if !synopsis.is_empty() {
                                ui.label(synopsis);
                            }
                            ui.add_space(6.0);
                        });
                    }
                    ui.separator();
                }
            });
        command
    }
}

fn sections(
    timeline: &Timeline,
    plotline: Option<Uuid>,
) -> impl Iterator<Item = (String, Vec<(&Scene, &Plotline)>)> {
    timeline.units.iter().enumerate().map(move |(index, unit)| {
        let entries = timeline
            .ordered_scenes(unit.id)
            .filter(|scene| plotline.is_none_or(|id| scene.plotline == id))
            .filter_map(|scene| {
                let line = timeline
                    .plotlines
                    .iter()
                    .find(|line| line.id == scene.plotline)?;
                Some((scene, line))
            })
            .collect();
        (timeline.unit_title(index), entries)
    })
}

fn render(project: &Project, timeline: &Timeline, plotline: Option<Uuid>) -> String {
    let mut output = String::new();
    for (heading, entries) in sections(timeline, plotline) {
        let _ = writeln!(output, "{heading}\n");
        for (scene, line) in entries {
            let _ = writeln!(output, "{} ({})", scene_title(project, scene), line.title);
            let synopsis = scene_synopsis(project, scene);
            if !synopsis.is_empty() {
                let _ = writeln!(output, "{synopsis}");
            }
            output.push('\n');
        }
    }
    output
}

impl Workspace {
    pub(super) fn save_story_outline(&mut self) {
        let basename = self
            .path
            .as_deref()
            .and_then(std::path::Path::file_stem)
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| self.project.title.as_str().into());
        let path = rfd::FileDialog::new()
            .set_title("Save Story Outline")
            .set_file_name(
                match self.project.planning_scope_title(self.planning_view.scope) {
                    Some(title) => format!("{title} Outline.txt"),
                    None => format!("{basename} Outline.txt"),
                },
            )
            .add_filter("Plain text", &["txt"])
            .save_file();
        self.finish_story_outline(path, confirm_file_replacement);
    }

    pub(super) fn finish_story_outline(
        &mut self,
        path: Option<PathBuf>,
        confirm_replacement: impl FnOnce(&std::path::Path) -> bool,
    ) -> bool {
        let Some(path) = path else {
            return false;
        };
        let Some(timeline) = self.project.planning_timeline(self.planning_view.scope) else {
            return false;
        };
        let result = (|| {
            let destination = path.with_extension("txt");
            if destination != path {
                match destination.symlink_metadata() {
                    Ok(_) if !confirm_replacement(&destination) => return Ok(false),
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            let text = render(&self.project, timeline, self.planning_view.outline_plotline);
            writing::write_output(text.as_bytes(), &destination)?;
            Ok::<_, std::io::Error>(true)
        })();
        match result {
            Ok(true) => {
                self.status = "Story outline exported.".into();
                true
            }
            Ok(false) => false,
            Err(error) => {
                self.problem = Some(format!("Could not export the story outline. {error}"));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests;
