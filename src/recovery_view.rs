use crate::ui_language::tr;
use std::{path::PathBuf, time::SystemTime};

use eframe::egui;
use scribbler::backup::{self, BackupEntry};

use super::{PROJECT_EXTENSION, Workspace, with_extension};

pub(super) struct RecoveryView {
    directory: Option<PathBuf>,
    entries: Vec<BackupEntry>,
    error: Option<String>,
    current_project_only: bool,
}

impl RecoveryView {
    fn refresh(&mut self) {
        let Some(directory) = &self.directory else {
            return;
        };
        match backup::discover_backups(directory) {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(err) => {
                self.entries.clear();
                self.error = Some(format!("{} {err}", tr("Could not list backups.")));
            }
        }
    }
}

impl Workspace {
    pub(super) fn open_recovery(&mut self, suggested: Option<PathBuf>) {
        let current_project_only = suggested.is_none() && self.path.is_some();
        let mut recovery = RecoveryView {
            directory: if current_project_only {
                self.path
                    .as_deref()
                    .map(|path| self.effective_backup_folder(path))
            } else {
                self.preferences
                    .backup
                    .as_ref()
                    .map(|config| config.destination.clone())
                    .or(suggested)
            },
            entries: Vec::new(),
            error: None,
            current_project_only,
        };
        recovery.refresh();
        self.recovery = Some(recovery);
    }

    pub(super) fn recovery_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut recovery) = self.recovery.take() else {
            return;
        };
        let mut open = true;
        let mut selected = None;
        egui::Window::new(tr("Recover Backup")).id(egui::Id::new("Recover Backup"))
            .open(&mut open)
            .collapsible(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button(tr("Choose Backup Folder…")).clicked()
                        && let Some(directory) = rfd::FileDialog::new().pick_folder()
                    {
                        recovery.directory = Some(directory);
                        recovery.current_project_only = false;
                        recovery.refresh();
                    }
                    if recovery.directory.is_some() && ui.button(tr("Refresh")).clicked() {
                        recovery.refresh();
                    }
                });
                if let Some(directory) = &recovery.directory {
                    ui.label(directory.display().to_string());
                }
                if self.path.is_some() {
                    ui.checkbox(&mut recovery.current_project_only, tr("Current project only"));
                }
                if let Some(error) = &recovery.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                let mut shown = false;
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .show(ui, |ui| {
                        for (index, entry) in recovery.entries.iter().enumerate() {
                            if recovery.current_project_only && entry.project_id != self.project.id
                            {
                                continue;
                            }
                            shown = true;
                            ui.push_id(&entry.path, |ui| {
                                ui.horizontal(|ui| {
                                    let id = entry.project_id.to_string();
                                    ui.label(entry.source_name.as_deref().unwrap_or(&id));
                                    ui.label(backup_age(entry))
                                        .on_hover_text(entry.path.display().to_string());
                                    if ui.button(tr("Recover Copy…")).clicked() {
                                        selected = Some(index);
                                    }
                                });
                            });
                        }
                    });
                if recovery.directory.is_some() && recovery.error.is_none() && !shown {
                    ui.label(tr("No backups found."));
                }
            });
        if let Some(index) = selected {
            let entry = &recovery.entries[index];
            let title = entry.source_name.as_deref().unwrap_or("Project");
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name(format!("{title} Recovered.{PROJECT_EXTENSION}"))
                .save_file()
            {
                let path = with_extension(path, PROJECT_EXTENSION);
                match backup::recover_project(entry, &path) {
                    Ok(()) => {
                        self.status = tr("Recovered project saved to {path}.").replace("{path}", &path.to_string_lossy());
                        open = false;
                    }
                    Err(err) => recovery.error = Some(format!("{} {err}", tr("Could not recover backup."))),
                }
            }
        }
        if open {
            self.recovery = Some(recovery);
        }
    }
}

fn backup_age(entry: &BackupEntry) -> String {
    let seconds = SystemTime::now()
        .duration_since(entry.created_at)
        .unwrap_or_default()
        .as_secs();
    match seconds {
        0..=59 => format!("{seconds} s ago"),
        60..=3599 => format!("{} min ago", seconds / 60),
        3600..=86399 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86400),
    }
}
