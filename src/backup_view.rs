use crate::ui_language::tr;
use std::path::{Path, PathBuf};

use eframe::egui;
use scribbler::{
    backup::{self, BackupConfig, BackupEntry, BackupError, BackupTrigger, Compression},
    project::Project,
};

use super::{PROJECT_EXTENSION, Workspace};

#[derive(Clone, Copy)]
pub(super) enum BackupCommand {
    ToDestination,
    Now,
    All,
    Recover,
}

impl BackupCommand {
    #[cfg(target_os = "macos")]
    pub(super) const ALL: [Self; 4] = [Self::ToDestination, Self::Now, Self::All, Self::Recover];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::ToDestination => "Back Up To…",
            Self::Now => "Back Up Now",
            Self::All => "Back Up All Projects Now",
            Self::Recover => "Recover Backup…",
        }
    }
}

pub(super) struct LocationError {
    path: PathBuf,
    trigger: BackupTrigger,
    message: String,
}

impl Workspace {
    pub(super) fn backup_command_available(&self, command: BackupCommand) -> bool {
        match command {
            BackupCommand::Recover => true,
            BackupCommand::All => {
                self.path.is_some()
                    || self
                        .window
                        .as_ref()
                        .is_some_and(|window| window.other_projects)
            }
            BackupCommand::ToDestination | BackupCommand::Now => self.path.is_some(),
        }
    }

    pub(super) fn run_backup_command(&mut self, command: BackupCommand) {
        if !self.backup_command_available(command) {
            return;
        }
        match command {
            BackupCommand::ToDestination => self.backup_to_zip = Some(false),
            BackupCommand::All if let Some(window) = &mut self.window => window.back_up_all = true,
            BackupCommand::Now | BackupCommand::All => {
                self.back_up_now();
            }
            BackupCommand::Recover => self.open_recovery(None),
        }
    }

    pub(super) fn automatic_backups_enabled(&self) -> bool {
        self.preferences.backup.is_some() && !self.preferences.automatic_backups_disabled
    }

    pub(super) fn backup_preferences(&mut self, ui: &mut egui::Ui) -> bool {
        let mut header = egui::CollapsingHeader::new(tr("Backup")).id_salt("Backup");
        let scroll = ui
            .ctx()
            .data_mut(|data| data.remove_temp::<bool>(egui::Id::new("show Backup preferences")))
            .unwrap_or(false);
        if scroll {
            header = header.open(Some(true));
        }
        let section = header.show(ui, |ui| self.backup_controls(ui));
        if scroll {
            section
                .header_response
                .scroll_to_me(Some(egui::Align::Center));
        }
        section.body_returned.unwrap_or(false)
    }

