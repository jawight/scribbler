use crate::{Workspace, egui};
use scribbler::project::ProjectError;

#[derive(Default)]
pub(super) struct Diagnostics {
    pub(super) enabled_at_launch: bool,
    alert: Option<Alert>,
}

struct Alert {
    message: String,
    context: String,
}

impl Diagnostics {
    pub(super) fn applies_to(&mut self, message: &str) -> bool {
        if self
            .alert
            .as_ref()
            .is_some_and(|alert| alert.message == message)
        {
            true
        } else {
            self.clear();
            false
        }
    }

    pub(super) fn clear(&mut self) {
        self.alert = None;
    }

    pub(super) fn draw(&mut self, ui: &mut egui::Ui) {
        let Some(alert) = &mut self.alert else {
            return;
        };
        ui.label("What were you doing when the error occurred?");
        ui.add(egui::TextEdit::multiline(&mut alert.context).desired_rows(3));
        if ui.button("Copy Diagnostic Details").clicked() {
            ui.ctx().copy_text(format!(
                "Scribbler {} ({})\n{}\n\nContext\n{}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                alert.message,
                alert.context,
            ));
        }
    }
}

impl Workspace {
    pub(super) fn warning_settings(&mut self, ui: &mut egui::Ui) -> bool {
        egui::CollapsingHeader::new("Warnings")
            .default_open(true)
            .show(ui, |ui| {
                let mut changed = ui
                    .checkbox(
                        &mut self.preferences.show_internal_error_alerts,
                        "Show internal error alerts",
                    )
                    .changed();
                if ui.button("Reset All Warnings").clicked() {
                    self.preferences.reset_warnings();
                    changed = true;
                }
                if self.preferences.show_internal_error_alerts != self.diagnostics.enabled_at_launch
                {
                    ui.label("Restart Scribbler to apply this setting.");
                }
                changed
            })
            .body_returned
            .unwrap_or(false)
    }

    pub(super) fn report_project_save_failure(&mut self, error: ProjectError) {
        let message = format!("Could not save the project. {error}");
        // The staged save validates the in-memory project. A failed validation
        // is distinct from a user-correctable destination or I/O problem.
        self.diagnostics.alert = (self.diagnostics.enabled_at_launch
            && matches!(error, ProjectError::Invalid(_) | ProjectError::Json(_)))
        .then(|| Alert {
            message: message.clone(),
            context: String::new(),
        });
        self.problem = Some(message);
    }
}
