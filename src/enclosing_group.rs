use crate::{
    Workspace, beep, find_view, scrivenings, selection_content::Content,
    text_group_navigation::View,
};
use eframe::egui::{self, Id, Key, Modifiers};
use scribbler::{project::Kind, project_search::ancestor_path};
use uuid::Uuid;

const MODIFIERS: Modifiers = Modifiers::CTRL.plus(Modifiers::COMMAND);

#[derive(Clone, Copy)]
struct CommandFocus {
    widget: Id,
    editor: Option<bool>,
}

#[derive(Clone, Copy)]
struct Destination {
    source: Uuid,
    parent: Uuid,
}

fn focus_key(ctx: &egui::Context) -> Id {
    Id::new(("enclosing group focus", ctx.viewport_id()))
}

pub(super) fn focused_widget_in(ui: &egui::Ui) -> Option<Id> {
    let focused = ui
        .memory(|memory| memory.focused())
        .filter(|_| ui.is_enabled())?;
    let inside = ui.ctx().viewport(|viewport| {
        viewport
            .this_pass
            .widgets
            .get(focused)
            .or_else(|| viewport.prev_pass.widgets.get(focused))
            .is_some_and(|widget| {
                widget.layer_id == ui.layer_id()
                    && ui
                        .max_rect()
                        .intersect(ui.clip_rect())
                        .contains(widget.interact_rect.center())
            })
    });
    inside.then_some(focused)
}

impl Workspace {
    pub(super) fn remember_enclosing_group_focus(&self, ui: &egui::Ui, editor: Option<bool>) {
        if editor.is_some() && self.copyholders.navigation_focus(ui.ctx()).is_some() {
            self.forget_enclosing_group_focus_in(ui);
            return;
        }
        if let Some(widget) = focused_widget_in(ui) {
            let key = focus_key(ui.ctx());
            ui.data_mut(|data| data.insert_temp(key, CommandFocus { widget, editor }));
        }
    }

    pub(super) fn forget_enclosing_group_focus_in(&self, ui: &egui::Ui) {
        if focused_widget_in(ui).is_some() {
            let key = focus_key(ui.ctx());
            ui.data_mut(|data| data.remove::<CommandFocus>(key));
        }
    }

    fn enclosing_group_has_focus(
        &self,
        ctx: &egui::Context,
        second: bool,
        from_menu: bool,
    ) -> bool {
        let key = focus_key(ctx);
        ctx.data(|data| data.get_temp::<CommandFocus>(key))
            .is_some_and(|focus| {
                focus.editor.is_none_or(|editor| editor == second)
                    && self.copyholders.navigation_focus(ctx).is_none()
                    && (ctx.memory(|memory| memory.has_focus(focus.widget))
                        || (from_menu && egui::Popup::is_any_open(ctx)))
            })
    }

    fn enclosing_group_destination(&self, second: bool) -> Option<Destination> {
        let parent_of = |item| ancestor_path(&self.project, item)?.last().copied();
        if self.focus.is_some() {
            let source = self.scrivenings_sessions[0].current.or(self.selected)?;
            return Some(Destination {
                source,
                parent: parent_of(source)?,
            });
        }
        let location = self.pane_location(second)?;
        if self.is_collection(location.primary) {
            return None;
        }
        let loaded = match &self.selection_content[usize::from(second)] {
            Some(Content::Combined(items)) => items.clone(),
            _ if !second && location.selection.len() > 1 => self.selection_ids(),
            _ => vec![location.primary],
        };
        let (&source, remaining) = loaded.split_first()?;
        let parent = parent_of(source)?;
        remaining
            .iter()
            .all(|id| parent_of(*id) == Some(parent))
            .then_some(Destination { source, parent })
    }

