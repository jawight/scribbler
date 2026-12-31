use std::{
    io,
    path::{Path, PathBuf},
};

use eframe::egui;
use scribbler::project::{Kind, Project};
use uuid::Uuid;

use crate::{Workspace, project_windows::NativePointer};

pub(super) struct BinderBoardDrop {
    paths: Vec<PathBuf>,
    point: egui::Pos2,
    target: Option<Uuid>,
}

impl BinderBoardDrop {
    pub(super) fn detect(ui: &egui::Ui) -> Option<Self> {
        let paths = ui.input(|input| {
            let paths: Option<Vec<_>> = input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path.as_ref().filter(|path| is_board(path)).cloned())
                .collect();
            paths.filter(|paths| !paths.is_empty())
        })?;
        let point = NativePointer::read()
            .and_then(|pointer| pointer.position_in_owner(ui.ctx()))
            .or_else(|| ui.input(|input| input.pointer.hover_pos()))?;
        Some(Self {
            paths,
            point,
            target: None,
        })
    }

    pub(super) fn row(&mut self, ui: &egui::Ui, response: &egui::Response, item: Uuid) {
        let rect =
            egui::Rect::from_x_y_ranges(ui.clip_rect().x_range(), response.interact_rect.y_range());
        if response.enabled()
            && rect.contains(self.point)
            && ui.ctx().layer_id_at(self.point) == Some(response.layer_id)
        {
            self.target = Some(item);
        }
    }

    pub(super) fn finish(self, workspace: &mut Workspace, ui: &egui::Ui) {
        if let Some(target) = self.target {
            ui.input_mut(|input| input.raw.dropped_files.clear());
            match import_boards(&mut workspace.project, target, &self.paths) {
                Ok(Some(last)) => {
                    workspace.open_in_pane(Some(last), workspace.active_secondary);
                    workspace.edited();
                }
                Ok(None) => {}
                Err(error) => {
                    workspace.problem =
                        Some(format!("Could not import the Scapple board. {error}"));
                }
            }
        }
    }
}

fn is_board(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("scap"))
}

fn import_boards(
    project: &mut Project,
    target: Uuid,
    paths: &[PathBuf],
) -> io::Result<Option<Uuid>> {
    let root = scribbler::project_search::ancestor_path(project, target)
        .map(|path| path.first().copied().unwrap_or(target));
    let in_research = root
        .and_then(|root| project.get(root))
        .is_some_and(|item| item.kind == Kind::Research);
    if !in_research {
        return Err(io::Error::other("Drop Scapple boards into Research."));
    }

    let mut candidate = project.clone();
    let mut last = None;
    for path in paths {
        let item = scribbler::interchange::import_file(path).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", path.display()))
        })?;
        last = Some(
            match last {
                Some(previous) => candidate.add_after(item, previous),
                None => candidate.add_relative(item, Some(target)),
            }
            .ok_or_else(|| io::Error::other("The board could not be added to Research."))?,
        );
    }
    if last.is_some() {
        *project = candidate;
    }
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    // Whole board files are opaque attachments. The payload exercises byte preservation.
    const BOARD: &[u8] = b"<?xml version=\"1.0\"?><ScappleDocument><Notes/></ScappleDocument>";

    fn find_label(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.visual_bounding_rect().center())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find_label(shape, label)),
            _ => None,
        }
    }

    fn binder_input(
        workspace: &mut Workspace,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        paths: &[PathBuf],
    ) -> egui::FullOutput {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(750.0, 650.0),
                )),
                events,
                dropped_files: paths
                    .iter()
                    .cloned()
                    .map(|path| egui::DroppedFile {
                        path: Some(path),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
            |ui| workspace.navigator(ui),
        )
    }

    fn label(output: &egui::FullOutput, text: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|shape| find_label(&shape.shape, text))
            .expect("text visible")
    }

    #[test]
    fn sci_04_board_drop_is_a_byte_preserved_research_attachment_after_reopen() -> io::Result<()> {
        let directory = std::env::temp_dir().join(format!("scribbler-scapple-{}", Uuid::new_v4()));
        std::fs::create_dir(&directory)?;
        let board = directory.join("Story board.SCAP");
        let project_path = directory.join("Scapple drop.scbr");
        std::fs::write(&board, BOARD)?;

        let mut workspace = Workspace::blank();
        let ctx = egui::Context::default();
        let output = binder_input(&mut workspace, &ctx, Vec::new(), &[]);
        let research = label(&output, "Research");
        binder_input(
            &mut workspace,
            &ctx,
            vec![egui::Event::PointerMoved(research)],
            std::slice::from_ref(&board),
        );
        assert!(workspace.dirty());
        assert!(workspace.save_project_at(project_path.clone(), false, false));
        let reopened = Project::read(project_path).unwrap();
        let item = &reopened
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .children[0];
        assert_eq!(item.title, "Story board");
        assert!(item.text.is_empty());
        assert!(!item.included);
        assert_eq!(item.attachments[0].name, "Story board.SCAP");
        assert_eq!(
            STANDARD.decode(&item.attachments[0].data_base64).unwrap(),
            BOARD
        );

        #[cfg(target_os = "macos")]
        {
            let mut viewer = crate::media_view::MediaViewer::default();
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(viewer.draw(ui, item, false));
            });
            label(&output, "This research file has no built-in preview.");
            label(&output, "Open Externally");
        }
        std::fs::remove_dir_all(directory)
    }

    #[test]
    fn sci_04_failed_batch_and_draft_drop_leave_existing_project_intact() -> io::Result<()> {
        let directory = std::env::temp_dir().join(format!("scribbler-scapple-{}", Uuid::new_v4()));
        std::fs::create_dir(&directory)?;
        let board = directory.join("Story board.scap");
        std::fs::write(&board, BOARD)?;
        let missing = directory.join("Missing.scap");
        let mut workspace = Workspace::blank();
        let existing = workspace.project.clone();
        let ctx = egui::Context::default();
        let output = binder_input(&mut workspace, &ctx, Vec::new(), &[]);
        let research = label(&output, "Research");
        let draft = label(&output, "Draft");
        binder_input(
            &mut workspace,
            &ctx,
            vec![egui::Event::PointerMoved(research)],
            &[board.clone(), missing],
        );
        assert_eq!(workspace.project, existing);
        assert!(!workspace.dirty());
        assert!(
            workspace
                .problem
                .as_deref()
                .unwrap()
                .contains("Missing.scap")
        );
        binder_input(
            &mut workspace,
            &ctx,
            vec![egui::Event::PointerMoved(draft)],
            std::slice::from_ref(&board),
        );
        assert_eq!(workspace.project, existing);
        assert!(!workspace.dirty());
        assert!(
            workspace
                .problem
                .as_deref()
                .unwrap()
                .contains("Drop Scapple boards into Research")
        );

        binder_input(
            &mut workspace,
            &ctx,
            vec![egui::Event::PointerMoved(research)],
            std::slice::from_ref(&board),
        );
        assert!(workspace.dirty());
        assert_ne!(workspace.project, existing);
        std::fs::remove_dir_all(directory)
    }

    #[test]
    fn scapple_preference_defaults_off_and_round_trips() {
        let mut preferences: scribbler::preferences::Preferences =
            serde_json::from_str("{}").unwrap();
        assert!(!preferences.scapple_first_lines_are_titles);
        preferences.scapple_first_lines_are_titles = true;
        let saved = serde_json::to_vec(&preferences).unwrap();
        let reopened: scribbler::preferences::Preferences = serde_json::from_slice(&saved).unwrap();
        assert!(reopened.scapple_first_lines_are_titles);
    }
}
