mod management;

use crate::ui_language::tr;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use eframe::egui::{self, Id};
use scribbler::project_templates::{
    self as catalog, Choice, DefaultChoice, Entry, Metadata, Starter,
};
use uuid::Uuid;

use super::{Item, Kind, PROJECT_EXTENSION, Project, ProjectError, Workspace, project_windows};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Template {
    Blank,
    Essay,
    Builtin(Choice),
    Installed {
        choice: Choice,
        path: PathBuf,
        skip_substitution: bool,
    },
    #[cfg(test)]
    File(PathBuf),
}

#[derive(Default)]
pub(super) struct Chooser {
    category: String,
    choice: Option<Choice>,
    entries: Arc<Vec<Entry>>,
    icons: std::collections::BTreeMap<PathBuf, egui::TextureHandle>,
}

impl Chooser {
    fn select_category(&mut self, category: String, entries: &[Entry]) {
        self.category = category;
        let mut available = entries
            .iter()
            .filter(|entry| catalog::eligible(entry, &self.category));
        if !available
            .clone()
            .any(|entry| Some(&entry.choice) == self.choice.as_ref())
        {
            self.choice = available.next().map(|entry| entry.choice.clone());
        }
    }
}

pub(super) enum Dialog {
    Save {
        project: Box<Project>,
        metadata: Metadata,
    },
    Replace {
        path: PathBuf,
        filename: String,
        starter: Box<Starter>,
    },
    Edit {
        path: PathBuf,
        choice: Choice,
        metadata: Metadata,
    },
    Rename {
        old: String,
        new: String,
        entries: Arc<Vec<Entry>>,
    },
    Delete {
        path: PathBuf,
        choice: Choice,
    },
    Import {
        remaining: Vec<PathBuf>,
        source: PathBuf,
        destination: PathBuf,
    },
    Export {
        source: PathBuf,
        tags: String,
        hide_extension: bool,
    },
}

impl Workspace {
    fn template_directory(&self) -> Option<PathBuf> {
        self.preferences_path
            .as_ref()?
            .parent()
            .map(|parent| parent.join("Project Templates"))
    }

    fn templates(&self) -> Vec<Entry> {
        catalog::catalog(
            self.template_directory().as_deref(),
            self.preferences.show_getting_started,
        )
    }

    pub(super) fn open_template_chooser(&mut self) {
        let entries = self.templates();
        let (category, choice) = catalog::initial_selection(
            &entries,
            self.preferences.default_project_template.as_ref(),
        );
        self.template_chooser = Chooser {
            category,
            choice: Some(choice),
            entries: Arc::new(entries),
            ..Default::default()
        };
        self.project_creation = Some(Template::Blank);
    }

    pub(super) fn project_creation_dialog(&mut self, ctx: &egui::Context) {
        let directory = self
            .preferences
            .recent_projects
            .iter()
            .filter_map(|path| path.parent())
            .find(|parent| parent.is_dir())
            .map(Path::to_owned)
            .or_else(|| {
                let home = PathBuf::from(std::env::var_os("HOME")?);
                let documents = home.join("Documents");
                if documents.is_dir() {
                    Some(documents)
                } else {
                    Some(home)
                }
            });
        self.draw_project_creation(ctx, || {
            let mut dialog = rfd::FileDialog::new()
                .add_filter("Scribbler project", &[PROJECT_EXTENSION])
                .set_file_name(format!("Untitled Project.{PROJECT_EXTENSION}"));
            if let Some(directory) = directory {
                dialog = dialog.set_directory(directory);
            }
            dialog.save_file()
        });
    }

