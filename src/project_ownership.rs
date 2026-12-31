use std::path::{Path, PathBuf};

use crate::Workspace;
use eframe::egui;
use scribbler::interchange::{
    self,
    scrivener_ownership::{self, LocalScrivener, OwnershipWarning},
};

pub(super) struct OwnershipPrompt {
    path: PathBuf,
    warning: OwnershipWarning,
}

pub(super) struct OwnershipOpen {
    pub path: PathBuf,
    pub destination: Option<PathBuf>,
}

pub(super) enum Choice {
    Cancel,
    Continue,
    MakeCopy,
}

impl Workspace {
    pub(super) fn check_scrivener_ownership(&mut self, path: &Path) -> bool {
        match scrivener_ownership::warning(path, local_scrivener) {
            Ok(None) => false,
            Ok(Some(warning)) => {
                self.ownership_prompt = Some(OwnershipPrompt {
                    path: path.to_owned(),
                    warning,
                });
                true
            }
            // Leave ordinary Open responsible for missing or invalid project paths.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => {
                self.retry_startup_open = self.startup;
                self.problem = Some(format!(
                    "Could not read the selected project's ownership record. {error}"
                ));
                true
            }
        }
    }

    pub(super) fn open_after_ownership_warning(&mut self, request: OwnershipOpen) {
        let Some(destination) = request.destination else {
            self.open_scrivener_copy(&request.path, false);
            return;
        };

        let snapshot_updates = self.preferences.snapshot_before_mobile_update;
        match scrivener_ownership::duplicate(&request.path, &destination, |path| {
            interchange::open_scrivener_with_mobile_snapshots(path, snapshot_updates)
        }) {
            Ok((source, converted)) => {
                self.install_scrivener_conversion(converted);
                self.scrivener_source_directory = Some(source);
                self.status = "Opened the duplicate as an independent Scribbler project.".into();
            }
            Err(error) => {
                self.retry_startup_open = self.startup;
                self.problem = Some(format!(
                    "Could not make a project copy at {}. {error}",
                    destination.display()
                ));
            }
        }
    }

    pub(super) fn resolve_ownership(
        &mut self,
        choice: Choice,
        choose: impl FnOnce(&Path) -> Option<PathBuf>,
    ) {
        let Some(prompt) = self.ownership_prompt.take() else {
            return;
        };
        let destination = match choice {
            Choice::Cancel => {
                self.retry_startup_open = self.startup;
                return;
            }
            Choice::Continue => None,
            Choice::MakeCopy => choose(scrivener_ownership::source_directory(&prompt.path)),
        };
        let request = OwnershipOpen {
            path: prompt.path,
            destination,
        };
        if let Some(window) = &mut self.window {
            window.open_after_ownership = Some(request);
        } else {
            self.open_after_ownership_warning(request);
        }
    }

    pub(super) fn ownership_dialog(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &self.ownership_prompt else {
            return;
        };
        let modal = egui::Modal::new(egui::Id::new("Scrivener project ownership")).show(ctx, |ui| {
            match &prompt.warning {
                OwnershipWarning::Copied { source } => {
                    ui.heading("Copied Project");
                    ui.label("This project appears to have been copied while open.");
                    ui.label(format!("Recorded source: {}", source.display()));
                }
                OwnershipWarning::AlreadyOpen { owner, host, application, application_path, different_local_application } => {
                    ui.heading("Project Already Open");
                    if *different_local_application {
                        ui.label("Another installation of Scrivener on this computer recorded ownership.");
                    } else {
                        ui.label("This project may be open elsewhere or may not have closed properly.");
                    }
                    for (label, value) in [("Owner", owner), ("Computer", host), ("Application", application), ("Application location", application_path)] {
                        if let Some(value) = value {
                            ui.label(format!("{label}: {value}"));
                        }
                    }
                }
            }
            ui.label(format!("Selected project: {}", prompt.path.display()));
            ui.label("Avoid editing the same project in two apps. Scribbler opens an independent workspace and uses fresh search results from the imported content.");
            ui.horizontal(|ui| {
                if ui.button("Make a Copy").clicked() {
                    Some(Choice::MakeCopy)
                } else if ui.button("Cancel").clicked() {
                    Some(Choice::Cancel)
                } else if ui.button("Continue").clicked() {
                    Some(Choice::Continue)
                } else {
                    None
                }
            }).inner
        });
        let dismissed = modal.should_close();
        if let Some(choice) = modal.inner.or_else(|| dismissed.then_some(Choice::Cancel)) {
            self.resolve_ownership(choice, choose_copy_destination);
            ctx.request_repaint();
        }
    }
}

fn choose_copy_destination(source: &Path) -> Option<PathBuf> {
    let name = source
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("Project");
    let mut dialog = rfd::FileDialog::new()
        .set_title("Make a Copy of the Scrivener Project")
        .add_filter("Scrivener Project", &["scriv"])
        .set_file_name(format!("{name} Copy.scriv"));
    if let Some(parent) = source.parent() {
        dialog = dialog.set_directory(parent);
    }
    dialog
        .save_file()
        .map(|path| super::with_extension(path, "scriv"))
}

fn local_scrivener() -> LocalScrivener {
    fn command(program: &str, arguments: &[&str]) -> Option<String> {
        let output = std::process::Command::new(program)
            .args(arguments)
            .output()
            .ok()?;
        let value = String::from_utf8(output.status.success().then_some(output.stdout)?).ok()?;
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_owned())
    }

    let mut hosts: Vec<_> = command("hostname", &[]).into_iter().collect();
    let users = [std::env::var("USER").ok(), command("id", &["-F"])]
        .into_iter()
        .flatten()
        .collect();
    #[cfg(target_os = "macos")]
    {
        hosts.extend(
            ["LocalHostName", "ComputerName"]
                .into_iter()
                .filter_map(|name| command("/usr/sbin/scutil", &["--get", name])),
        );
        LocalScrivener {
            platform: "mac",
            hosts,
            users,
            application: scrivener_application(),
        }
    }
    #[cfg(not(target_os = "macos"))]
    LocalScrivener {
        hosts,
        users,
        ..Default::default()
    }
}

#[cfg(target_os = "macos")]
fn scrivener_application() -> Option<PathBuf> {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::{NSString, NSURL};
    use std::{ffi::CStr, os::unix::ffi::OsStrExt};

    let identifier = NSString::from_str("com.literatureandlatte.scrivener3");
    // SAFETY: Launch Services returns an application file URL or nil.
    unsafe {
        let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
        let url: Option<Retained<NSURL>> =
            msg_send![&*workspace, URLForApplicationWithBundleIdentifier: &*identifier];
        let url = url?;
        let path = CStr::from_ptr(url.fileSystemRepresentation().as_ptr());
        Some(std::ffi::OsStr::from_bytes(path.to_bytes()).into())
    }
}
