use std::path::{Path, PathBuf};

use eframe::egui;
use scribbler::interchange::{self, MobilePendingReview, MobileValue};

use crate::Workspace;

pub(super) struct Review {
    evidence: MobilePendingReview,
    return_focus: Option<egui::Id>,
}

impl Workspace {
    pub(super) fn check_pending_mobile(&mut self, ctx: &egui::Context) {
        self.choose_pending_mobile_source(ctx, || {
            rfd::FileDialog::new()
                .set_title("Choose a local Scrivener project package")
                .add_filter("Scrivener projects", &["scriv", "scrivx"])
                .pick_file()
        });
    }

    fn choose_pending_mobile_source(
        &mut self,
        ctx: &egui::Context,
        picker: impl FnOnce() -> Option<PathBuf>,
    ) {
        if let Some(path) = self.scrivener_source_directory.clone().or_else(picker) {
            self.check_pending_mobile_at(ctx, &path);
        }
    }

    pub(super) fn check_pending_mobile_at(&mut self, ctx: &egui::Context, path: &Path) {
        match interchange::review_pending_mobile(path) {
            Ok(Some(evidence)) => {
                self.mobile_pending_review = Some(Review {
                    evidence,
                    return_focus: ctx.memory(|memory| memory.focused()),
                });
            }
            Ok(None) => self.status = "No mobile changes found.".into(),
            Err(error) => {
                self.problem = Some(format!("Could not check for mobile changes. {error}"))
            }
        }
    }

    pub(super) fn mobile_pending_dialog(&mut self, ctx: &egui::Context) {
        let Some(review) = &self.mobile_pending_review else {
            return;
        };
        let response = egui::Modal::new(egui::Id::new("mobile changes review")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(280.0, 760.0));
            ui.heading("Pending Mobile Changes");
            ui.label("This review is read-only. Current values and revision identifiers alone cannot show which version changed first or establish that missing data was deleted.");
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() * 0.55).max(140.0)).show(ui, |ui| {
                for finding in &review.evidence.findings {
                    ui.push_id(finding.id, |ui| {
                        ui.collapsing(if finding.title.is_empty() { "Untitled" } else { &finding.title }, |ui| {
                            ui.weak(finding.id.to_string());
                            for (label, desktop, incoming) in &finding.rows {
                                ui.strong(*label);
                                ui.columns(2, |columns| {
                                    columns[0].strong("Desktop");
                                    show_value(&mut columns[0], desktop);
                                    columns[1].strong("Incoming mobile");
                                    show_value(&mut columns[1], incoming);
                                });
                            }
                        });
                    });
                }
                if !review.evidence.unattached.is_empty() {
                    ui.collapsing("Incoming content without a Binder item", |ui| {
                        for id in &review.evidence.unattached {
                            ui.label(id.to_string());
                        }
                    });
                }
            });
            ui.button("Done").clicked()
        });
        if response.inner || response.should_close() {
            if let Some(focus) = review.return_focus {
                ctx.memory_mut(|memory| memory.request_focus(focus));
            }
            self.mobile_pending_review = None;
        }
    }
}

