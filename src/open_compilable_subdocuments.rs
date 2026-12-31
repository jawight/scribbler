use std::collections::HashSet;

use eframe::egui;
use scribbler::project::{Item, Project};
use uuid::Uuid;

use crate::{Workspace, selection_content::Content, text_group_navigation::View};

pub(super) struct Request {
    project: Uuid,
    second: bool,
    selection: Selection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    pub(super) items: Vec<Uuid>,
    pub(super) view: View,
}

fn compilable_items(project: &Project, roots: &[Uuid], include_roots: bool) -> Vec<Uuid> {
    fn visit(
        items: &[Item],
        roots: &HashSet<Uuid>,
        include_roots: bool,
        inside: bool,
        result: &mut Vec<Uuid>,
    ) {
        for item in items {
            let root = roots.contains(&item.id) && !item.children.is_empty();
            if (inside || (root && include_roots)) && item.included && item.is_compile_document() {
                result.push(item.id);
            }
            visit(&item.children, roots, include_roots, inside || root, result);
        }
    }

    let mut items = Vec::new();
    visit(
        &project.items,
        &roots.iter().copied().collect(),
        include_roots,
        false,
        &mut items,
    );
    items
}

impl Workspace {
    pub(super) fn flat_selection(&self, second: bool) -> Option<&Selection> {
        match &self.selection_content[usize::from(second)] {
            Some(Content::Compilable(selection) | Content::Flat(selection)) => Some(selection),
            _ => None,
        }
    }