    fn backup_controls(&mut self, ui: &mut egui::Ui) -> bool {
        let mut enabled = self.automatic_backups_enabled();
        let mut changed = ui
            .checkbox(&mut enabled, tr("Enable automatic backups"))
            .changed();
        if changed {
            if enabled && self.preferences.backup.is_none() {
                let preferences = self
                    .preferences_path
                    .clone()
                    .or_else(scribbler::preferences::Preferences::local_path);
                match preferences {
                    Some(path) => match default_backup_config(&path) {
                        Ok(config) => self.preferences.backup = Some(config),
                        Err(error) => {
                            self.problem =
                                Some(format!("{} {error}", tr("Could not create the backup folder.")));
                        }
                    },
                    None => {
                        self.problem =
                            Some(tr("Choose a backup folder to enable automatic backups.").into());
                    }
                }
            }
            self.preferences.automatic_backups_disabled = !enabled;
        }
        if ui.button(tr("Choose Backup Folder…")).clicked()
            && let Some(destination) = rfd::FileDialog::new().pick_folder()
        {
            if let Some(config) = &mut self.preferences.backup {
                config.destination = destination;
            } else {
                self.preferences.backup = Some(standard_config(destination));
            }
            changed = true;
        }

        let enabled = self.automatic_backups_enabled();
        if let Some(config) = self.preferences.backup.as_mut() {
            ui.label(config.destination.to_string_lossy());
            ui.add_enabled_ui(enabled, |ui| {
                changed |= ui
                    .checkbox(&mut config.on_open, tr("Back up on open"))
                    .changed();
                changed |= ui
                    .checkbox(&mut config.on_close, tr("Back up on close"))
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut self.preferences.backup_on_manual_save,
                        tr("Back up with each manual save"),
                    )
                    .changed();
            });
            let mut zip = config.compression == Compression::Zip;
            if ui.checkbox(&mut zip, tr("Compress backups")).changed() {
                config.compression = if zip {
                    Compression::Zip
                } else {
                    Compression::None
                };
                changed = true;
            }
            changed |= ui
                .checkbox(&mut config.dated_names, tr("Use dated backup names"))
                .changed();
            let mut keep = config.retention.is_some() && !config.retention_disabled;
            if ui.checkbox(&mut keep, tr("Limit backups to keep")).changed() {
                config.retention_disabled = !keep;
                if keep {
                    config.retention.get_or_insert(5);
                }
                changed = true;
            }
            ui.add_enabled_ui(keep, |ui| {
                let mut retention = config.retention.unwrap_or(5);
                egui::ComboBox::from_id_salt("managed backup retention")
                    .selected_text(tr("{count} backups").replace("{count}", &retention.to_string()))
                    .show_ui(ui, |ui| {
                        for choice in [3, 5, 10, 25] {
                            changed |= ui
                                .selectable_value(
                                    &mut retention,
                                    choice,
                                    tr("{count} backups").replace("{count}", &choice.to_string()),
                                )
                                .changed();
                        }
                    });
                if keep {
                    config.retention = Some(retention);
                }
            });
        }
        changed
    }

    pub(super) fn show_backup_preferences(&mut self, ctx: &egui::Context) {
        ctx.data_mut(|data| {
            data.insert_temp(egui::Id::new("show Backup preferences"), true);
        });
        self.show_preferences = true;
    }

    pub(super) fn effective_backup_folder(&self, path: &Path) -> PathBuf {
        self.backup_folder(&self.project, path)
    }

    fn backup_folder(&self, project: &Project, path: &Path) -> PathBuf {
        let default = self
            .preferences
            .backup
            .as_ref()
            .map(|config| config.destination.clone())
            .unwrap_or_else(|| path.with_file_name("Scribbler Backups"));
        let folder = project.backup_settings.effective_folder(&default);
        folder.canonicalize().unwrap_or_else(|_| folder.to_owned())
    }

    fn run_backup(
        &self,
        project: &Project,
        path: &Path,
        trigger: BackupTrigger,
    ) -> Result<Option<BackupEntry>, BackupError> {
        if trigger != BackupTrigger::Manual
            && (!self.automatic_backups_enabled() || project.backup_settings.excluded)
        {
            return Ok(None);
        }
        if trigger == BackupTrigger::ManualSave && !self.preferences.backup_on_manual_save {
            return Ok(None);
        }
        let destination = self.backup_folder(project, path);
        let mut config = self
            .preferences
            .backup
            .clone()
            .unwrap_or_else(|| standard_config(destination.clone()));
        config.destination = destination;
        if self.preferences.backup.is_some() || config.destination.is_dir() {
            backup::backup_project_to_existing_folder(&config, trigger, project.id, path)
        } else {
            backup::backup_project(&config, trigger, project.id, path)
        }
    }

    pub(super) fn backup_on_open(&mut self, project: &Project, path: &Path) -> bool {
        match self.run_backup(project, path, BackupTrigger::Open) {
            Ok(_) => true,
            Err(error) => {
                self.problem = Some(format!("{} {error}", tr("Could not create backup.")));
                false
            }
        }
    }

    pub(super) fn back_up_now(&mut self) -> bool {
        if (!self.dirty() || self.save(false)) && self.backup_current(BackupTrigger::Manual) {
            self.status = tr("Backup saved.").into();
            true
        } else {
            false
        }
    }

    pub(super) fn backup_current(&mut self, trigger: BackupTrigger) -> bool {
        let Some(path) = self.path.clone() else {
            return true;
        };
        let result = self.run_backup(&self.project, &path, trigger);
        match result {
            Ok(Some(_)) => {
                if matches!(trigger, BackupTrigger::ManualSave | BackupTrigger::Manual) {
                    self.close_backup_suppressed = !self.dirty();
                }
                true
            }
            Ok(None) => true,
            Err(error @ BackupError::DestinationUnavailable(..)) => {
                self.backup_location_error = Some(LocationError {
                    path,
                    trigger,
                    message: error.to_string(),
                });
                false
            }
            Err(error) => {
                self.problem = Some(format!("{} {error}", tr("Could not create backup.")));
                false
            }
        }
    }

    pub(super) fn backup_to_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut zip) = self.backup_to_zip else {
            return;
        };
        let mut choose = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::new("Backup destination")).show(ctx, |ui| {
            ui.heading(tr("Back Up To"));
            ui.label(tr("Save a copy and continue working in the current project."));
            ui.checkbox(&mut zip, tr("Backup as ZIP file"));
            ui.horizontal(|ui| {
                choose = ui.button(tr("Choose Destination…")).clicked();
                cancel = ui.button(tr("Cancel")).clicked();
            });
        });
        if choose {
            self.backup_to_zip = None;
            self.choose_backup_destination(if zip {
                Compression::Zip
            } else {
                Compression::None
            });
        } else if cancel || response.should_close() {
            self.backup_to_zip = None;
        } else {
            self.backup_to_zip = Some(zip);
        }
    }

    fn choose_backup_destination(&mut self, compression: Compression) {
        let Some(source) = &self.path else {
            return;
        };
        let extension = match compression {
            Compression::None => PROJECT_EXTENSION,
            Compression::Zip => "zip",
        };
        let name = source.file_stem().unwrap_or_default().to_string_lossy();
        let timestamp = time::OffsetDateTime::now_utc()
            .format(time::macros::format_description!(
                "[year]-[month]-[day] [hour]-[minute]-[second] UTC"
            ))
            .expect("format only uses date and time components");
        let dialog = rfd::FileDialog::new()
            .set_title(tr("Back Up To"))
            .add_filter(tr("Project backup"), &[extension])
            .set_file_name(format!("{name} - {timestamp}.{extension}"));
        if let Some(path) = dialog.save_file() {
            let path = super::with_extension(path, extension);
            if !path
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case(extension))
            {
                self.problem = Some(tr("Choose a .{extension} backup filename.").replace("{extension}", extension));
                return;
            }
            self.backup_to_confirmed_path(&path, compression);
        }
    }

    fn backup_to_confirmed_path(&mut self, destination: &Path, compression: Compression) {
        let Some(source) = self.path.clone() else {
            return;
        };
        match std::fs::symlink_metadata(destination) {
            Ok(_) => {
                self.problem =
                    Some(tr("That backup filename already exists. Choose a new name.").into());
                return;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                self.problem = Some(format!("{} {error}", tr("Could not access the backup destination.")));
                return;
            }
        }
        if self.dirty() && !self.save(false) {
            return;
        }
        match backup::backup_to_path(&source, destination, compression) {
            Ok(()) => self.status = tr("Backup saved to {path}.").replace("{path}", &destination.to_string_lossy()),
            Err(error) => self.problem = Some(format!("{} {error}", tr("Could not create backup."))),
        }
    }

    pub(super) fn retry_backup_location(&mut self) {
        let Some(error) = self.backup_location_error.take() else {
            return;
        };
        if self.path.as_ref() != Some(&error.path) {
            return;
        }
        match Project::read(&error.path) {
            Ok(project) if project == self.saved => {
                if self.backup_current(error.trigger) && error.trigger == BackupTrigger::Manual {
                    self.status = tr("Backup saved.").into();
                }
            }
            _ => {
                self.problem =
                    Some(tr("Could not retry the backup. The saved project changed on disk.").into())
            }
        }
    }

    pub(super) fn backup_location_dialog(&mut self, ctx: &egui::Context) {
        let Some(error) = self.backup_location_error.as_ref() else {
            return;
        };
        let message = error.message.clone();
        egui::Modal::new(egui::Id::new("Backup Location Error")).show(ctx, |ui| {
            ui.heading(tr("Backup Location Error"));
            ui.label(message);
            let mut accept = false;
            let mut retry = false;
            let mut preferences = false;
            ui.horizontal(|ui| {
                accept = ui.button(tr("OK")).clicked();
                retry = ui.button(tr("Try Again")).clicked();
                preferences = ui.button(tr("Open Backup Preferences")).clicked();
            });
            if retry {
                self.retry_backup_location();
            } else if accept || preferences {
                self.backup_location_error = None;
                if preferences {
                    self.show_backup_preferences(ctx);
                }
            }
        });
    }
}

