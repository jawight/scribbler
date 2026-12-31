use super::*;

impl Workspace {
    pub(crate) fn begin_save_template(&mut self) {
        if (self.path.is_none() || self.dirty()) && !self.save(false) {
            return;
        }
        let Some(path) = self.path.as_ref() else {
            return;
        };
        match Project::read(path) {
            Ok(mut project) => {
                project.prepare_template_starter();
                let metadata = Metadata {
                    title: project.title.clone(),
                    ..Default::default()
                };
                self.template_dialog = Some(Dialog::Save {
                    project: Box::new(project),
                    metadata,
                });
            }
            Err(error) => self.template_problem("read the saved project", error),
        }
    }

    pub(super) fn template_problem(&mut self, action: &str, error: impl std::fmt::Display) {
        self.problem = Some(format!("Could not {action}. {error}"));
    }

    pub(super) fn import_templates(&mut self, mut remaining: Vec<PathBuf>) {
        let Some(directory) = self.template_directory() else {
            self.template_problem("import templates", "The template folder is unavailable.");
            return;
        };
        let mut failures = Vec::new();
        remaining.reverse();
        while let Some(source) = remaining.pop() {
            let checked = catalog::read_with_bytes(&source);
            let result = checked.and_then(|(_, bytes)| {
                let filename = source
                    .file_name()
                    .ok_or_else(|| io::Error::other("Missing filename."))?;
                let destination = directory.join(filename);
                let result = catalog::publish_bytes(&destination, &bytes, false);
                if result
                    .as_ref()
                    .is_err_and(|error| error.kind() == io::ErrorKind::AlreadyExists)
                {
                    remaining.reverse();
                    self.template_dialog = Some(Dialog::Import {
                        remaining: std::mem::take(&mut remaining),
                        source: source.clone(),
                        destination,
                    });
                }
                result
            });
            match result {
                Err(error)
                    if self.template_dialog.is_some()
                        && error.kind() == io::ErrorKind::AlreadyExists =>
                {
                    break;
                }
                Err(error) => failures.push(format!("{} ({error})", source.display())),
                Ok(()) => {}
            }
        }
        if !failures.is_empty() {
            self.template_problem("import some templates", failures.join(", "));
        }
        self.refresh_template_chooser();
    }

