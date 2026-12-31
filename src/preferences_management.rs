use crate::ui_language::tr;
use super::{Preferences, Workspace};
use eframe::egui;
use scribbler::preferences::SettingsSnapshot;
use std::{io, path::Path};

pub(super) enum SettingsPrompt {
    Name(String),
    Replace(String),
    Delete(String),
    Defaults,
}

enum SettingsAction {
    Save(String),
    Load(String),
    Delete(String),
    Import,
    Export,
    Defaults,
}

impl Workspace {
    pub(super) fn settings_management_controls(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.menu_button(tr("Manage Settings"), |ui| {
                if ui.button(tr("Save as Preset…")).clicked() {
                    self.settings_prompt = Some(SettingsPrompt::Name(String::new()));
                    ui.close();
                }
                ui.add_enabled_ui(!self.preferences.settings_presets.is_empty(), |ui| {
                    ui.menu_button(tr("Load Preset"), |ui| {
                        for name in self.preferences.settings_presets.keys() {
                            if ui.button(name).clicked() {
                                action = Some(SettingsAction::Load(name.clone()));
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button(tr("Delete Preset"), |ui| {
                        for name in self.preferences.settings_presets.keys() {
                            if ui.button(name).clicked() {
                                self.settings_prompt = Some(SettingsPrompt::Delete(name.clone()));
                                ui.close();
                            }
                        }
                    });
                });
                ui.separator();
                if ui.button(tr("Save Settings to File…")).clicked() {
                    action = Some(SettingsAction::Export);
                    ui.close();
                }
                if ui.button(tr("Load Settings from File…")).clicked() {
                    action = Some(SettingsAction::Import);
                    ui.close();
                }
            });
            self.theme_management_menu(ui);
            if ui.button("Defaults…").clicked() {
                self.settings_prompt = Some(SettingsPrompt::Defaults);
            }
        });
        if let Some(action) = action {
            self.run_settings_action(action, ui.ctx());
        }
    }

    pub(super) fn settings_management_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut prompt) = self.settings_prompt.take() else {
            return;
        };
        let mut accepted = false;
        let mut canceled = false;
        let modal = egui::Modal::new(egui::Id::new("application settings confirmation")).show(
            ctx,
            |ui| {
                match &mut prompt {
                    SettingsPrompt::Name(name) => {
                        ui.heading("Save Settings Preset");
                        ui.label("Preset name");
                        ui.text_edit_singleline(name);
                    }
                    SettingsPrompt::Replace(name) => {
                        ui.heading("Replace Settings Preset?");
                        ui.label(format!("Replace the saved settings in “{name}”?"));
                    }
                    SettingsPrompt::Delete(name) => {
                        ui.heading("Delete Settings Preset?");
                        ui.label(format!("Permanently delete “{name}”?"));
                    }
                    SettingsPrompt::Defaults => {
                        ui.heading(tr("Restore Application Defaults?"));
                        ui.label("Application settings will return to their default values. This cannot be undone.");
                    }
                }
                let (no, yes) = match prompt {
                    SettingsPrompt::Name(_) => ("Cancel", "Save"),
                    SettingsPrompt::Replace(_) => ("Cancel", "Replace"),
                    SettingsPrompt::Delete(_) => ("Cancel", "Delete"),
                    SettingsPrompt::Defaults => ("No", "Yes"),
                };
                ui.horizontal(|ui| {
                    canceled = ui.button(no).clicked();
                    let valid = !matches!(&prompt, SettingsPrompt::Name(name) if name.trim().is_empty());
                    accepted = ui.add_enabled(valid, egui::Button::new(yes)).clicked();
                });
            },
        );
        if accepted {
            let action = match prompt {
                SettingsPrompt::Name(name) => {
                    let name = name.trim().to_owned();
                    if self.preferences.settings_presets.contains_key(&name) {
                        self.settings_prompt = Some(SettingsPrompt::Replace(name));
                        return;
                    }
                    SettingsAction::Save(name)
                }
                SettingsPrompt::Replace(name) => SettingsAction::Save(name),
                SettingsPrompt::Delete(name) => SettingsAction::Delete(name),
                SettingsPrompt::Defaults => SettingsAction::Defaults,
            };
            self.run_settings_action(action, ctx);
        } else if !canceled && !modal.should_close() {
            self.settings_prompt = Some(prompt);
        }
    }

    fn run_settings_action(&mut self, action: SettingsAction, ctx: &egui::Context) {
        if let Err(error) = self.change_settings(action, ctx) {
            self.problem = Some(format!(
                "Could not complete the settings operation. {error}"
            ));
        }
    }