    fn open_enclosing_group(
        &mut self,
        ctx: &egui::Context,
        second: bool,
        Destination { source, parent }: Destination,
    ) {
        if self.focus.is_some() {
            let Some(item) = self.project.get(parent) else {
                beep();
                return;
            };
            let mut documents: Vec<_> = Self::text_descendants(item)
                .into_iter()
                .map(|item| item.id)
                .collect();
            if documents.is_empty() {
                beep();
                return;
            }
            if self.preferences.scrivenings.include_group_text
                && item.kind == Kind::Text
                && item.is_compile_document()
            {
                documents.insert(0, parent);
            }
            let landing = if documents.contains(&source) {
                source
            } else {
                documents[0]
            };
            self.open_in_pane(Some(parent), false);
            self.selection_content[0] = Some(Content::Combined(documents));
            self.request_enclosing_group_caret(ctx, false, landing);
            return;
        }

        let Some(item) = self.project.get(source) else {
            return;
        };
        let Some(group) = self.project.get(parent) else {
            return;
        };
        let locked = self.item_can_lock_group_view(group).then_some(group.locked_group_view).flatten();
        let mut view = locked.unwrap_or_else(|| self.preferred_group_view(second));
        let fall_back_to_card = locked.is_none()
            && view == View::Scrivenings
            && (item.kind != Kind::Text || !item.is_compile_document());
        if fall_back_to_card {
            view = View::Corkboard;
        }
        let in_session = view == View::Scrivenings
            && scrivenings::sections(group, self.preferences.scrivenings.include_group_text)
                .iter()
                .any(|section| section.id == source);
        let pane = usize::from(second);
        self.editor_lock.panes[pane] = false;
        self.explicit_text_view[pane] = None;
        self.board.leave(second);
        self.open_in_pane(Some(parent), second);
        if fall_back_to_card {
            self.set_preferred_group_view(second, view);
        }
        if locked.is_none() {
            self.explicit_text_view[pane] = Some((parent, view));
        }
        self.opml_focused_editor = Some(second);
        match view {
            View::Scrivenings if in_session => {
                self.request_enclosing_group_caret(ctx, second, source);
            }
            View::Scrivenings if locked.is_none() => {
                self.open_in_pane(Some(source), second);
                self.selection_content[pane] = Some(Content::Single(source));
                if let Some(item) = self.project.get(source) {
                    find_view::select_editor(
                        ctx,
                        scrivenings::body_id(source, second),
                        &item.text,
                        0..0,
                    );
                }
            }
            View::Corkboard | View::Outline => self.board.focus_group_item(parent, second, source),
            View::Document => self.focus_opened_editor(ctx, second, parent),
            View::Scrivenings => {}
        }
        ctx.request_repaint();
    }

    fn request_enclosing_group_caret(&mut self, ctx: &egui::Context, second: bool, document: Uuid) {
        let pane = usize::from(second);
        self.editor_lock.scrivenings_jump[pane] = Some(document);
        self.enclosing_group_caret[pane] = Some(document);
        ctx.request_repaint();
    }

    pub(super) fn enclosing_group_menu(&mut self, ui: &mut egui::Ui) {
        let second = self.focus.is_none() && self.active_secondary;
        let destination = (self.focus.is_some()
            || self.enclosing_group_has_focus(ui.ctx(), second, true))
        .then(|| self.enclosing_group_destination(second))
        .flatten();
        if ui
            .add_enabled(
                destination.is_some(),
                egui::Button::new("Enclosing Group").shortcut_text("⌃⌘R"),
            )
            .clicked()
            && let Some(destination) = destination
        {
            self.open_enclosing_group(ui.ctx(), second, destination);
            ui.close();
        }
    }