fn show_value(ui: &mut egui::Ui, value: &MobileValue) {
    let text = match value {
        MobileValue::Present(text) if text.is_empty() => "Present and empty",
        MobileValue::Present(text) => text,
        MobileValue::Missing => "Absent",
        MobileValue::Unreadable => "Could not read this value",
    };
    ui.add(egui::Label::new(text).selectable(true));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn lmpr_t04_legacy_mobile_check_preserves_active_unsaved_workspace() {
        let path =
            std::env::temp_dir().join(format!("scribbler-mpr-workspace-{}.scriv", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        let manifest = path.join("Desktop.scrivx");
        let xml = format!(
            "<ScrivenerProject Version='1.5' Identifier='{}'><Binder>            <BinderItem Type='DraftFolder' UUID='{}' ID='1'/>            <BinderItem Type='ResearchFolder' UUID='{}' ID='2'/>            <BinderItem Type='TrashFolder' UUID='{}' ID='3'/>            </Binder></ScrivenerProject>",
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4()
        );
        fs::write(&manifest, &xml).unwrap();
        fs::create_dir_all(path.join("Files/Docs")).unwrap();
        let mut workspace = Workspace::blank();
        let selected = workspace.selected;
        workspace.project.get_mut(selected.unwrap()).unwrap().text =
            "Unsaved editor witness".into();
        let before = workspace.project.clone();
        let ctx = egui::Context::default();
        let editor = egui::Id::new("mobile review editor witness");
        let selection =
            egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(7));
        let mut editor_state = egui::text_edit::TextEditState::default();
        editor_state.cursor.set_char_range(Some(selection));
        editor_state.store(&ctx, editor);
        ctx.memory_mut(|memory| memory.request_focus(editor));
        workspace.choose_pending_mobile_source(&ctx, || None);
        assert!(workspace.mobile_pending_review.is_none());
        assert!(workspace.project == before);
        assert_eq!(workspace.selected, selected);
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(editor));
        workspace.scrivener_source_directory = Some(path.clone());
        workspace.check_pending_mobile(&ctx);
        assert!(workspace.mobile_pending_review.is_none());
        assert!(workspace.problem.is_none());
        assert_eq!(workspace.status, "No mobile changes found.");
        assert_eq!(workspace.selected, selected);
        assert!(workspace.project == before);
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(editor));
        assert_eq!(
            egui::TextEdit::load_state(&ctx, editor)
                .unwrap()
                .cursor
                .char_range(),
            Some(selection)
        );
        assert_eq!(fs::read_to_string(&manifest).unwrap(), xml);

        let mobile = path.join("Mobile");
        fs::create_dir(&mobile).unwrap();
        fs::write(mobile.join("structure.cache"), b"unrelated cache").unwrap();
        workspace.check_pending_mobile(&ctx);
        assert!(workspace.mobile_pending_review.is_none());
        assert!(workspace.problem.is_none());
        assert_eq!(workspace.status, "No mobile changes found.");
        let mobile_xml = xml.replace("Version='1.5'", "Version='2.0'").replacen(
            "/>",
            "><Title>Mobile Draft</Title></BinderItem>",
            1,
        );
        fs::write(mobile.join("binder.mob"), &mobile_xml).unwrap();
        workspace.scrivener_source_directory = None;
        for source in [&path, &manifest] {
            workspace.choose_pending_mobile_source(&ctx, || Some(source.clone()));
            assert!(workspace.mobile_pending_review.take().is_some());
        }
        workspace.scrivener_source_directory = Some(path.clone());
        workspace.check_pending_mobile(&ctx);
        assert!(workspace.mobile_pending_review.is_some());
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            workspace.mobile_pending_dialog(ui.ctx())
        });
        let event = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![event],
                ..Default::default()
            },
            |ui| workspace.mobile_pending_dialog(ui.ctx()),
        );
        assert!(workspace.mobile_pending_review.is_none());
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(editor));
        assert_eq!(
            egui::TextEdit::load_state(&ctx, editor)
                .unwrap()
                .cursor
                .char_range(),
            Some(selection)
        );
        assert_eq!(workspace.selected, selected);
        assert!(workspace.project == before);
        assert_eq!(fs::read_to_string(manifest).unwrap(), xml);
        assert_eq!(
            fs::read_to_string(mobile.join("binder.mob")).unwrap(),
            mobile_xml
        );
        assert_eq!(
            fs::read(mobile.join("structure.cache")).unwrap(),
            b"unrelated cache"
        );
        assert_eq!(fs::read_dir(mobile).unwrap().count(), 2);
        assert_eq!(fs::read_dir(path.join("Files/Docs")).unwrap().count(), 0);
        fs::remove_dir_all(path).unwrap();
    }
}
