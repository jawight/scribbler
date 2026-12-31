use crate::{Workspace, pane_view::Location, scrivenings};
use eframe::egui::{self, Key, Modifiers};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Content {
    Single(Uuid),
    Combined(Vec<Uuid>),
    Ordinary(Vec<Uuid>),
    Compilable(crate::open_compilable_subdocuments::Selection),
    Flat(crate::open_compilable_subdocuments::Selection),
}

impl Workspace {
    fn selection_content_target(&self, ctx: &egui::Context) -> Option<Content> {
        let second = self.active_secondary && self.secondary.is_some();
        let pane = usize::from(second);
        let in_editor = self.opml_focused_editor == Some(second);
        if let Some(id) = self.scrivenings_sessions[pane].current
            && (in_editor
                || ctx.memory(|memory| {
                    memory.has_focus(scrivenings::body_id(id, second))
                        || memory.has_focus(scrivenings::title_id(id, second))
                }))
            && self.project.get(id).is_some()
        {
            return Some(Content::Single(id));
        }

        let group_selection = self
            .active_group_navigation_selection(second)
            .unwrap_or_default();
        let selection = if group_selection.is_empty() {
            self.sidebar_navigation_selection()
        } else {
            group_selection
        };

        let mut seen = HashSet::new();
        let selection: Vec<_> = selection
            .into_iter()
            .filter_map(|id| self.project.get(id))
            .filter(|item| seen.insert(item.id))
            .collect();
        match selection.as_slice() {
            [] => None,
            [item] => Some(Content::Single(item.id)),
            items => {
                let documents: Vec<_> = items
                    .iter()
                    .filter(|item| scrivenings::has_manuscript(item))
                    .map(|item| item.id)
                    .collect();
                match documents.as_slice() {
                    [] => None,
                    [id] => Some(Content::Single(*id)),
                    _ => Some(Content::Combined(documents)),
                }
            }
        }
    }

    pub(super) fn active_group_navigation_selection(&self, second: bool) -> Option<Vec<Uuid>> {
        if self.opml_focused_editor != Some(second) {
            return None;
        }
        self.group_navigation_selection(second)
    }

    pub(super) fn group_navigation_selection(&self, second: bool) -> Option<Vec<Uuid>> {
        if let Some(flat) = self.flat_selection(second)
            && matches!(
                flat.view,
                crate::text_group_navigation::View::Corkboard
                    | crate::text_group_navigation::View::Outline
            )
        {
            return Some(
                self.board
                    .duplicate_selection(crate::board_view::MULTIPLE_SELECTION, second),
            );
        }
        if self.collection_location(second).is_some() {
            return (self.collection_editor_mode(second)
                != Some(crate::text_group_navigation::View::Scrivenings))
            .then(|| self.collection_merge_selection(second).unwrap_or_default());
        }
        if matches!(
            self.editor_mode(second),
            Some(
                crate::text_group_navigation::View::Corkboard
                    | crate::text_group_navigation::View::Outline
            )
        ) {
            let location = self.pane_location(second)?;
            let group = if location.selection.len() > 1 {
                crate::board_view::MULTIPLE_SELECTION
            } else {
                location.primary
            };
            return Some(self.board.duplicate_selection(group, second));
        }
        None
    }

    pub(super) fn sidebar_navigation_selection(&self) -> Vec<Uuid> {
        if let Some(selection) = self.sidebar_duplicate_selection() {
            selection.1
        } else if self.sidebar_navigation_is_collection() {
            Vec::new()
        } else if let Some(id) = self.binder_reveal_selection {
            vec![id]
        } else if self.detached_binder_anchor.is_some()
            || !self.detached_binder_selection.is_empty()
        {
            self.sidebar_navigation_order()
                .into_iter()
                .filter(|id| self.detached_binder_selection.contains(id))
                .collect()
        } else if !self.binder_selection.is_empty() {
            self.selection_ids()
        } else {
            self.binder_anchor.or(self.selected).into_iter().collect()
        }
    }

    fn open_selection_content(&mut self, ctx: &egui::Context, content: Content) {
        let second = self.active_secondary && self.secondary.is_some();
        let pane = usize::from(second);
        let (primary, selection) = match &content {
            Content::Single(id) => (*id, Vec::new()),
            Content::Combined(documents) | Content::Ordinary(documents) => {
                (documents[0], documents.clone())
            }
            Content::Compilable(_) | Content::Flat(_) => return,
        };
        let target = Some(Location {
            primary,
            selection,
            ordinary_selection: false,
            content: None,
        });
        if target != self.pane_location(second) {
            self.explicit_text_view[pane] = None;
        }
        self.open_location(target, second);
        let single = matches!(content, Content::Single(_));
        self.selection_content[pane] = Some(content);
        if single {
            self.focus_opened_editor(ctx, second, primary);
        } else {
            ctx.memory_mut(|memory| memory.request_focus(scrivenings::body_id(primary, second)));
            self.opml_focused_editor = Some(second);
            ctx.request_repaint();
        }
    }

