use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use eframe::egui;
use scribbler::interchange::web_acquisition::{self, Acquisition};
use uuid::Uuid;

use crate::Workspace;

pub(super) enum Import {
    Form {
        address: String,
        title: String,
        error: Option<String>,
    },
    Progress(Pending),
}

pub(super) struct Pending {
    result: Receiver<io::Result<Acquisition>>,
    canceled: Arc<AtomicBool>,
    project: Uuid,
    selection: Option<Uuid>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Relaxed);
    }
}

impl Pending {
    fn start(
        address: String,
        title: String,
        workspace: &Workspace,
        ctx: &egui::Context,
    ) -> io::Result<Self> {
        let (sender, result) = mpsc::channel();
        let canceled = Arc::new(AtomicBool::new(false));
        let flag = canceled.clone();
        let ctx = ctx.clone();
        let editable = workspace.preferences.web_import.convert_archives_to_text;
        thread::Builder::new()
            .name("web-page-acquisition".into())
            .spawn(move || {
                let capture = web_acquisition::acquire(&address, &title, editable, &flag);
                let _ = sender.send(capture);
                ctx.request_repaint();
            })?;
        Ok(Self {
            result,
            canceled,
            project: workspace.project.id,
            selection: workspace.selected,
        })
    }

    fn finish(&self, workspace: &mut Workspace, capture: Acquisition) -> io::Result<()> {
        if self.project != workspace.project.id {
            return Err(io::Error::other(
                "The import destination is no longer open.",
            ));
        }
        let id = capture.insert(&mut workspace.project, self.selection)?;
        workspace.open_in_pane(Some(id), false);
        workspace.edited();
        Ok(())
    }
}

impl Workspace {
    pub(super) fn start_web_page_import(&mut self) {
        self.web_page_import = Some(Import::Form {
            address: String::new(),
            title: String::new(),
            error: None,
        });
    }

    pub(super) fn web_page_import_dialog(&mut self, ctx: &egui::Context) {
        let Some(import) = self.web_page_import.take() else {
            return;
        };
        match import {
            Import::Form {
                mut address,
                mut title,
                mut error,
            } => {
                let response = egui::Modal::new(egui::Id::new("import web page")).show(ctx, |ui| {
                    ui.heading("Import Web Page");
                    egui::Grid::new("web page import fields").show(ui, |ui| {
                        ui.label("Address");
                        ui.text_edit_singleline(&mut address);
                        ui.end_row();
                        ui.label("Title (optional)");
                        ui.text_edit_singleline(&mut title);
                        ui.end_row();
                    });
                    if let Some(error) = &error {
                        ui.label(error);
                    }
                    ui.horizontal(|ui| {
                        let cancel = ui.button("Cancel").clicked();
                        let submit = ui.button("Import").clicked();
                        (cancel, submit)
                    })
                    .inner
                });
                let (cancel, submit) = response.inner;
                if cancel || response.should_close() {
                    return;
                }
                if submit {
                    match web_acquisition::address(&address)
                        .and_then(|_| Pending::start(address.clone(), title.clone(), self, ctx))
                    {
                        Ok(pending) => {
                            self.web_page_import = Some(Import::Progress(pending));
                            ctx.request_repaint();
                            return;
                        }
                        Err(problem) => error = Some(problem.to_string()),
                    }
                }
                self.web_page_import = Some(Import::Form {
                    address,
                    title,
                    error,
                });
            }
            Import::Progress(pending) => {
                let response =
                    egui::Modal::new(egui::Id::new("acquiring web page")).show(ctx, |ui| {
                        ui.heading("Importing Web Page");
                        ui.spinner();
                        ui.button("Cancel").clicked()
                    });
                if response.inner || response.should_close() {
                    return;
                }
                let outcome = match pending.result.try_recv() {
                    Ok(result) => result,
                    Err(TryRecvError::Empty) => {
                        self.web_page_import = Some(Import::Progress(pending));
                        return;
                    }
                    Err(TryRecvError::Disconnected) => {
                        Err(io::Error::other("The download stopped unexpectedly."))
                    }
                };
                if let Err(error) = outcome.and_then(|capture| pending.finish(self, capture)) {
                    self.problem = Some(format!("Could not import web page. {error}"));
                }
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(test)]
#[path = "web_page_import_tests.rs"]
mod tests;