pub(super) fn default_backup_config(preferences_path: &Path) -> std::io::Result<BackupConfig> {
    let destination = preferences_path.with_file_name("Backups");
    std::fs::create_dir_all(&destination)?;
    Ok(standard_config(destination))
}

fn standard_config(destination: PathBuf) -> BackupConfig {
    BackupConfig {
        destination,
        on_open: false,
        on_close: true,
        compression: Compression::Zip,
        retention: Some(5),
        dated_names: true,
        retention_disabled: false,
    }
}

pub(super) fn open_folder(path: &Path) -> std::io::Result<()> {
    if !path.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Backup folder unavailable.",
        ));
    }
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("/usr/bin/open");
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer.exe");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(std::path::absolute(path)?).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use uuid::Uuid;

    use super::*;

    struct Fixture {
        directory: PathBuf,
        project_path: PathBuf,
        document: Uuid,
        workspace: Workspace,
        config: BackupConfig,
    }

    impl Fixture {
        fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("scribbler-backup-save-{}", Uuid::new_v4()));
            let project_path = directory.join("Book.scbr");
            let mut config = standard_config(directory.join("Backups"));
            config.compression = Compression::None;
            config.on_close = false;
            fs::create_dir_all(&config.destination).unwrap();
            let project = Project::new("Book");
            let document = project.items[0].children[0].id;
            project.write(&project_path).unwrap();
            let mut workspace = Workspace::blank();
            workspace.load(project, project_path.clone());
            workspace.preferences.backup = Some(config.clone());
            workspace.preferences.backup_on_manual_save = true;
            Self {
                directory,
                project_path,
                document,
                workspace,
                config,
            }
        }

        fn edit(&mut self, text: &str) {
            self.workspace.project.get_mut(self.document).unwrap().text = text.to_owned();
            self.workspace.edited();
        }

        fn backups(&self) -> Vec<backup::BackupEntry> {
            backup::list_backups(&self.config, self.workspace.project.id).unwrap()
        }

        fn text(&self, path: &Path) -> String {
            Project::read(path)
                .unwrap()
                .get(self.document)
                .unwrap()
                .text
                .clone()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn chosen_destination_copies_saved_project_without_rotating_managed_backups() {
        let mut fixture = Fixture::new();
        let limit = fixture.config.retention.unwrap();
        for revision in 1..limit {
            fixture.edit(&format!("Managed revision {revision}"));
            assert!(fixture.workspace.manual_save(false));
        }
        fixture.edit("Before the backup");
        fixture
            .workspace
            .project
            .get_mut(fixture.document)
            .unwrap()
            .attachments
            .push(scribbler::project::Attachment {
                name: "sample.txt".into(),
                data_base64: "YXR0YWNobWVudA==".into(),
            });
        assert!(fixture.workspace.manual_save(false));
        let managed = fixture.backups();
        assert_eq!(managed.len(), limit);
        let managed_bytes = managed
            .iter()
            .map(|entry| fs::read(&entry.path).unwrap())
            .collect::<Vec<_>>();

        let separate_folder = fixture.directory.join("Chosen Destination");
        fs::create_dir(&separate_folder).unwrap();
        let destination = separate_folder.join("Named Copy.scbr");
        fixture
            .workspace
            .backup_to_confirmed_path(&destination, Compression::None);
        assert_eq!(
            fs::read(&destination).unwrap(),
            fs::read(&fixture.project_path).unwrap()
        );
        assert_eq!(fixture.workspace.path.as_ref(), Some(&fixture.project_path));
        assert_eq!(fixture.backups(), managed);
        for (entry, bytes) in managed.iter().zip(managed_bytes) {
            assert_eq!(fs::read(&entry.path).unwrap(), bytes);
        }

        fixture.edit("After the backup");
        assert!(fixture.workspace.save(false));
        assert_eq!(fixture.text(&fixture.project_path), "After the backup");
        assert_eq!(fixture.text(&destination), "Before the backup");
    }

    #[test]
    fn chosen_destination_zip_extracts_as_a_native_project_with_automation_disabled() {
        let mut fixture = Fixture::new();
        fixture.workspace.preferences.automatic_backups_disabled = true;
        fixture.edit("Archived text");
        let destination = fixture.directory.join("Copy.zip");
        fixture
            .workspace
            .backup_to_confirmed_path(&destination, Compression::Zip);
        let extract = fixture.directory.join("Extracted");
        fs::create_dir(&extract).unwrap();
        let output = std::process::Command::new("/usr/bin/unzip")
            .arg("-q")
            .arg(&destination)
            .arg("-d")
            .arg(&extract)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            fixture.text(&extract.join("project.scbr")),
            "Archived text"
        );
        assert_eq!(fixture.workspace.path.as_ref(), Some(&fixture.project_path));
        assert!(!fixture.workspace.automatic_backups_enabled());
        assert!(fixture.backups().is_empty());
    }

    #[test]
    fn chosen_destination_preserves_an_occupied_path_and_allows_retry() {
        let mut fixture = Fixture::new();
        let destination = fixture.directory.join("Existing.scbr");
        fs::write(&destination, b"keep this file").unwrap();
        fixture.edit("Pending text");
        fixture
            .workspace
            .backup_to_confirmed_path(&destination, Compression::None);
        assert!(fixture.workspace.problem.take().is_some());
        assert!(fixture.workspace.dirty());
        assert_eq!(fs::read(&destination).unwrap(), b"keep this file");

        let destination = fixture.directory.join("Retry.scbr");
        fixture
            .workspace
            .backup_to_confirmed_path(&destination, Compression::None);
        assert_eq!(fixture.text(&destination), "Pending text");
        assert_eq!(fixture.workspace.path.as_ref(), Some(&fixture.project_path));
    }

    #[test]
    fn fresh_preferences_enable_close_backups_as_zip_and_preserve_existing_settings() {
        use scribbler::preferences::Preferences;

        let fixture = Fixture::new();
        let path = fixture.directory.join("Profile").join("preferences.json");
        let mut workspace = Workspace::blank();
        workspace.preferences_path = Some(path.clone());
        workspace.restore_preferences_and_session(true);

        assert!(workspace.automatic_backups_enabled());
        assert!(!workspace.preferences.backup_on_manual_save);
        let defaults = workspace.preferences.backup.as_mut().unwrap();
        assert_eq!(defaults.destination, path.with_file_name("Backups"));
        assert!(defaults.destination.is_dir());
        assert!(!defaults.on_open);
        assert!(defaults.on_close);
        assert_eq!(defaults.compression, Compression::Zip);
        assert_eq!(defaults.retention, Some(5));

        defaults.compression = Compression::None;
        workspace.preferences.automatic_backups_disabled = true;
        workspace.persist_preferences();
        workspace.restore_preferences_and_session(true);
        assert!(!workspace.automatic_backups_enabled());
        assert_eq!(
            workspace.preferences.backup.as_ref().unwrap().compression,
            Compression::None
        );

        // An existing profile that never configured backups remains untouched.
        Preferences::default().write(&path).unwrap();
        workspace.restore_preferences_and_session(true);
        assert!(workspace.preferences.backup.is_none());
        assert!(!workspace.automatic_backups_enabled());
    }

    #[test]
    fn immediate_backup_creates_recoverable_copies_with_either_automatic_gate_off() {
        let mut fixture = Fixture::new();
        fixture.workspace.project.backup_settings.excluded = true;
        fixture.edit("Excluded from automatic backups");
        assert!(fixture.workspace.automatic_backups_enabled());
        assert!(fixture.workspace.back_up_now());

        fixture.workspace.project.backup_settings.excluded = false;
        fixture.workspace.preferences.automatic_backups_disabled = true;
        fixture.edit("Automatic backups disabled");
        assert!(fixture.workspace.back_up_now());
        assert!(!fixture.workspace.automatic_backups_enabled());

        let backups = fixture.backups();
        assert_eq!(backups.len(), 2);
        assert_eq!(fixture.text(&backups[0].path), "Automatic backups disabled");
        assert_eq!(
            fixture.text(&backups[1].path),
            "Excluded from automatic backups"
        );
    }

    #[test]
    fn immediate_backup_reports_a_moved_destination_and_retries_without_losing_edits() {
        let mut fixture = Fixture::new();
        let parked = fixture.directory.join("Backups temporarily offline");
        std::fs::rename(&fixture.config.destination, &parked).unwrap();
        fixture.edit("Working copy remains available");
        assert!(!fixture.workspace.back_up_now());
        let warning = fixture.workspace.backup_location_error.as_ref().unwrap();
        assert!(warning.message.contains("Backup folder unavailable"));
        assert!(warning.message.contains("Backups"));
        assert_eq!(fixture.workspace.path.as_ref(), Some(&fixture.project_path));
        assert_eq!(
            fixture.text(&fixture.project_path),
            "Working copy remains available"
        );
        assert!(!fixture.config.destination.exists());

        std::fs::rename(parked, &fixture.config.destination).unwrap();
        fixture.workspace.retry_backup_location();
        assert!(fixture.workspace.backup_location_error.is_none());
        let backups = fixture.backups();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fixture.text(&backups[0].path),
            "Working copy remains available"
        );
    }

    #[test]
    fn manual_backup_migrates_existing_backup_preferences() {
        let mut fixture = Fixture::new();
        let legacy = serde_json::json!({"backup": fixture.config});
        fixture.workspace.preferences = serde_json::from_value(legacy).unwrap();
        assert!(fixture.workspace.automatic_backups_enabled());
        assert!(!fixture.workspace.preferences.backup_on_manual_save);
        assert!(fixture.workspace.project.backup_settings.is_default());
        assert!(fixture.workspace.manual_save(false));
        assert!(fixture.backups().is_empty());
    }

    #[test]
    fn manual_backup_copies_each_saved_revision_even_after_autosave() {
        let mut fixture = Fixture::new();
        fixture.edit("First revision");
        assert!(fixture.workspace.manual_save(false));
        fixture.edit("Second revision");
        assert!(fixture.workspace.save(false));
        assert_eq!(fixture.backups().len(), 1);
        assert_eq!(fixture.text(&fixture.project_path), "Second revision");

        assert!(fixture.workspace.manual_save(false));
        let backups = fixture.backups();
        assert_eq!(backups.len(), 2);
        assert_eq!(fixture.text(&backups[0].path), "Second revision");
        assert_eq!(fixture.text(&backups[1].path), "First revision");
    }

    #[test]
    fn manual_backup_respects_automatic_gates_and_explicit_backup_overrides_them() {
        let mut fixture = Fixture::new();
        fixture.workspace.preferences.automatic_backups_disabled = true;
        assert!(fixture.workspace.manual_save(false));
        assert!(fixture.backups().is_empty());
        fixture.workspace.preferences.automatic_backups_disabled = false;
        fixture.workspace.preferences.backup_on_manual_save = false;
        assert!(fixture.workspace.manual_save(false));
        assert!(fixture.backups().is_empty());
        fixture.workspace.preferences.backup_on_manual_save = true;
        fixture.workspace.project.backup_settings.excluded = true;
        fixture.edit("Excluded project");
        assert!(fixture.workspace.manual_save(false));
        assert!(fixture.backups().is_empty());
        let saved = Project::read(&fixture.project_path).unwrap();
        assert!(saved.backup_settings.excluded);
        assert_eq!(
            saved.get(fixture.document).unwrap().text,
            "Excluded project"
        );

        fixture.workspace.preferences.automatic_backups_disabled = true;
        assert!(fixture.workspace.backup_current(BackupTrigger::Manual));
        assert_eq!(fixture.backups().len(), 1);
    }

    #[test]
    fn manual_backup_uses_project_folder_then_falls_back_to_default() {
        let mut fixture = Fixture::new();
        let custom = fixture.directory.join("Custom");
        fs::create_dir(&custom).unwrap();
        fixture.workspace.project.backup_settings.custom_folder = Some(custom.clone());
        fixture.edit("Custom revision");
        assert!(fixture.workspace.manual_save(false));
        assert!(fixture.backups().is_empty());
        let entries = backup::discover_backups(&custom).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(fixture.text(&entries[0].path), "Custom revision");

        let other = Project::new("Other");
        let other_path = fixture.directory.join("Other.scbr");
        other.write(&other_path).unwrap();
        let mut second = Workspace::blank();
        second.preferences = fixture.workspace.preferences.clone();
        second.load(other, other_path);
        assert!(second.manual_save(false));
        assert_eq!(
            backup::list_backups(&fixture.config, second.project.id)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(backup::discover_backups(&custom).unwrap().len(), 1);

        fs::remove_dir_all(&custom).unwrap();
        fixture.edit("Fallback revision");
        assert!(fixture.workspace.manual_save(false));
        assert!(!custom.exists());
        assert_eq!(
            fixture.text(&fixture.backups()[0].path),
            "Fallback revision"
        );
    }

    #[test]
    fn manual_backup_retries_a_missing_folder_and_preserves_the_working_save() {
        let mut fixture = Fixture::new();
        fs::remove_dir(&fixture.config.destination).unwrap();
        fixture.edit("Saved before backup error");
        assert!(fixture.workspace.manual_save(false));
        assert!(!fixture.workspace.dirty());
        assert!(fixture.workspace.backup_location_error.is_some());
        assert!(fixture.workspace.problem.is_none());
        assert!(!fixture.config.destination.exists());
        assert_eq!(
            fixture.text(&fixture.project_path),
            "Saved before backup error"
        );

        fixture
            .workspace
            .preferences
            .backup
            .as_mut()
            .unwrap()
            .on_close = true;
        fs::create_dir(&fixture.config.destination).unwrap();
        fixture.workspace.retry_backup_location();
        assert!(fixture.workspace.backup_location_error.is_none());
        assert_eq!(
            fixture.text(&fixture.backups()[0].path),
            "Saved before backup error"
        );
        assert!(fixture.workspace.prepare_project_close());
        assert_eq!(fixture.backups().len(), 1);
    }

    #[test]
    fn manual_backup_drops_a_pending_retry_when_switching_projects() {
        let mut fixture = Fixture::new();
        let first = fixture.workspace.project.id;
        fs::remove_dir(&fixture.config.destination).unwrap();
        assert!(fixture.workspace.manual_save(false));
        assert!(fixture.workspace.backup_location_error.is_some());

        let different = Project::new("Different");
        let other_path = fixture.directory.join("Different.scbr");
        different.write(&other_path).unwrap();
        fixture.workspace.load(different, other_path);
        fs::create_dir(&fixture.config.destination).unwrap();
        fixture.workspace.retry_backup_location();
        assert!(fixture.workspace.backup_location_error.is_none());
        assert!(fixture.backups().is_empty());
        assert!(
            backup::list_backups(&fixture.config, first)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn manual_backup_does_not_copy_after_a_failed_save() {
        let mut fixture = Fixture::new();
        fixture.edit("Unsaved edit");
        let mut alternate = Project::read(&fixture.project_path).unwrap();
        alternate.get_mut(fixture.document).unwrap().text = "External edit".into();
        alternate.write(&fixture.project_path).unwrap();
        assert!(!fixture.workspace.manual_save(false));
        assert!(fixture.workspace.dirty());
        assert!(fixture.workspace.backup_location_error.is_none());
        assert!(fixture.backups().is_empty());
        assert_eq!(fixture.text(&fixture.project_path), "External edit");
    }

    #[test]
    fn manual_backup_suppresses_close_until_after_another_edit() {
        let mut fixture = Fixture::new();
        fixture
            .workspace
            .preferences
            .backup
            .as_mut()
            .unwrap()
            .on_close = true;
        fixture.edit("Manually saved");
        assert!(fixture.workspace.manual_save(false));
        assert!(fixture.workspace.prepare_project_close());
        assert_eq!(fixture.backups().len(), 1);

        fixture.edit("Auto saved");
        assert!(fixture.workspace.save(false));
        assert!(fixture.workspace.prepare_project_close());
        let backups = fixture.backups();
        assert_eq!(backups.len(), 2);
        assert_eq!(fixture.text(&backups[0].path), "Auto saved");
    }

    #[test]
    fn skipped_or_failed_manual_backup_does_not_suppress_close_backup() {
        for attempted in [false, true] {
            for intervening_edit in [false, true] {
                let mut fixture = Fixture::new();
                fixture.workspace.preferences.backup_on_manual_save = attempted;
                fixture.workspace.preferences.backup.as_mut().unwrap().on_close = true;
                if attempted {
                    fs::remove_dir(&fixture.config.destination).unwrap();
                }

                fixture.edit("Manual revision");
                assert!(fixture.workspace.manual_save(false));
                assert_eq!(fixture.workspace.backup_location_error.is_some(), attempted);
                assert_eq!(fixture.text(&fixture.project_path), "Manual revision");
                if attempted {
                    fs::create_dir(&fixture.config.destination).unwrap();
                }
                assert!(fixture.backups().is_empty());

                let expected = if intervening_edit {
                    fixture.edit("Later revision");
                    assert!(fixture.workspace.save(false));
                    "Later revision"
                } else {
                    "Manual revision"
                };
                assert!(fixture.workspace.prepare_project_close());
                let backups = fixture.backups();
                assert_eq!(backups.len(), 1);
                assert_eq!(fixture.text(&backups[0].path), expected);
                assert_eq!(fixture.text(&fixture.project_path), expected);
            }
        }
    }
}
