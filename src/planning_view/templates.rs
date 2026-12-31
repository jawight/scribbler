use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use scribbler::{
    metadata::{FieldDefinition, StoryType},
    planning::{
        BibleField, RecordKind, StoryBible, TimelineScope,
        templates::{Content, EXTENSION, Starter, Template},
    },
    project::Project,
};

use super::{PlanState, planning_modal};
use crate::{Workspace, confirm_file_replacement};

#[derive(Default)]
pub(super) struct TemplateView {
    pending: Option<Template>,
}

pub(super) enum TemplateCommand {
    Open,
    Save(Template),
    Apply(Template),
}

impl TemplateView {
    pub(super) fn dialog_open(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        scope: TimelineScope,
    ) -> Option<TemplateCommand> {
        let mut command = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open Template…").clicked() {
                command = Some(TemplateCommand::Open);
            }
            ui.menu_button("Save Template…", |ui| {
                let has_characters = project.metadata.fields.iter()
                    .any(|field| field.story_type == Some(StoryType::Person));
                let timeline = project.planning_timeline(scope);
                if ui
                    .add_enabled(timeline.is_some(), egui::Button::new("Current Plot…"))
                    .clicked()
                {
                    if let Some(timeline) = timeline {
                        let mut portable = timeline.clone();
                        for (scene, source) in portable.scenes.iter_mut().zip(&timeline.scenes) {
                            scene.title = super::scene_title(project, source).to_owned();
                            scene.description = super::scene_synopsis(project, source).to_owned();
                        }
                        command = Some(TemplateCommand::Save(Template::plot(
                            "Plot".into(),
                            &portable,
                        )));
                    }
                    ui.close();
                }
                if ui
                    .add_enabled(
                        timeline.is_some_and(|timeline| !timeline.fields.is_empty()),
                        egui::Button::new("Scene Fields…"),
                    )
                    .clicked()
                {
                    if let Some(timeline) = timeline {
                        command = Some(TemplateCommand::Save(Template::scene_fields(
                            "Scene Fields".into(),
                            timeline,
                        )));
                    }
                    ui.close();
                }
                if ui
                    .add_enabled(has_characters, egui::Button::new("Character Fields…"))
                    .clicked()
                {
                    command = Some(TemplateCommand::Save(Template::character_fields(
                        "Character Fields".into(),
                        &person_fields(&project.metadata.fields),
                    )));
                    ui.close();
                }
            });
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("story planning templates")
            .show(ui, |ui| {
                ui.heading("Starter Templates");
                for starter in Starter::ALL {
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(80.0, 58.0), egui::Sense::hover());
                        starter_art(ui.painter(), rect, starter);
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(starter.name()).strong());
                            ui.weak(starter.kind());
                            ui.label(starter.summary());
                            if ui.button(format!("Use {}", starter.name())).clicked() {
                                self.pending = Some(starter.template());
                            }
                        });
                    });
                    ui.add_space(8.0);
                }
            });
        if let Some(template) = self.pending.as_ref() {
            let mut apply = false;
            let dialog = planning_modal(ui.ctx(), ui.id().with("apply story template"), |ui| {
                ui.heading(format!("Apply {}", template.name));
                let explanation = match &template.content {
                    Content::Plot(timeline) => format!(
                        "Add {} headings, {} plotlines and {} scenes. Existing scenes and Binder documents stay in place.",
                        timeline.units.len(),
                        timeline.plotlines.len(),
                        timeline.scenes.len()
                    ),
                    Content::SceneFields(fields) => format!(
                        "Merge {} scene field definitions into this timeline. Existing answers stay in place.",
                        fields.len()
                    ),
                    Content::CharacterFields(fields) => format!(
                        "Merge {} character field definitions into Binder documents marked Person. Existing answers stay in place.",
                        fields.len()
                    ),
                };
                ui.label(explanation);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                    apply = ui.button("Apply Template").clicked();
                });
            });
            if apply {
                command = self.pending.take().map(TemplateCommand::Apply);
            } else if dialog.should_close() {
                self.pending = None;
            }
        }
        command
    }
}

impl Workspace {
    pub(super) fn run_template_command(&mut self, command: TemplateCommand) {
        match command {
            TemplateCommand::Open => {
                let path = template_dialog("Open Story Template").pick_file();
                if let Some(path) = path {
                    self.open_story_template(&path);
                }
            }
            TemplateCommand::Save(template) => {
                let path = template_dialog("Save Story Template")
                    .set_file_name(&template.name)
                    .save_file();
                self.finish_story_template_save(template, path, confirm_file_replacement);
            }
            TemplateCommand::Apply(template) => self.apply_story_template(&template),
        }
    }

    fn open_story_template(&mut self, path: &Path) {
        match Template::read(path) {
            Ok(template) => self.planning_view.templates.pending = Some(template),
            Err(error) => {
                self.problem = Some(format!("Could not open the story template. {error}"))
            }
        }
    }