    pub(super) fn selection_content_menu(&mut self, ui: &mut egui::Ui) {
        let content = self.selection_content_target(ui.ctx());
        if ui
            .add_enabled(
                content.is_some(),
                egui::Button::new("Selection").shortcut_text("⌘4"),
            )
            .clicked()
            && let Some(content) = content
        {
            self.open_selection_content(ui.ctx(), content);
            ui.close();
        }
    }

    pub(super) fn selection_content_shortcut(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|input| {
            input.modifiers.matches_exact(Modifiers::COMMAND)
                && input.consume_key(Modifiers::COMMAND, Key::Num4)
        }) && let Some(content) = self.selection_content_target(ctx)
        {
            self.open_selection_content(ctx, content);
        }
    }

    pub(super) fn render_selection_content(&mut self, ui: &mut egui::Ui, second: bool) -> bool {
        let Some(Content::Combined(documents)) = &self.selection_content[usize::from(second)]
        else {
            return false;
        };
        let documents = documents.clone();
        let sections = documents
            .iter()
            .copied()
            .filter(|id| self.project.get(*id).is_some())
            .map(|id| scrivenings::Section { id, depth: 0 })
            .collect();
        self.media_viewer.leave_pane(second);
        self.board.leave(second);
        self.render_scrivenings(
            ui,
            sections,
            ("selection content", &documents, second),
            second,
            None,
            false,
            None,
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collection_editor::SidebarRouting, text_group_navigation::View,
        typewriter::tests::workspace_frame,
    };
    use scribbler::project::{Item, Kind};

    fn fixture() -> (Workspace, [Uuid; 4]) {
        let mut workspace = Workspace::blank();
        let initial = workspace.selected.unwrap();
        let mut folder = Item::new("Folder", Kind::Folder);
        folder.text = "Folder body".into();
        let mut first = Item::new("First", Kind::Text);
        first.text = "First body".into();
        let mut second = Item::new("Second", Kind::Text);
        second.text = "Second body".into();
        let ids = [initial, folder.id, first.id, second.id];
        folder.children.extend([first, second]);
        workspace.project.items[0].children.push(folder);
        (workspace, ids)
    }

    fn shortcut(workspace: &mut Workspace, ctx: &egui::Context) -> egui::FullOutput {
        let modifiers = Modifiers::COMMAND;
        ctx.run_ui(
            egui::RawInput {
                modifiers,
                events: vec![egui::Event::Key {
                    key: Key::Num4,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |ui| {
                workspace.selection_content_shortcut(ctx);
                workspace.editor_content(ui, workspace.active_secondary);
            },
        )
    }

    #[test]
    fn go_to_selection_content_menu_opens_folder_body_then_normal_open_restores_corkboard() {
        let (mut workspace, [initial, folder, _, _]) = fixture();
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        workspace.set_preferred_group_view(false, View::Corkboard);
        workspace.explicit_text_view[0] = Some((initial, View::Outline));
        workspace.collections.routing = SidebarRouting::Neither;
        workspace.select_binder_row(folder, Modifiers::NONE, &[folder]);
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.navigation_toolbar_commands(ui);
                },
            )
        };
        let mut output = frame(&mut workspace, vec![]);
        for label in ["Go To", "Selection"] {
            let position = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing button {label}"));
            for pressed in [true, false] {
                frame(
                    &mut workspace,
                    vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            output = frame(&mut workspace, vec![]);
        }
        assert_eq!(workspace.selected, Some(folder));
        assert_eq!(workspace.editor_mode(false), Some(View::Document));
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, false));
        assert!(egui::TextEdit::load_state(&ctx, scrivenings::body_id(folder, false)).is_some());
        assert_eq!(workspace.project.get(folder).unwrap().text, "Folder body");
        assert_eq!(workspace.preferred_group_view(false), View::Corkboard);
        workspace.open_in_pane(Some(folder), false);
        assert_eq!(workspace.editor_mode(false), Some(View::Corkboard));
    }

    #[test]
    fn go_to_selection_content_routes_to_each_active_split_independent_of_binder() {
        let (mut workspace, [initial, _, first, second]) = fixture();
        let ctx = egui::Context::default();
        workspace.open_in_pane(Some(initial), true);
        workspace.collections.routing = SidebarRouting::Opposite;
        for (active, item) in [(false, first), (true, second)] {
            workspace.active_secondary = active;
            workspace.select_binder_row(item, Modifiers::NONE, &[first, second]);
            assert_ne!(workspace.pane_location(active).unwrap().primary, item);
            assert_eq!(workspace.pane_location(!active).unwrap().primary, item);
            shortcut(&mut workspace, &ctx);
            assert_eq!(workspace.pane_location(active).unwrap().primary, item);
            assert_eq!(workspace.pane_location(!active).unwrap().primary, item);
            assert_eq!(workspace.active_secondary, active);
            assert_eq!(workspace.collections.routing, SidebarRouting::Opposite);
        }
    }

    #[test]
    fn go_to_selection_content_combines_selected_bodies_then_isolates_focused_segment() {
        let (mut workspace, [_, _, first, second]) = fixture();
        let ctx = egui::Context::default();
        workspace.set_preferred_group_view(false, View::Outline);
        workspace.select_binder_row(first, Modifiers::NONE, &[first, second]);
        workspace.select_binder_row(second, Modifiers::SHIFT, &[first, second]);
        shortcut(&mut workspace, &ctx);

        assert_eq!(workspace.editor_mode(false), Some(View::Scrivenings));
        assert_eq!(workspace.preferred_group_view(false), View::Outline);
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, false));
        assert_eq!(workspace.formatting_editors.continuous[0], [first, second]);
        let body = scrivenings::body_id(second, false);
        ctx.memory_mut(|memory| memory.request_focus(body));
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, false));
        assert_eq!(workspace.scrivenings_sessions[0].current, Some(second));

        shortcut(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(second));
        assert!(workspace.binder_selection.is_empty());
        assert_eq!(workspace.editor_mode(false), Some(View::Document));
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, false));
        assert_eq!(workspace.scrivenings_sessions[0].current, None);
        assert!(ctx.memory(|memory| memory.has_focus(body)));
    }

    #[test]
    fn go_to_selection_content_secondary_combined_view_preserves_primary_and_split_history() {
        let (mut workspace, [initial, _, first, second]) = fixture();
        let ctx = egui::Context::default();
        workspace.open_in_pane(Some(initial), true);
        workspace.collections.routing = SidebarRouting::Primary;
        workspace.select_binder_row(first, Modifiers::NONE, &[first, second]);
        workspace.select_binder_row(second, Modifiers::SHIFT, &[first, second]);
        let primary = workspace.pane_location(false);
        shortcut(&mut workspace, &ctx);
        assert_eq!(workspace.pane_location(false), primary);
        assert_eq!(workspace.editor_mode(true), Some(View::Scrivenings));
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, true));
        assert_eq!(workspace.formatting_editors.continuous[1], [first, second]);

        workspace.step_pane_history(true, false);
        assert_eq!(workspace.secondary, Some(initial));
        workspace.step_pane_history(true, true);
        assert_eq!(workspace.editor_mode(true), Some(View::Scrivenings));
        assert_eq!(workspace.pane_location(false), primary);
        assert_eq!(
            workspace.pane_location(true).unwrap().selection,
            [first, second]
        );
    }

    #[test]
    fn go_to_selection_content_handles_media_mixed_empty_and_locked_editor() {
        let (mut workspace, [initial, folder, first, _]) = fixture();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let directory =
            std::env::temp_dir().join(format!("scribbler-selection-content-{}", Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("fixture.png");
        image::RgbImage::from_pixel(1, 1, image::Rgb([255, 0, 0]))
            .save(&path)
            .unwrap();
        let media = scribbler::interchange::import_file(&path).unwrap();
        let media_id = media.id;
        workspace.project.items[1].children.push(media);
        workspace.collections.routing = SidebarRouting::Neither;
        workspace.editor_lock.panes[0] = true;
        workspace.select_binder_row(media_id, Modifiers::NONE, &[media_id, first]);
        assert_eq!(workspace.selected, Some(initial));
        let output = shortcut(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(media_id));
        assert!(!workspace.editor_lock.panes[0]);
        let accessibility = output.platform_output.accesskit_update.unwrap();
        assert!(
            accessibility
                .nodes
                .iter()
                .any(|(id, _)| *id == accessibility.focus),
            "Go To Selection must not focus a manuscript widget absent from a media preview"
        );
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, false));
        assert!(workspace.project.get(media_id).unwrap().text.is_empty());
        assert!(egui::TextEdit::load_state(&ctx, scrivenings::body_id(media_id, false)).is_none());
        workspace.step_pane_history(false, false);
        assert_eq!(workspace.selected, Some(initial));

        workspace.select_binder_row(media_id, Modifiers::NONE, &[folder, first, media_id]);
        workspace.select_binder_row(folder, Modifiers::SHIFT, &[folder, first, media_id]);
        shortcut(&mut workspace, &ctx);
        workspace_frame(&ctx, vec![], |ui| workspace.editor_content(ui, false));
        assert_eq!(workspace.formatting_editors.continuous[0], [folder, first]);

        workspace.select_binder_row(media_id, Modifiers::NONE, &[media_id]);
        workspace.select_binder_row(media_id, Modifiers::COMMAND, &[media_id]);
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("binder row")));
        assert!(workspace.selection_content_target(&ctx).is_none());
        let current = workspace.pane_location(false);
        shortcut(&mut workspace, &ctx);
        assert_eq!(workspace.pane_location(false), current);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