    pub(super) fn enclosing_group_shortcut(&mut self, ctx: &egui::Context) {
        let key = focus_key(ctx);
        if !egui::Popup::is_any_open(ctx)
            && !ctx.input(|input| input.pointer.any_down() || input.pointer.any_released())
            && let Some(focus) = ctx.data(|data| data.get_temp::<CommandFocus>(key))
            && !ctx.memory(|memory| memory.has_focus(focus.widget))
        {
            ctx.data_mut(|data| data.remove::<CommandFocus>(key));
        }
        if !ctx.input_mut(|input| {
            input.modifiers.matches_exact(MODIFIERS) && input.consume_key(MODIFIERS, Key::R)
        }) {
            return;
        }
        let second = self.focus.is_none() && self.active_secondary;
        if self.focus.is_some() || self.enclosing_group_has_focus(ctx, second, false) {
            if let Some(destination) = self.enclosing_group_destination(second) {
                self.open_enclosing_group(ctx, second, destination);
            } else if self.focus.is_some() {
                beep();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FocusView, pane_view::Location, typewriter::tests::workspace_frame};
    use scribbler::project::{Attachment, Item};

    struct Documents {
        root: Uuid,
        group: Uuid,
        a: Uuid,
        b: Uuid,
        cousin: Uuid,
        media: Uuid,
    }

    fn fixture() -> (Workspace, Documents) {
        let mut workspace = Workspace::blank();
        let mut group = Item::new("Group", Kind::Text);
        group.text = "Parent text".into();
        let mut a = Item::new("A", Kind::Text);
        a.text = "First body".into();
        let mut b = Item::new("B", Kind::Text);
        b.text = "Second body".into();
        let cousin = Item::new("Cousin", Kind::Text);
        let mut media = Item::new("Media", Kind::Text);
        media.attachments.push(Attachment {
            name: "recording.wav".into(),
            data_base64: String::new(),
        });
        let docs = Documents {
            root: workspace.project.items[0].id,
            group: group.id,
            a: a.id,
            b: b.id,
            cousin: cousin.id,
            media: media.id,
        };
        group.children.extend([a, b, media]);
        let mut other = Item::new("Other", Kind::Folder);
        other.children.push(cousin);
        workspace.project.items[0].children.extend([group, other]);
        (workspace, docs)
    }

    fn shortcut(workspace: &mut Workspace, ctx: &egui::Context) {
        let _ = ctx.run_ui(
            egui::RawInput {
                modifiers: MODIFIERS,
                events: vec![egui::Event::Key {
                    key: Key::R,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: MODIFIERS,
                }],
                ..Default::default()
            },
            |ui| {
                workspace.enclosing_group_shortcut(ctx);
                workspace.editor(ui, workspace.active_secondary);
            },
        );
    }

    fn focus_editor(workspace: &mut Workspace, ctx: &egui::Context, second: bool, doc: Uuid) {
        let body = scrivenings::body_id(doc, second);
        workspace_frame(ctx, vec![], |ui| {
            ui.memory_mut(|memory| memory.request_focus(body));
            workspace.editor(ui, second);
        });
        assert!(workspace.enclosing_group_has_focus(ctx, second, false));
    }

    #[test]
    fn enclosing_group_editor_opens_corkboard_releases_lock_and_keeps_split_and_history() {
        let (mut workspace, docs) = fixture();
        let ctx = egui::Context::default();
        workspace.open_in_pane(Some(docs.cousin), false);
        workspace.open_in_pane(Some(docs.b), true);
        workspace.set_preferred_group_view(true, View::Corkboard);
        workspace.editor_lock.panes = [true, true];
        focus_editor(&mut workspace, &ctx, true, docs.b);

        shortcut(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(docs.cousin));
        assert_eq!(workspace.secondary, Some(docs.group));
        assert!(workspace.active_secondary);
        assert_eq!(workspace.editor_lock.panes, [true, false]);
        assert_eq!(workspace.editor_mode(true), Some(View::Corkboard));
        assert_eq!(
            workspace.board.duplicate_selection(docs.group, true),
            [docs.b]
        );
        assert!(workspace.enclosing_group_has_focus(&ctx, true, false));
        workspace.step_pane_history(true, false);
        assert_eq!(workspace.secondary, Some(docs.b));
    }

    #[test]
    fn enclosing_group_inspector_opens_outliner_through_go_to_menu() {
        let (mut workspace, docs) = fixture();
        workspace.open_in_pane(Some(docs.a), false);
        workspace.set_preferred_group_view(false, View::Outline);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        workspace.project.get_mut(docs.a).unwrap().synopsis = Some("Inspector witness".into());
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.adjacent_navigation_menu(ui);
                    egui::Panel::right("test inspector").show_inside(ui, |ui| {
                        workspace.details(ui);
                        workspace.remember_enclosing_group_focus(ui, None);
                    });
                    egui::CentralPanel::default().show_inside(ui, |ui| workspace.editor(ui, false));
                },
            )
        };
        let mut output = frame(&mut workspace, vec![]);
        for label in ["Inspector witness", "Go To", "Enclosing Group"] {
            let pos = output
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
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            output = frame(&mut workspace, vec![]);
            if label == "Inspector witness" {
                assert!(workspace.enclosing_group_has_focus(&ctx, false, false));
            }
        }
        assert_eq!(workspace.selected, Some(docs.group));
        assert_eq!(workspace.editor_mode(false), Some(View::Outline));
        assert_eq!(
            workspace.board.duplicate_selection(docs.group, false),
            [docs.a]
        );
    }

    #[test]
    fn enclosing_group_uses_first_loaded_sibling_and_zero_caret_and_rejects_cousins() {
        let (mut workspace, docs) = fixture();
        let ctx = egui::Context::default();
        workspace.set_preferred_group_view(false, View::Scrivenings);
        workspace.preferences.scrivenings.include_group_text = false;
        workspace.open_location(
            Some(Location {
                ordinary_selection: false,
                content: None,
                primary: docs.b,
                selection: vec![docs.b, docs.a],
            }),
            false,
        );
        focus_editor(&mut workspace, &ctx, false, docs.b);
        assert_eq!(workspace.scrivenings_sessions[0].current, Some(docs.b));
        let a_body = scrivenings::body_id(docs.a, false);
        find_view::select_editor(&ctx, a_body, "First body", 5..5);
        focus_editor(&mut workspace, &ctx, false, docs.b);
        workspace.project.editor_typewriter.panes[0] = true;

        shortcut(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(docs.group));
        assert_eq!(workspace.scrivenings_sessions[0].current, Some(docs.a));
        assert!(ctx.memory(|memory| memory.has_focus(a_body)));
        assert_eq!(
            egui::TextEdit::load_state(&ctx, a_body)
                .unwrap()
                .cursor
                .char_range()
                .unwrap()
                .primary
                .index,
            0
        );

        workspace.open_location(
            Some(Location {
                ordinary_selection: false,
                content: None,
                primary: docs.a,
                selection: vec![docs.a, docs.cousin],
            }),
            false,
        );
        focus_editor(&mut workspace, &ctx, false, docs.a);
        let previous = workspace.pane_location(false);
        assert!(workspace.enclosing_group_destination(false).is_none());
        shortcut(&mut workspace, &ctx);
        assert_eq!(workspace.pane_location(false), previous);
    }

    #[test]
    fn enclosing_group_media_uses_corkboard_and_binder_empty_and_roots_are_ineligible() {
        let (mut workspace, docs) = fixture();
        let ctx = egui::Context::default();
        workspace.set_preferred_group_view(false, View::Scrivenings);
        workspace.open_in_pane(Some(docs.media), false);
        let destination = workspace.enclosing_group_destination(false).unwrap();
        workspace.open_enclosing_group(&ctx, false, destination);
        workspace_frame(&ctx, vec![], |ui| {
            workspace.editor(ui, false);
        });
        assert_eq!(workspace.selected, Some(docs.group));
        assert_eq!(workspace.editor_mode(false), Some(View::Corkboard));
        assert_eq!(
            workspace.board.duplicate_selection(docs.group, false),
            [docs.media]
        );

        workspace.open_in_pane(Some(docs.a), false);
        focus_editor(&mut workspace, &ctx, false, docs.a);
        workspace_frame(&ctx, vec![], |ui| {
            let binder = ui.button("Binder");
            binder.request_focus();
            workspace.forget_enclosing_group_focus_in(ui);
        });
        shortcut(&mut workspace, &ctx);
        assert_eq!(workspace.selected, Some(docs.a));
        for location in [Some(docs.root), None] {
            workspace.open_in_pane(location, false);
            assert!(workspace.enclosing_group_destination(false).is_none());
            shortcut(&mut workspace, &ctx);
            assert_eq!(workspace.selected, location);
        }
    }

    #[test]
    fn enclosing_group_composition_includes_parent_text_optionally_and_returns_to_source() {
        let (mut workspace, docs) = fixture();
        let ctx = egui::Context::default();
        workspace.focus = Some(FocusView {
            previous_fullscreen: false,
            paper_width: 600.0,
            dim: 0.0,
        });
        for include in [true, false] {
            workspace.open_in_pane(Some(docs.b), false);
            workspace.preferences.scrivenings.include_group_text = include;
            shortcut(&mut workspace, &ctx);
            let mut expected = vec![docs.a, docs.b];
            if include {
                expected.insert(0, docs.group);
            }
            assert_eq!(workspace.formatting_editors.continuous[0], expected);
            assert_eq!(workspace.scrivenings_sessions[0].current, Some(docs.b));
            assert!(workspace.focus.is_some());
        }

        let mut empty_parent = Item::new("Media only", Kind::Folder);
        let mut media = Item::new("Only media", Kind::Text);
        media.attachments = workspace
            .project
            .get(docs.media)
            .unwrap()
            .attachments
            .clone();
        let media = {
            let id = media.id;
            empty_parent.children.push(media);
            workspace.project.items[0].children.push(empty_parent);
            id
        };
        for id in [media, docs.root] {
            workspace.open_in_pane(Some(id), false);
            shortcut(&mut workspace, &ctx);
            assert_eq!(workspace.selected, Some(id));
        }
    }
}