    pub(super) fn draw_project_creation(
        &mut self,
        ctx: &egui::Context,
        pick_destination: impl FnOnce() -> Option<PathBuf>,
    ) {
        if self.project_creation.take().is_none() {
            return;
        }
        let entries = self.template_chooser.entries.clone();
        let mut categories: Vec<_> = catalog::CATEGORIES.map(str::to_owned).into();
        let mut custom_categories: Vec<_> = entries
            .iter()
            .map(|entry| &entry.category)
            .filter(|name| {
                name.as_str() != catalog::GETTING_STARTED
                    && !catalog::CATEGORIES.contains(&name.as_str())
            })
            .cloned()
            .collect();
        custom_categories.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
        custom_categories.dedup();
        categories.extend(custom_categories);
        if self.preferences.show_getting_started {
            categories.push(catalog::GETTING_STARTED.into());
        }
        if !categories.contains(&self.template_chooser.category) {
            self.template_chooser
                .select_category("All".into(), &entries);
        }
        let mut selected_entry = None;
        let mut create = false;
        let mut cancel = false;
        let mut set_default = false;
        let mut import = false;
        let mut edit = false;
        let mut delete = false;
        let mut export = false;
        let mut rename = false;
        let mut preference_changed = false;
        let response = egui::Modal::new(Id::new("project template chooser")).show(ctx, |ui| {
            ui.set_min_width(410.0);
            ui.heading(tr("New Project"));
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("template category")
                    .selected_text(&self.template_chooser.category)
                    .show_ui(ui, |ui| {
                        for category in &categories {
                            if ui
                                .selectable_label(
                                    *category == self.template_chooser.category,
                                    category,
                                )
                                .clicked()
                            {
                                self.template_chooser
                                    .select_category(category.clone(), &entries);
                            }
                        }
                    });
                preference_changed = ui
                    .checkbox(
                        &mut self.preferences.show_getting_started,
                        tr("Show Getting Started"),
                    )
                    .changed();
                if preference_changed {
                    let category = if !self.preferences.show_getting_started
                        && self.template_chooser.category == catalog::GETTING_STARTED
                    {
                        "All".into()
                    } else {
                        self.template_chooser.category.clone()
                    };
                    self.template_chooser.select_category(category, &entries);
                }
                rename = ui
                    .add_enabled(
                        !catalog::CATEGORIES.contains(&self.template_chooser.category.as_str())
                            && self.template_chooser.category != catalog::GETTING_STARTED,
                        egui::Button::new(tr("Rename Category…")),
                    )
                    .clicked();
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for entry in entries
                        .iter()
                        .filter(|entry| catalog::eligible(entry, &self.template_chooser.category))
                    {
                        ui.push_id(format!("{:?}", entry.choice), |ui| {
                            ui.horizontal(|ui| {
                                let texture = entry.path.as_ref().and_then(|path| {
                                    if !self.template_chooser.icons.contains_key(path)
                                        && let Some(icon) =
                                            entry.icon.as_deref().and_then(load_icon)
                                    {
                                        let texture = ui.ctx().load_texture(
                                            "project template icon",
                                            icon,
                                            Default::default(),
                                        );
                                        self.template_chooser.icons.insert(path.clone(), texture);
                                    }
                                    self.template_chooser.icons.get(path)
                                });
                                if let Some(texture) = texture {
                                    ui.image((texture.id(), egui::vec2(22.0, 22.0)));
                                } else {
                                    ui.label("▤");
                                }
                                if ui
                                    .selectable_label(
                                        self.template_chooser.choice.as_ref()
                                            == Some(&entry.choice),
                                        &entry.title,
                                    )
                                    .clicked()
                                {
                                    self.template_chooser.choice = Some(entry.choice.clone());
                                }
                            });
                        });
                    }
                });
            selected_entry = entries.iter().find(|entry| {
                self.template_chooser.choice.as_ref() == Some(&entry.choice)
                    && catalog::eligible(entry, &self.template_chooser.category)
            });
            let custom = selected_entry.is_some_and(|entry| entry.path.is_some());
            let getting_started =
                selected_entry.is_some_and(|entry| entry.choice == Choice::Tutorial);
            ui.separator();
            ui.horizontal(|ui| {
                import = ui.button(tr("Import Templates…")).clicked();
                ui.menu_button(tr("Template Actions"), |ui| {
                    set_default = ui
                        .add_enabled(
                            selected_entry.is_some() && !getting_started,
                            egui::Button::new(tr("Set as Default")),
                        )
                        .clicked();
                    edit = ui
                        .add_enabled(custom, egui::Button::new(tr("Edit Info…")))
                        .clicked();
                    export = ui
                        .add_enabled(custom, egui::Button::new(tr("Export Selected Template…")))
                        .clicked();
                    delete = ui
                        .add_enabled(custom, egui::Button::new(tr("Delete Selected Template…")))
                        .clicked();
                    if set_default || edit || export || delete {
                        ui.close();
                    }
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                create = ui
                    .add_enabled(
                        selected_entry.is_some(),
                        egui::Button::new(tr(if getting_started { "Open" } else { "Create…" })),
                    )
                    .clicked();
                cancel = ui.button(tr("Cancel")).clicked();
            });
        });
        if preference_changed {
            self.project_creation = Some(Template::Blank);
            self.refresh_template_chooser();
            self.persist_preferences();
        }
        if cancel || (self.template_dialog.is_none() && response.should_close()) {
            self.project_creation = None;
            return;
        }
        self.project_creation = Some(Template::Blank);
        if import
            && let Some(paths) = rfd::FileDialog::new()
                .add_filter(tr("Project template"), &[catalog::EXTENSION, PROJECT_EXTENSION])
                .pick_files()
        {
            self.import_templates(paths);
        }
        if rename {
            let old = self.template_chooser.category.clone();
            self.template_dialog = Some(Dialog::Rename {
                new: old.clone(),
                old,
                entries: entries.clone(),
            });
        }
        if let Some(entry) = selected_entry {
            if set_default {
                self.preferences.default_project_template = Some(DefaultChoice {
                    choice: entry.choice.clone(),
                    from_all: self.template_chooser.category == "All",
                });
                self.persist_preferences();
            }
            if let Some(path) = &entry.path {
                if edit {
                    match catalog::read(path) {
                        Ok(starter) => {
                            self.template_dialog = Some(Dialog::Edit {
                                path: path.clone(),
                                choice: entry.choice.clone(),
                                metadata: starter.metadata,
                            })
                        }
                        Err(error) => self.template_problem("read the template", error),
                    }
                }
                if export {
                    self.template_dialog = Some(Dialog::Export {
                        source: path.clone(),
                        tags: String::new(),
                        hide_extension: false,
                    });
                }
                if delete {
                    self.template_dialog = Some(Dialog::Delete {
                        path: path.clone(),
                        choice: entry.choice.clone(),
                    });
                }
            }
            if create {
                if entry.choice == Choice::Tutorial {
                    if let Some(window) = &mut self.window {
                        window.tutorial_action = Some(super::help_view::TutorialAction::Open);
                        self.project_creation = None;
                    }
                } else {
                    let skip = ctx.input(|input| input.modifiers.alt);
                    let template = request_for(entry, skip);
                    if self.submit_project_creation(template, pick_destination(), ctx) {
                        self.project_creation = None;
                    }
                }
            }
        }
    }