    pub(crate) fn draw_template_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.template_dialog.take() else {
            return;
        };
        let mut action = 0;
        let response = egui::Modal::new(Id::new("manage project templates")).show(ctx, |ui| {
            ui.set_min_width(340.0);
            match &mut dialog {
                Dialog::Save { metadata, .. } => {
                    ui.heading("Save as Template");
                    ui.label(
                        "Review the project for personal information before sharing this template.",
                    );
                    metadata_fields(ui, metadata);
                    action = dialog_buttons(ui, "Save", None);
                }
                Dialog::Edit { metadata, .. } => {
                    ui.heading("Edit Template Info");
                    metadata_fields(ui, metadata);
                    action = dialog_buttons(ui, "Save", None);
                }
                Dialog::Replace { path, .. } => {
                    ui.heading("A template with that filename exists");
                    ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                    action = dialog_buttons(ui, "Replace", Some("Keep Both"));
                }
                Dialog::Rename { old, new, .. } => {
                    ui.heading("Rename Category");
                    ui.label(old.as_str());
                    ui.text_edit_singleline(new);
                    action = dialog_buttons(ui, "Rename", None);
                }
                Dialog::Delete { path, .. } => {
                    ui.heading("Delete Template?");
                    ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                    ui.label("This deletion is irreversible.");
                    action = dialog_buttons(ui, "Delete", None);
                }
                Dialog::Import { source, .. } => {
                    ui.heading("A template with that filename exists");
                    ui.label(source.file_name().unwrap_or_default().to_string_lossy());
                    action = dialog_buttons(ui, "Overwrite", Some("Skip"));
                }
                Dialog::Export {
                    tags,
                    hide_extension,
                    ..
                } => {
                    ui.heading("Export Selected Template");
                    #[cfg(target_os = "macos")]
                    {
                        ui.horizontal(|ui| {
                            ui.label("Finder tags, separated by commas");
                            ui.text_edit_singleline(tags);
                        });
                        ui.checkbox(hide_extension, "Hide extension");
                    }
                    #[cfg(not(target_os = "macos"))]
                    let _ = (tags, hide_extension);
                    action = dialog_buttons(ui, "Choose Destination…", None);
                }
            }
        });
        if action == 0 && !response.should_close() {
            self.template_dialog = Some(dialog);
        } else if matches!(action, 1 | 2) {
            self.apply_template_action(dialog, action);
        }
    }

    pub(super) fn apply_template_action(&mut self, dialog: Dialog, action: u8) {
        match dialog {
            Dialog::Save {
                project,
                mut metadata,
            } => {
                let result = (|| {
                    let filename = catalog::update_metadata(&mut metadata)?;
                    let directory = self
                        .template_directory()
                        .ok_or_else(|| io::Error::other("The template folder is unavailable."))?;
                    let path = catalog::native_path(&directory, &filename);
                    let starter = Starter {
                        id: Uuid::new_v4(),
                        metadata: metadata.clone(),
                        project: (*project).clone(),
                    };
                    match catalog::publish(&path, &starter, false) {
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                            self.template_dialog = Some(Dialog::Replace {
                                path,
                                filename,
                                starter: Box::new(starter),
                            });
                            Ok(())
                        }
                        result => result,
                    }
                })();
                if let Err(error) = result {
                    self.template_problem("save the template", error);
                    self.template_dialog = Some(Dialog::Save { project, metadata });
                }
            }
            Dialog::Replace {
                path,
                filename,
                mut starter,
            } => {
                let result = if action == 2 {
                    catalog::keep_both(
                        path.parent().expect("template directory"),
                        &filename,
                        &mut starter,
                    )
                    .map(|_| ())
                } else {
                    catalog::publish(&path, &starter, true)
                };
                if let Err(error) = result {
                    self.template_problem("save the template", error);
                }
            }
            Dialog::Edit {
                path,
                choice,
                metadata,
            } => match catalog::edit(&path, metadata.clone()) {
                Ok(destination) => {
                    let Choice::Custom(id, _) = &choice else {
                        return;
                    };
                    let updated = Choice::Custom(
                        *id,
                        destination
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into(),
                    );
                    if let Some(default) = &mut self.preferences.default_project_template
                        && default.choice == choice
                    {
                        default.choice = updated.clone();
                        self.persist_preferences();
                    }
                    self.template_chooser.choice = Some(updated);
                    if self.template_chooser.category != "All"
                        && let Ok(category) = catalog::normalize_category(&metadata.category)
                    {
                        self.template_chooser.category = category;
                    }
                }
                Err(error) => {
                    self.template_problem("update the template", error);
                    self.template_dialog = Some(Dialog::Edit {
                        path,
                        choice,
                        metadata,
                    });
                }
            },
            Dialog::Rename { old, new, entries } => {
                match catalog::rename_category(&entries, &old, &new) {
                    Ok(category) => self.template_chooser.category = category,
                    Err(error) => {
                        if let Ok(category) = catalog::normalize_category(&new)
                            && self
                                .templates()
                                .iter()
                                .any(|entry| entry.category == category)
                        {
                            self.template_chooser.category = category;
                        }
                        self.template_problem("rename the category", error);
                    }
                }
            }
            Dialog::Delete { path, choice } => {
                if let Err(error) =
                    check_selection(&path, &choice).and_then(|_| fs::remove_file(path))
                {
                    self.template_problem("delete the template", error);
                }
            }
            Dialog::Import {
                remaining,
                source,
                destination,
            } => {
                let result = if action == 1 {
                    catalog::read_with_bytes(&source)
                        .and_then(|(_, bytes)| catalog::publish_bytes(&destination, &bytes, true))
                } else {
                    Ok(())
                };
                self.import_templates(remaining);
                if let Err(error) = result {
                    self.template_problem("overwrite the template", error);
                }
            }
            Dialog::Export {
                source,
                tags,
                hide_extension,
            } => {
                let filename = source.file_name().unwrap_or_default().to_string_lossy();
                let extension = source
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or(catalog::EXTENSION);
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(filename.as_ref())
                    .add_filter("Project template", &[extension])
                    .save_file()
                {
                    let path = crate::with_extension(path, extension);
                    if let Err(error) = export_template(&source, &path, &tags, hide_extension) {
                        self.template_problem("export the template", error);
                    }
                }
            }
        }
        self.refresh_template_chooser();
    }

    pub(super) fn refresh_template_chooser(&mut self) {
        if self.project_creation.is_some() {
            let entries = self.templates();
            let category = &self.template_chooser.category;
            let category = if catalog::CATEGORIES.contains(&category.as_str())
                || entries.iter().any(|entry| &entry.category == category)
            {
                category.clone()
            } else {
                "All".into()
            };
            self.template_chooser.select_category(category, &entries);
            self.template_chooser.entries = Arc::new(entries);
            self.template_chooser.icons.clear();
        }
    }
}

