use eframe::egui;
use scribbler::project::{Item, Project};
use uuid::Uuid;

use crate::{ProjectEdit, Workspace};

pub(super) const LABEL: &str = "Include in Compile";

pub(super) struct Request {
    pub ids: Vec<Uuid>,
    pub included: bool,
}

pub(super) struct Change {
    ids: Vec<Uuid>,
    included: bool,
}

impl Change {
    pub(super) fn can_apply(&self, project: &Project, redo: bool) -> bool {
        let expected = self.included != redo;
        self.ids.iter().all(|id| {
            project
                .get(*id)
                .is_some_and(|item| item.is_compile_document() && item.included == expected)
        })
    }

    pub(super) fn apply(&self, project: &mut Project, redo: bool) -> bool {
        if !self.can_apply(project, redo) {
            return false;
        }
        let included = if redo { self.included } else { !self.included };
        for id in &self.ids {
            let item = project.get_mut(*id).expect("validated Compile item");
            item.included = included;
            item.mark_modified();
        }
        true
    }
}

pub(super) fn checkbox(ui: &mut egui::Ui, item: &Item) -> Option<bool> {
    if !item.is_compile_document() {
        ui.label("");
        return None;
    }
    let mut included = item.included;
    ui.push_id(("compile inclusion", item.id), |ui| {
        ui.checkbox(&mut included, "")
            .on_hover_text("Option-click to change visible rows or the current selection")
            .changed()
    })
    .inner
    .then_some(included)
}

impl Workspace {
    pub(super) fn apply_outline_compile_inclusion(
        &mut self,
        request: Option<Request>,
        ctx: &egui::Context,
    ) {
        let Some(request) = request else { return };
        let ids: Vec<_> = request
            .ids
            .into_iter()
            .filter(|id| {
                self.project.get(*id).is_some_and(|item| {
                    item.is_compile_document() && item.included != request.included
                })
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        let change = Change {
            ids,
            included: request.included,
        };
        if change.apply(&mut self.project, true) {
            self.binder_undo.push(ProjectEdit::CompileInclusion(change));
            self.binder_redo.clear();
            self.refresh_project_search(true);
            self.edited();
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, Pos2};
    use scribbler::{
        project::{Attachment, Kind},
        project_search::{SearchCompileMode, SearchField, SearchOptions, search},
    };

    struct Fixture {
        ctx: egui::Context,
        workspace: Workspace,
        scope: Uuid,
        parent: Uuid,
        child: Uuid,
        draft_note: Uuid,
        draft_other: Uuid,
        media: Uuid,
        research: Uuid,
        research_folder: Uuid,
        research_note: Uuid,
    }

    impl Fixture {
        fn new() -> Self {
            let mut workspace = Workspace::blank();
            workspace.startup = false;
            workspace.inspector = false;
            let text = |title: &str| {
                let mut item = Item::new(title, Kind::Text);
                item.text = title.into();
                item
            };

            let mut scope = Item::new("Compile scope", Kind::Folder);
            let mut parent = Item::new("First Parent", Kind::Folder);
            let child = text("Nested Child");
            let draft_note = text("Draft Match");
            let draft_other = text("Other Draft Note");
            let mut media = Item::new("Research Attachment", Kind::Text);
            media.attachments.push(Attachment {
                name: "notes.unknown".into(),
                data_base64: "d2l0bmVzcw==".into(),
            });
            let ids = (
                scope.id,
                parent.id,
                child.id,
                draft_note.id,
                draft_other.id,
                media.id,
            );
            parent.children.push(child);
            scope.children = vec![parent, draft_note, draft_other, media];
            workspace.project.items[0].children = vec![scope];

            let research = workspace.project.items[1].id;
            let research_folder = Item::new("Outside Folder", Kind::Folder);
            let research_note = text("Outside Note");
            let outside = (research_folder.id, research_note.id);
            workspace.project.items[1].children = vec![research_folder, research_note];

            let mut app = Self {
                ctx: Default::default(),
                workspace,
                scope: ids.0,
                parent: ids.1,
                child: ids.2,
                draft_note: ids.3,
                draft_other: ids.4,
                media: ids.5,
                research,
                research_folder: outside.0,
                research_note: outside.1,
            };
            app.ctx.enable_accesskit();
            app.open(app.scope);
            app.workspace.compile_settings.scope = Some(app.scope);
            app.workspace.project.compile_settings = Some(app.workspace.compile_settings.clone());
            app
        }

        fn open(&mut self, group: Uuid) {
            self.workspace.open_in_pane(Some(group), false);
            self.workspace.cards = false;
            self.workspace.continuous[0] = false;
        }

        fn draw(&mut self, events: Vec<Event>, modifiers: Modifiers) -> egui::FullOutput {
            self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(1200.0, 820.0),
                    )),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ui| {
                    self.workspace.project_metadata_history_shortcut(ui);
                    self.workspace.editor_content(ui, false);
                },
            )
        }

        fn frame(&mut self) -> egui::FullOutput {
            self.draw(Vec::new(), Modifiers::NONE)
        }

        fn click(&mut self, pos: Pos2, modifiers: Modifiers) {
            let button = |pressed| Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            };
            self.draw(vec![Event::PointerMoved(pos), button(true)], modifiers);
            self.draw(vec![button(false)], modifiers);
            self.frame();
        }