    fn submit_project_creation(
        &mut self,
        template: Template,
        destination: Option<PathBuf>,
        ctx: &egui::Context,
    ) -> bool {
        let Some(path) = destination else {
            return false;
        };
        let path = if super::is_native_project(&path) {
            path
        } else {
            let mut filename = path.into_os_string();
            filename.push(format!(".{PROJECT_EXTENSION}"));
            PathBuf::from(filename)
        };
        if let Some(window) = &mut self.window {
            window.open = Some(project_windows::OpenProject {
                path,
                template: Some(template),
            });
            ctx.request_repaint();
        } else if self.prepare_project_close() {
            self.create_project(template, path);
        }
        true
    }

    pub(super) fn create_project(&mut self, template: Template, path: PathBuf) {
        match self.write_project_from_template(template, &path) {
            Ok(project) => self.load(project, path),
            Err(error) => self.problem = Some(format!("Could not create the project. {error}")),
        }
    }

    fn write_project_from_template(
        &self,
        template: Template,
        path: &Path,
    ) -> Result<Project, ProjectError> {
        let title = super::title_from_path(path);
        let project = match template {
            Template::Blank => self.new_project(title),
            Template::Essay => {
                let mut project = self.new_project(title);
                let draft = &mut project.items[0];
                draft.children[0].title = "Introduction".into();
                draft.children.push(Item::new("Outline", Kind::Text));
                draft.children.push(Item::new("Conclusion", Kind::Text));
                project
            }
            Template::Builtin(choice) => {
                let mut project = self.new_project(title);
                let text = &mut project.items[0].children[0];
                match choice {
                    Choice::Fiction => text.title = "Opening Scene".into(),
                    Choice::Miscellaneous => text.title = "Entry".into(),
                    Choice::Script => {
                        text.title = "Scene 1".into();
                        text.set_script_mode(true, &Default::default());
                    }
                    _ => return Err(ProjectError::Invalid("unknown built-in project template")),
                }
                project
            }
            Template::Installed {
                path: source,
                choice,
                skip_substitution,
            } => {
                let starter = catalog::read(&source)?;
                if choice != starter.choice(&source) {
                    return Err(ProjectError::Invalid("the selected template changed"));
                }
                let mut project = starter.project;
                project.prepare_template_starter();
                project.title = title;
                if !starter.metadata.starter_styles {
                    project.formatting.styles =
                        self.new_project(project.title.clone()).formatting.styles;
                }
                if !skip_substitution {
                    project.apply_template_substitutions(&self.preferences.author);
                }
                project
            }
            #[cfg(test)]
            Template::File(source) => {
                let mut project = Project::read(source)?;
                project.id = Uuid::new_v4();
                project.title = title;
                project
            }
        };
        project.write_new(path)?;
        Ok(project)
    }
}

fn request_for(entry: &Entry, skip_substitution: bool) -> Template {
    match &entry.choice {
        Choice::Blank => Template::Blank,
        Choice::Essay => Template::Essay,
        choice if entry.path.is_some() => Template::Installed {
            choice: choice.clone(),
            path: entry.path.clone().expect("installed template path"),
            skip_substitution,
        },
        choice => Template::Builtin(choice.clone()),
    }
}

fn load_icon(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut decoder = image::ImageReader::new(io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(32 * 1024 * 1024);
    decoder.limits(limits);
    let pixels = decoder.decode().ok()?.thumbnail(64, 64).to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        pixels.as_raw(),
    ))
}

#[cfg(test)]
mod tests;
