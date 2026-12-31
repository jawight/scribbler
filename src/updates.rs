use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use eframe::egui::{self, ViewportCommand, ViewportId};
use scribbler::interchange::web_acquisition;
use semver::Version;
use serde::Deserialize;

const INSTALLED: &str = env!("CARGO_PKG_VERSION");

pub(super) struct Check {
    source: Option<String>,
    active: Option<(ViewportId, State)>,
}

enum State {
    Pending(Pending),
    Complete(Outcome),
}

struct Pending {
    result: Receiver<Outcome>,
    canceled: Arc<AtomicBool>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Current {
        history: Option<String>,
    },
    Newer {
        version: Version,
        notes: Option<String>,
    },
    Unavailable,
    RetrievalFailed,
    InvalidInformation,
}

#[derive(Deserialize)]
struct Manifest {
    history_url: Option<String>,
    releases: Vec<Release>,
}

#[derive(Deserialize)]
struct Release {
    version: String,
    notes: Option<String>,
    compatible: Option<bool>,
}

impl Check {
    pub(super) fn configured() -> Self {
        Self {
            source: option_env!("SCRIBBLER_RELEASE_SOURCE")
                .filter(|source| !source.trim().is_empty())
                .map(str::to_owned),
            active: None,
        }
    }

    pub(super) fn is_blocking(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn show(&mut self, requested: bool, ctx: &egui::Context) {
        let viewport = ctx.viewport_id();
        if requested {
            if let Some((owner, _)) = &self.active {
                ctx.send_viewport_cmd_to(*owner, ViewportCommand::Focus);
                ctx.request_repaint_of(*owner);
            } else {
                self.start(viewport, ctx);
            }
        }
        let Some((owner, state)) = &mut self.active else {
            return;
        };
        if *owner != viewport {
            return;
        }

        match state {
            State::Pending(pending) => {
                let progress =
                    egui::Modal::new(egui::Id::new("update check progress")).show(ctx, |ui| {
                        ui.heading("Checking for Updates…");
                        ui.spinner();
                        ui.button("Cancel").clicked()
                    });
                if progress.inner || progress.should_close() {
                    self.active = None;
                    return;
                }

                let outcome = match pending.result.try_recv() {
                    Ok(outcome) => outcome,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => Outcome::RetrievalFailed,
                };
                *state = State::Complete(outcome);
                ctx.request_repaint();
            }
            State::Complete(outcome) => {
                let result = egui::Modal::new(egui::Id::new("update check result")).show(ctx, |ui| {
                    ui.set_max_width(480.0);
                    ui.heading("Check for Updates");
                    match &outcome {
                        Outcome::Current { .. } => {
                            ui.label(format!("Scribbler {INSTALLED} is up to date."));
                        }
                        Outcome::Newer { version, notes } => {
                            ui.label(format!("Scribbler {version} is available."));
                            if let Some(notes) = notes {
                                egui::ScrollArea::vertical().max_height(250.0).show(ui, |ui| {
                                    ui.label(notes);
                                });
                            }
                        }
                        Outcome::Unavailable => {
                            ui.label("Scribbler release information is unavailable.");
                        }
                        Outcome::RetrievalFailed => {
                            ui.label("Could not retrieve Scribbler release information.");
                        }
                        Outcome::InvalidInformation => {
                            ui.label("The Scribbler release source returned invalid release information.");
                        }
                    }
                    ui.horizontal(|ui| {
                        if let Outcome::Current { history: Some(history) } = outcome
                            && ui.button("Version History").clicked()
                        {
                            return Action::History(history.clone());
                        }
                        if matches!(outcome, Outcome::RetrievalFailed) && ui.button("Retry").clicked() {
                            return Action::Retry;
                        }
                        if ui.button("OK").clicked() {
                            return Action::Dismiss;
                        }
                        Action::Keep
                    })
                    .inner
                });
                let close = result.should_close();
                match result.inner {
                    Action::History(url) => {
                        self.active = None;
                        ctx.open_url(egui::OpenUrl::new_tab(url));
                    }
                    Action::Retry => self.start(viewport, ctx),
                    Action::Dismiss => self.active = None,
                    Action::Keep if close => self.active = None,
                    Action::Keep => {}
                }
            }
        }
    }

    pub(super) fn retain_owner(&mut self, exists: impl FnOnce(ViewportId) -> bool) {
        if let Some((owner, _)) = self.active.as_ref()
            && !exists(*owner)
        {
            self.active = None;
        }
    }

    fn start(&mut self, owner: ViewportId, ctx: &egui::Context) {
        let state = if let Some(source) = self.source.clone() {
            let (sender, receiver) = mpsc::channel();
            let canceled = Arc::new(AtomicBool::new(false));
            let flag = canceled.clone();
            let wake = ctx.clone();
            match thread::Builder::new()
                .name("scribbler-update-check".into())
                .spawn(move || {
                    let outcome = retrieve(&source, &flag);
                    if !flag.load(Ordering::Relaxed) && sender.send(outcome).is_ok() {
                        wake.request_repaint_of(owner);
                    }
                }) {
                Ok(_) => State::Pending(Pending {
                    result: receiver,
                    canceled,
                }),
                Err(_) => State::Complete(Outcome::RetrievalFailed),
            }
        } else {
            State::Complete(Outcome::Unavailable)
        };
        self.active = Some((owner, state));
        ctx.request_repaint_of(owner);
    }
}

enum Action {
    Keep,
    Dismiss,
    Retry,
    History(String),
}

fn retrieve(source: &str, canceled: &AtomicBool) -> Outcome {
    let Ok(url) = web_acquisition::address(source) else {
        return Outcome::RetrievalFailed;
    };
    match web_acquisition::download_release_manifest(url, canceled) {
        Ok(bytes) => interpret(&bytes).unwrap_or(Outcome::InvalidInformation),
        Err(_) => Outcome::RetrievalFailed,
    }
}

fn interpret(bytes: &[u8]) -> Option<Outcome> {
    let manifest: Manifest = serde_json::from_slice(bytes).ok()?;
    let history = manifest
        .history_url
        .map(|url| web_acquisition::address(&url).map(|url| url.to_string()))
        .transpose()
        .ok()?;
    let mut newest = None;
    for release in manifest.releases {
        let version = Version::parse(&release.version).ok()?;
        if release.compatible.unwrap_or(true)
            && newest
                .as_ref()
                .is_none_or(|(latest, _)| version.cmp_precedence(latest).is_gt())
        {
            newest = Some((version, release.notes));
        }
    }
    let installed = Version::parse(INSTALLED).expect("Cargo package version");
    Some(match newest {
        Some((version, notes)) if version.cmp_precedence(&installed).is_gt() => {
            Outcome::Newer { version, notes }
        }
        Some(_) => Outcome::Current { history },
        None => Outcome::Unavailable,
    })
}

#[cfg(test)]
mod tests;