    pub(super) fn open_compilable_subdocuments_menu(&mut self, ui: &mut egui::Ui) {
        let second = self.active_secondary && self.secondary.is_some();
        let roots = self
            .active_group_navigation_selection(second)
            .unwrap_or_else(|| self.sidebar_navigation_selection());
        let include_roots = self.preferences.scrivenings.include_group_text;
        let items = compilable_items(&self.project, &roots, include_roots);
        let label = if include_roots {
            "With Compilable Documents"
        } else {
            "With Compilable Subdocuments"
        };
        if ui
            .add_enabled(!items.is_empty(), egui::Button::new(label))
            .clicked()
        {
            self.pending_compilable_selection = Some(Request {
                project: self.project.id,
                second,
                selection: Selection {
                    items,
                    view: self.preferred_group_view(second),
                },
            });
            ui.close();
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn finish_open_compilable_subdocuments(&mut self, ctx: &egui::Context) {
        let Some(Request {
            project,
            second,
            selection,
        }) = self.pending_compilable_selection.take()
        else {
            return;
        };
        if self.project.id != project
            || (second && self.secondary.is_none())
            || self.problem.is_some()
        {
            return;
        }
        self.commit_outline_before_editor_open(second);
        self.copyholders.clear_editor_snapshot(second);
        let pane = usize::from(second);
        self.scrivenings_sessions[pane] = Default::default();
        self.editor_lock.scrivenings_jump[pane] = None;
        self.enclosing_group_caret[pane] = None;
        self.selection_content[pane] = Some(Content::Compilable(selection));
        self.find.clear_match();
        self.opml_focused_editor = Some(second);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Key, Modifiers};
    use scribbler::project::Kind;

    struct Harness {
        workspace: Workspace,
        ctx: egui::Context,
        frame: eframe::Frame,
        first: Uuid,
        second: Uuid,
        included: [Uuid; 2],
        excluded: [Uuid; 2],
    }

    impl Harness {
        fn new() -> Self {
            let mut workspace = Workspace::blank();
            workspace.binder_visible = true;
            workspace.preferences.scrivenings.include_group_text = false;
            workspace.set_preferred_group_view(false, View::Scrivenings);
            let mut first = Item::new("Group One", Kind::Folder);
            first.text = "Enclosing body".into();
            first.included = true;
            let mut second = Item::new("Group Two", Kind::Folder);
            let mut alpha = Item::new("Alpha section", Kind::Text);
            alpha.text = "Alpha manuscript".into();
            let mut beta = Item::new("Beta section", Kind::Text);
            beta.text = "Beta manuscript".into();
            let included = [alpha.id, beta.id];
            let mut note = Item::new("Private note", Kind::Text);
            note.text = "Private note body".into();
            note.included = false;
            let mut excluded_folder = Item::new("Excluded container", Kind::Folder);
            excluded_folder.included = false;
            let excluded = [note.id, excluded_folder.id];
            excluded_folder.children.push(alpha);
            first.children.extend([note, excluded_folder]);
            second.children.push(beta);
            let [first_id, second_id] = [first.id, second.id];
            workspace.project.items[0].children.extend([first, second]);
            Self {
                workspace,
                ctx: Default::default(),
                frame: eframe::Frame::_new_kittest(),
                first: first_id,
                second: second_id,
                included,
                excluded,
            }
        }

        fn run(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 1000.0),
                )),
                events,
                ..Default::default()
            };
            self.ctx.run_ui(input, |ui| {
                eframe::App::ui(&mut self.workspace, ui, &mut self.frame)
            })
        }

        fn click(&mut self, label: &str) {
            let result = self.run(vec![]);
            let pos = result
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"));
            self.run(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.run(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
        }

        fn open_compilable(&mut self, label: &str) {
            for item in ["Navigate", "Open", label] {
                self.click(item);
            }
        }

        fn view(&mut self, key: Key) {
            self.run(vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                modifiers: Modifiers::COMMAND,
                pressed: true,
                repeat: false,
            }]);
        }
    }

    #[test]
    fn open_compilable_subdocuments_ocs_01_preserves_binder_and_flags_across_views() {
        let mut harness = Harness::new();
        harness
            .workspace
            .select_binder_row(harness.first, Modifiers::NONE, &[harness.first]);
        let original = harness.workspace.project.items[0].clone();
        harness.open_compilable("With Compilable Subdocuments");
        let output = harness.run(vec![]);
        assert_eq!(
            harness.workspace.flat_selection(false).unwrap().items,
            [harness.included[0]]
        );
        let contains = |label| {
            output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)
        })
        };
        assert!(contains("Alpha manuscript"));
        assert!(!contains("Private note body"));
        harness.view(Key::Num3);
        assert_eq!(harness.workspace.editor_mode(false), Some(View::Outline));
        assert_eq!(
            harness.workspace.outline_scope(false).unwrap(),
            [harness.included[0]]
        );
        assert_eq!(harness.workspace.selected, Some(harness.first));
        assert_eq!(harness.workspace.project.items[0], original);
    }

    #[test]
    fn open_compilable_subdocuments_ocs_02_combines_roots_and_normal_open_clears_filter() {
        let mut harness = Harness::new();
        harness.workspace.select_binder_row(
            harness.first,
            Modifiers::NONE,
            &[harness.first, harness.second],
        );
        harness.workspace.select_binder_row(
            harness.second,
            Modifiers::CTRL | Modifiers::COMMAND,
            &[harness.first, harness.second],
        );
        harness.open_compilable("With Compilable Subdocuments");
        assert_eq!(
            harness.workspace.flat_selection(false).unwrap().items,
            harness.included
        );
        harness.view(Key::Num2);
        assert_eq!(harness.workspace.editor_mode(false), Some(View::Corkboard));
        harness.workspace.select_binder_row(
            harness.first,
            Modifiers::NONE,
            &[harness.first, harness.second],
        );
        assert!(harness.workspace.flat_selection(false).is_none());
        assert_eq!(
            harness.workspace.editor_mode(false),
            Some(View::Scrivenings)
        );
        harness.run(vec![]);
        assert!(
            harness
                .ctx
                .read_response(crate::scrivenings::body_id(harness.excluded[0], false))
                .is_some()
        );
        assert!(
            !harness
                .workspace
                .project
                .get(harness.excluded[0])
                .unwrap()
                .included
        );
    }

    #[test]
    fn open_compilable_subdocuments_pref_and_overlapping_roots() {
        let mut harness = Harness::new();
        assert!(
            compilable_items(&harness.workspace.project, &[harness.included[0]], false).is_empty()
        );
        assert_eq!(
            compilable_items(
                &harness.workspace.project,
                &[harness.excluded[1], harness.first],
                false
            ),
            [harness.included[0]]
        );
        harness.workspace.preferences.scrivenings.include_group_text = true;
        harness
            .workspace
            .select_binder_row(harness.first, Modifiers::NONE, &[harness.first]);
        harness.open_compilable("With Compilable Documents");
        assert_eq!(
            harness.workspace.flat_selection(false).unwrap().items,
            [harness.first, harness.included[0]]
        );
    }
}