    fn finish_story_template_save(
        &mut self,
        mut template: Template,
        path: Option<PathBuf>,
        confirm_replacement: impl FnOnce(&Path) -> bool,
    ) {
        let Some(path) = path else { return };
        let result = (|| {
            let destination = path.with_extension(EXTENSION);
            if destination != path {
                match destination.symlink_metadata() {
                    Ok(_) if !confirm_replacement(&destination) => return Ok(false),
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            let name = destination
                .file_stem()
                .and_then(|name| name.to_str())
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .ok_or("Give the template a name.")?;
            template.name = name.into();
            template.write(&destination)?;
            Ok::<_, String>(true)
        })();
        match result {
            Ok(true) => self.status = format!("Saved story template “{}”.", template.name),
            Ok(false) => {}
            Err(error) => {
                self.problem = Some(format!("Could not save the story template. {error}"))
            }
        }
    }

    fn apply_story_template(&mut self, template: &Template) {
        let mut plan = PlanState::capture(&self.project);
        if matches!(template.content, Content::CharacterFields(_)) {
            let mut fields = person_fields(&plan.fields);
            let existing_count = fields.fields.len();
            if let Err(error) = template.apply(&mut None, &mut fields) {
                self.problem = Some(format!("Could not apply the story template. {error}"));
                return;
            }
            for mut field in fields.fields.into_iter().skip(existing_count) {
                let definition = &mut field.definition;
                if plan.fields.iter().any(|other| other.name.trim().eq_ignore_ascii_case(definition.name.trim())) {
                    self.problem = Some(format!("A custom field named “{}” already exists.", definition.name));
                    return;
                }
                definition.story_type = Some(StoryType::Person);
                definition.text_display.wraps = field.paragraph;
                plan.fields.push(field.definition);
            }
            self.commit_plan(plan);
            self.reconcile_project_search_field();
            self.refresh_project_search(true);
            self.status = format!("Applied story template “{}”.", template.name);
            return;
        }
        let Some((timeline, bible)) = plan.timeline_and_bible_mut(self.planning_view.scope) else {
            return;
        };
        let existing_count = timeline
            .as_ref()
            .map_or(0, |timeline| timeline.scenes.len());
        match template.apply(timeline, bible) {
            Ok(()) => {
                let mut document_edits = Vec::new();
                let mut items = None;
                if let Some(timeline) = timeline.as_mut()
                    && timeline.scenes.len() > existing_count
                {
                    let mut candidate = self.project.clone();
                    for scene in &mut timeline.scenes[existing_count..] {
                        let id = candidate.create_timeline_document(
                            scene.title.clone(),
                            scene.description.clone(),
                        );
                        scene.manuscript = Some(id);
                        document_edits.push(super::DocumentEdit::Create(id));
                    }
                    items = Some(candidate.items);
                }
                self.commit_plan_and_documents(plan, items, document_edits);
                self.status = format!("Applied story template “{}”.", template.name);
            }
            Err(error) => {
                self.problem = Some(format!("Could not apply the story template. {error}"))
            }
        }
    }
}

fn person_fields(fields: &[FieldDefinition]) -> StoryBible {
    StoryBible {
        fields: fields.iter().filter(|field| field.story_type == Some(StoryType::Person))
            .map(|definition| BibleField {
                record_kind: RecordKind::Character,
                paragraph: definition.text_display.wraps,
                definition: definition.clone(),
            })
            .collect(),
        ..Default::default()
    }
}

fn template_dialog(title: &str) -> rfd::FileDialog {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter("Story template", &[EXTENSION])
}

fn starter_art(painter: &egui::Painter, rect: Rect, starter: Starter) {
    let point = |x, y| rect.min + vec2(x, y);
    let stroke = |width: f32, color| Stroke::new(width, color);
    let ink = Color32::from_rgb(21, 51, 60);
    let light = Color32::from_rgb(245, 216, 159);
    painter.rect_filled(rect, 8.0, ink);
    match starter {
        Starter::LastFerry => {
            painter.circle_filled(point(59.0, 16.0), 7.0, light);
            painter.add(egui::Shape::convex_polygon(
                [
                    point(16.0, 31.0),
                    point(62.0, 31.0),
                    point(51.0, 42.0),
                    point(26.0, 42.0),
                ]
                .to_vec(),
                Color32::from_rgb(123, 194, 189),
                Stroke::NONE,
            ));
            painter.line_segment([point(37.0, 30.0), point(37.0, 19.0)], stroke(2.0, light));
            painter.line_segment([point(15.0, 47.0), point(65.0, 47.0)], stroke(2.0, light));
        }
        Starter::RippleEffect => {
            for (radius, color) in [
                (21.0, Color32::from_rgb(100, 162, 162)),
                (14.0, Color32::from_rgb(144, 201, 186)),
                (7.0, light),
            ] {
                painter.circle_stroke(point(40.0, 29.0), radius, stroke(2.0, color));
            }
            painter.circle_filled(point(40.0, 29.0), 2.5, light);
        }
        Starter::BorrowedName => {
            for (offset, color) in [
                (Vec2::new(-10.0, -5.0), Color32::from_rgb(123, 194, 189)),
                (Vec2::new(9.0, 5.0), light),
            ] {
                let tag = Rect::from_center_size(rect.center() + offset, vec2(27.0, 22.0));
                painter.rect_filled(tag, 3.0, color);
                let mark = Pos2::new(tag.min.x + 6.0, tag.center().y);
                painter.circle_filled(mark, 2.0, ink);
                painter.line_segment(
                    [mark + vec2(5.0, 0.0), pos2(tag.max.x - 4.0, mark.y)],
                    stroke(1.5, ink),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