fn check_selection(path: &Path, choice: &Choice) -> io::Result<()> {
    if &catalog::read(path)?.choice(path) == choice {
        Ok(())
    } else {
        Err(io::Error::other(
            "The template changed after it was selected.",
        ))
    }
}

fn dialog_buttons(ui: &mut egui::Ui, primary: &str, secondary: Option<&str>) -> u8 {
    ui.horizontal(|ui| {
        if ui.button("Cancel").clicked() {
            3
        } else if secondary.is_some_and(|label| ui.button(label).clicked()) {
            2
        } else if ui.button(primary).clicked() {
            1
        } else {
            0
        }
    })
    .inner
}

fn metadata_fields(ui: &mut egui::Ui, metadata: &mut Metadata) {
    egui::Grid::new("project template metadata").show(ui, |ui| {
        ui.label("Title");
        ui.text_edit_singleline(&mut metadata.title);
        ui.end_row();
        ui.label("Category");
        ui.text_edit_singleline(&mut metadata.category);
        ui.end_row();
    });
    ui.checkbox(
        &mut metadata.starter_styles,
        "Use template styles in new projects",
    );
    ui.horizontal(|ui| {
        if ui.button("Choose Icon…").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Image", &["png", "jpg", "jpeg"])
                .pick_file()
        {
            match fs::read(path) {
                Ok(bytes) if load_icon(&bytes).is_some() => metadata.icon = Some(bytes),
                _ => {
                    ui.label("Could not read that image.");
                }
            }
        }
        if ui
            .add_enabled(metadata.icon.is_some(), egui::Button::new("Remove Icon"))
            .clicked()
        {
            metadata.icon = None;
        }
    });
}

pub(super) fn export_template(
    source: &Path,
    destination: &Path,
    tags: &str,
    hide_extension: bool,
) -> io::Result<()> {
    if fs::canonicalize(destination)
        .ok()
        .is_some_and(|path| fs::canonicalize(source).ok() == Some(path))
    {
        return Err(io::Error::other("Choose a separate destination."));
    }
    if !source
        .extension()
        .zip(destination.extension())
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    {
        return Err(io::Error::other("Keep the template file extension."));
    }
    let (_, bytes) = catalog::read_with_bytes(source)?;
    catalog::publish_with(destination, &bytes, true, |stage| {
        apply_export_options(stage, tags, hide_extension)
    })
}

#[cfg(not(target_os = "macos"))]
fn apply_export_options(_: &Path, _: &str, _: bool) -> io::Result<()> {
    Ok(())
}

#[cfg(target_os = "macos")]
fn apply_export_options(path: &Path, tags: &str, hide_extension: bool) -> io::Result<()> {
    use objc2_foundation::{
        NSArray, NSNumber, NSString, NSURL, NSURLHasHiddenExtensionKey, NSURLTagNamesKey,
    };
    let path = NSString::from_str(
        path.to_str()
            .ok_or_else(|| io::Error::other("Invalid destination path."))?,
    );
    let url = NSURL::fileURLWithPath(&path);
    let tags: Vec<_> = tags
        .split(',')
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(NSString::from_str)
        .collect();
    if !tags.is_empty() {
        let values = NSArray::from_retained_slice(&tags);
        unsafe { url.setResourceValue_forKey_error(Some(&values), NSURLTagNamesKey) }
            .map_err(|error| io::Error::other(error.to_string()))?;
    }
    if hide_extension {
        unsafe {
            url.setResourceValue_forKey_error(
                Some(&NSNumber::new_bool(true)),
                NSURLHasHiddenExtensionKey,
            )
        }
        .map_err(|error| io::Error::other(error.to_string()))?;
    }
    Ok(())
}