        fn click_label(&mut self, label: &str, index: usize, modifiers: Modifiers) {
            self.frame();
            let frame = self.frame();
            let pos = if label == "Columns" {
                crate::toolbar_icons::control_position(&frame, label).unwrap()
            } else {
                labels(&frame, label)[index].center()
            };
            self.click(pos, modifiers);
        }

        fn show_column(&mut self) {
            self.click_label("Columns", 0, Modifiers::NONE);
            self.click_label(LABEL, 0, Modifiers::NONE);
            assert!(
                self.workspace
                    .project
                    .group_views
                    .outline_columns
                    .compile_inclusion
            );
        }

        fn toggle(&mut self, title: &str, modifiers: Modifiers) {
            self.frame();
            let output = self.frame();
            let column = labels(&output, LABEL)[0];
            let row = labels(&output, title)
                .into_iter()
                .find(|row| row.center().y > column.center().y)
                .expect("visible Outliner row");
            self.click(egui::pos2(column.left() + 8.0, row.center().y), modifiers);
        }

        fn flag(&self, id: Uuid) -> bool {
            self.workspace.project.get(id).unwrap().included
        }
    }

    fn labels(output: &egui::FullOutput, label: &str) -> Vec<egui::Rect> {
        fn collect(shape: &egui::Shape, label: &str, found: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    found.push(text.visual_bounding_rect())
                }
                egui::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| collect(shape, label, found))
                }
                _ => {}
            }
        }
        let mut found = Vec::new();
        for shape in &output.shapes {
            collect(&shape.shape, label, &mut found);
        }
        found
    }

    #[test]
    fn oci_01_through_03_shared_flags_persist_without_changing_compile_scope() -> std::io::Result<()>
    {
        let mut app = Fixture::new();
        assert!(labels(&app.frame(), LABEL).is_empty());
        app.show_column();
        app.toggle("First Parent", Modifiers::NONE);
        app.click_label("▸", 0, Modifiers::NONE);
        assert!(!app.flag(app.parent));
        assert!(app.flag(app.child));
        assert!(!labels(&app.frame(), "Nested Child").is_empty());
        app.toggle("Draft Match", Modifiers::NONE);

        assert_eq!(app.workspace.compile_settings.scope, Some(app.scope));
        let items = app.workspace.default_compile_selection();
        assert!(items.contains(&app.child));
        assert!(!items.contains(&app.parent));
        assert!(!items.contains(&app.draft_note));
        let mut options = SearchOptions::default();
        options.field = SearchField::Title;
        options.compile_mode = SearchCompileMode::Excluded;
        let results = search(&app.workspace.project, "Draft Match", options);
        assert_eq!(
            results.iter().map(|item| item.id).collect::<Vec<_>>(),
            [app.draft_note]
        );

        app.open(app.research);
        app.toggle("Outside Folder", Modifiers::NONE);
        app.toggle("Outside Note", Modifiers::NONE);
        assert!(!app.flag(app.research_folder));
        assert!(!app.flag(app.research_note));
        assert_eq!(app.workspace.compile_settings.scope, Some(app.scope));

        let path =
            std::env::temp_dir().join(format!("scribbler-oci-{}.scbr", Uuid::new_v4()));
        assert!(app.workspace.save_project_at(path.clone(), false, false));
        let reopened = Project::read(&path).unwrap();
        std::fs::remove_file(path)?;
        assert!(reopened.group_views.outline_columns.compile_inclusion);
        assert_eq!(
            reopened.compile_settings.as_ref().unwrap().scope,
            Some(app.scope)
        );
        for id in [
            app.parent,
            app.draft_note,
            app.research_folder,
            app.research_note,
        ] {
            assert!(!reopened.get(id).unwrap().included);
        }
        assert_eq!(reopened.get(app.child).unwrap().text, "Nested Child");
        assert!(reopened.get(app.child).unwrap().included);
        assert_eq!(reopened.get(app.parent).unwrap().children[0].id, app.child);
        Ok(())
    }

    #[test]
    fn oci_04_option_click_and_undo_respect_selection_and_collapsed_rows() {
        let mut app = Fixture::new();
        app.show_column();
        app.toggle("First Parent", Modifiers::ALT);
        for id in [app.parent, app.draft_note, app.draft_other] {
            assert!(!app.flag(id));
        }
        for id in [app.child, app.media] {
            assert!(app.flag(id));
        }
        assert!(!app.workspace.project.items[0].is_compile_document());

        let command = Modifiers::COMMAND | Modifiers::MAC_CMD;
        let key = |modifiers| Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        app.draw(vec![key(command)], command);
        app.frame();
        for id in [app.parent, app.draft_note, app.draft_other] {
            assert!(app.flag(id));
        }

        app.click_label("Select", 0, Modifiers::NONE);
        app.click_label("Select", 1, command);
        app.toggle("Draft Match", Modifiers::ALT);
        assert!(!app.flag(app.parent));
        assert!(!app.flag(app.draft_note));
        assert!(app.flag(app.draft_other));
        assert!(app.flag(app.child));
        assert!(app.flag(app.media));

        app.workspace.board.request_find(false);
        app.frame();
        app.draw(vec![Event::Text("Draft Match".into())], Modifiers::NONE);
        assert!(app.workspace.board.filtered(&[app.scope], false, false));
        assert!(labels(&app.frame(), "First Parent").is_empty());
        app.toggle("Draft Match", Modifiers::ALT);
        assert!(app.flag(app.draft_note));
        assert!(!app.flag(app.parent));
        assert!(app.flag(app.draft_other));
    }
}