    fn change_settings(&mut self, action: SettingsAction, ctx: &egui::Context) -> io::Result<()> {
        let preferences = match action {
            SettingsAction::Save(name) => {
                let snapshot = SettingsSnapshot::current(&self.preferences)?;
                let mut updated = self.preferences.clone();
                updated.settings_presets.insert(name, snapshot);
                updated
            }
            SettingsAction::Load(name) => {
                let Some(snapshot) = self.preferences.settings_presets.get(&name) else {
                    return Ok(());
                };
                snapshot.applied_to(&self.preferences)?
            }
            SettingsAction::Delete(name) => {
                let mut updated = self.preferences.clone();
                updated.settings_presets.remove(&name);
                updated
            }
            SettingsAction::Import => {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("Scribbler Settings", &["prefs"])
                    .pick_file()
                else {
                    return Ok(());
                };
                SettingsSnapshot::read(&path)?.applied_to(&self.preferences)?
            }
            SettingsAction::Export => {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("Scribbler Settings", &["prefs"])
                    .set_file_name("Preferences.prefs")
                    .save_file()
                else {
                    return Ok(());
                };
                let path = if path.extension().is_none() {
                    path.with_extension("prefs")
                } else {
                    path
                };
                return self.export_settings(&path);
            }
            SettingsAction::Defaults => {
                let mut defaults = Preferences::default();
                if let Some(path) = &self.preferences_path {
                    defaults.backup = Some(super::backup_view::default_backup_config(path)?);
                }
                SettingsSnapshot::current(&defaults)?.applied_to(&self.preferences)?
            }
        };
        self.commit_managed_preferences(preferences, ctx)
    }

    fn export_settings(&self, path: &Path) -> io::Result<()> {
        self.ensure_settings_export_destination(path)?;
        SettingsSnapshot::current(&self.preferences)?.write(path)
    }

    pub(super) fn ensure_settings_export_destination(&self, path: &Path) -> io::Result<()> {
        if self.preferences_path.as_ref().is_some_and(|profile| {
            profile == path
                || profile
                    .canonicalize()
                    .is_ok_and(|profile| path.canonicalize().is_ok_and(|path| path == profile))
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Choose a destination other than the active preferences file.",
            ));
        }
        Ok(())
    }

    pub(super) fn commit_managed_preferences(
        &mut self,
        preferences: Preferences,
        ctx: &egui::Context,
    ) -> io::Result<()> {
        let path = self
            .preferences_path
            .as_ref()
            .filter(|_| self.preferences_readable)
            .ok_or_else(|| io::Error::other("The active preferences file is unavailable."))?;
        preferences.write(path)?;
        let appearance_changed = preferences.dark_appearance != self.preferences.dark_appearance;
        let page_appearance_changed = preferences.page_view != self.preferences.page_view;
        self.preferences = preferences;
        self.load_project_search_preference();
        if appearance_changed {
            self.apply_appearance(ctx);
        }
        if appearance_changed || page_appearance_changed {
            self.reference_panels.repaint(ctx);
        }
        ctx.request_repaint();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct Profile {
        directory: PathBuf,
        workspace: Workspace,
        context: egui::Context,
    }

    impl Profile {
        fn new() -> Self {
            let directory = std::env::temp_dir().join(format!(
                "scribbler-managed-settings-{}",
                uuid::Uuid::new_v4()
            ));
            fs::create_dir(&directory).unwrap();
            let mut workspace = Workspace::blank();
            workspace.preferences_path = Some(directory.join("preferences.json"));
            Self {
                directory,
                workspace,
                context: egui::Context::default(),
            }
        }

        fn change(&mut self, action: SettingsAction) -> io::Result<()> {
            self.workspace.change_settings(action, &self.context)
        }

        fn loaded(&self) -> Preferences {
            Preferences::read(self.workspace.preferences_path.as_deref().unwrap()).unwrap()
        }
    }

    impl Drop for Profile {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.directory).unwrap();
        }
    }

    #[test]
    fn managed_settings_named_snapshots_load_replace_delete_and_persist() {
        let mut profile = Profile::new();
        let morning = "Morning".to_owned();
        let evening = "Evening".to_owned();
        profile
            .change(SettingsAction::Save(morning.clone()))
            .unwrap();
        profile.workspace.preferences.dark_appearance = true;
        profile.workspace.preferences.autosave_seconds = 17;
        profile.workspace.preferences.recent_projects = vec![PathBuf::from("Project A")];
        profile
            .change(SettingsAction::Save(evening.clone()))
            .unwrap();
        profile.workspace.preferences = profile.loaded();
        profile
            .change(SettingsAction::Load(morning.clone()))
            .unwrap();
        assert!(!profile.workspace.preferences.dark_appearance);
        assert_eq!(profile.workspace.preferences.autosave_seconds, 2);
        assert_eq!(
            profile.workspace.preferences.recent_projects,
            [PathBuf::from("Project A")]
        );

        profile.workspace.preferences.dark_appearance = true;
        profile.workspace.preferences.autosave_seconds = 9;
        profile
            .change(SettingsAction::Save(morning.clone()))
            .unwrap();
        profile
            .change(SettingsAction::Load(evening.clone()))
            .unwrap();
        assert_eq!(profile.workspace.preferences.autosave_seconds, 17);
        profile
            .change(SettingsAction::Load(morning.clone()))
            .unwrap();
        assert_eq!(profile.workspace.preferences.autosave_seconds, 9);

        profile.change(SettingsAction::Delete(morning)).unwrap();
        assert_eq!(
            profile.loaded().settings_presets.keys().collect::<Vec<_>>(),
            [&evening]
        );
    }

    #[test]
    fn managed_settings_defaults_and_roundtrip_preserve_profile_state() {
        let mut profile = Profile::new();
        profile.workspace.preferences.dark_appearance = true;
        profile.workspace.preferences.autosave_seconds = 17;
        profile.workspace.preferences.correct_spelling_as_you_type = Some(true);
        profile.workspace.preferences.suppress_draft_media_warning = true;
        profile.workspace.preferences.project_replace.skip_warning = true;
        profile.workspace.preferences.scratch = "Existing notes".to_owned();
        profile.change(SettingsAction::Save("Work".into())).unwrap();
        let original = profile.workspace.preferences.clone();
        let portable = profile.directory.join("Profile.prefs");
        profile.workspace.export_settings(&portable).unwrap();
        profile.change(SettingsAction::Defaults).unwrap();
        let defaults = profile.loaded();
        assert!(!defaults.dark_appearance);
        assert_eq!(defaults.autosave_seconds, 2);
        assert_eq!(defaults.correct_spelling_as_you_type, None);
        assert!(defaults.suppress_draft_media_warning);
        assert!(defaults.project_replace.skip_warning);
        assert_eq!(defaults.scratch, original.scratch);
        assert_eq!(defaults.settings_presets, original.settings_presets);

        let mut changed = defaults;
        changed.page_view.background = Some([12, 34, 56]);
        changed.compile_viewers.insert(
            scribbler::compile::CompileFormat::PlainText,
            PathBuf::from("Changed Viewer.app"),
        );
        let imported = SettingsSnapshot::read(&portable)
            .unwrap()
            .applied_to(&changed)
            .unwrap();
        assert_eq!(imported, original);
    }

    #[test]
    fn managed_settings_partial_and_invalid_files_preserve_other_values() {
        let mut profile = Profile::new();
        profile.workspace.preferences.dark_appearance = true;
        profile.workspace.preferences.autosave_seconds = 17;
        profile.workspace.preferences.page_view.new_project.enabled = true;
        profile.workspace.preferences.page_view.background = Some([12, 34, 56]);
        let portable = profile.directory.join("Profile.prefs");
        profile.workspace.export_settings(&portable).unwrap();
        let original = fs::read(&portable).unwrap();
        let malformed = profile.directory.join("Malformed.prefs");
        fs::write(&malformed, "not a property list").unwrap();
        assert!(SettingsSnapshot::read(&malformed).is_err());
        plist::Value::Array(Vec::new())
            .to_file_xml(&malformed)
            .unwrap();
        assert!(SettingsSnapshot::read(&malformed).is_err());

        let partial = profile.directory.join("Partial.prefs");
        let mut value = plist::Dictionary::new();
        value.insert("dark_appearance".to_owned(), plist::Value::Boolean(false));
        let mut new_project = plist::Dictionary::new();
        new_project.insert("facing".to_owned(), plist::Value::Boolean(true));
        let mut page = plist::Dictionary::new();
        page.insert(
            "new_project".to_owned(),
            plist::Value::Dictionary(new_project),
        );
        value.insert("page_view".to_owned(), plist::Value::Dictionary(page));
        plist::Value::Dictionary(value.clone())
            .to_file_xml(&partial)
            .unwrap();
        let applied = SettingsSnapshot::read(&partial)
            .unwrap()
            .applied_to(&profile.workspace.preferences)
            .unwrap();
        assert!(!applied.dark_appearance);
        assert_eq!(applied.autosave_seconds, 17);
        assert!(applied.page_view.new_project.enabled);
        assert!(applied.page_view.new_project.facing);
        assert_eq!(applied.page_view.background, Some([12, 34, 56]));
        value.insert(
            "autosave_seconds".to_owned(),
            plist::Value::String("wrong type".into()),
        );
        plist::Value::Dictionary(value)
            .to_file_xml(&partial)
            .unwrap();
        assert!(
            SettingsSnapshot::read(&partial)
                .unwrap()
                .applied_to(&profile.workspace.preferences)
                .is_err()
        );
        profile.workspace.export_settings(&portable).unwrap();
        assert_eq!(fs::read(&portable).unwrap(), original);
    }

    #[test]
    fn managed_settings_failed_write_keeps_current_values_and_presets() {
        let mut profile = Profile::new();
        profile
            .change(SettingsAction::Save("Morning".into()))
            .unwrap();
        profile.workspace.preferences.dark_appearance = true;
        let original = profile.workspace.preferences.clone();
        let unavailable = profile.directory.join("Unavailable");
        fs::create_dir(&unavailable).unwrap();
        profile.workspace.preferences_path = Some(unavailable);
        assert!(
            profile
                .change(SettingsAction::Load("Morning".into()))
                .is_err()
        );
        assert_eq!(profile.workspace.preferences, original);
        assert!(
            profile
                .change(SettingsAction::Delete("Morning".into()))
                .is_err()
        );
        assert_eq!(profile.workspace.preferences, original);
    }
}
