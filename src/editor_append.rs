use std::{collections::BTreeSet, ops::Range};

use eframe::egui::{self, Id};
use scribbler::{
    preferences::AppendSeparator,
    project::{Item, Kind, Project},
    project_search::ancestor_path,
    rich_text::RichText,
};
use uuid::Uuid;

use crate::Workspace;

#[derive(Default)]
pub(super) struct AppendSelection {
    last_target: Option<Uuid>,
    last_container: Option<Uuid>,
    pending: Option<NewDocument>,
    undo_cleanup: BTreeSet<Uuid>,
}

struct NewDocument {
    project: Uuid,
    viewport: egui::ViewportId,
    fragment: Fragment,
    title: String,
    container: Option<Uuid>,
    containers_only: bool,
}

#[derive(Clone, Default)]
struct Fragment {
    text: String,
    rich: Option<RichText>,
}

impl Fragment {
    fn selected(project: &Project, ranges: Vec<(Uuid, Range<usize>)>) -> Option<Self> {
        let mut fragment = Self::default();
        for (id, range) in ranges {
            let item = project.get(id)?;
            let text = item.text.get(range.clone())?;
            if text.is_empty() {
                continue;
            }
            if !fragment.text.is_empty() {
                fragment.text.push('\n');
            }
            if let Some(rich) = item
                .rich_text
                .as_ref()
                .and_then(|rich| rich.clipboard_selection(&item.text, range))
            {
                fragment
                    .rich
                    .get_or_insert_with(Default::default)
                    .append_at(fragment.text.len(), rich);
            }
            fragment.text.push_str(text);
        }
        (!fragment.text.is_empty()).then_some(fragment)
    }

    fn append(self, item: &mut Item, separator: &AppendSeparator) {
        let end = item.text.trim_end().len();
        if let Some(rich) = &mut item.rich_text {
            rich.reconcile_edit(&item.text, end..item.text.len(), "");
        }
        item.text.truncate(end);
        if end > 0 {
            item.text.push('\n');
            match separator {
                AppendSeparator::SingleLine => {}
                AppendSeparator::BlankLine => item.text.push('\n'),
                AppendSeparator::Custom(text) => {
                    item.text.push_str(text);
                    item.text.push('\n');
                }
            }
        } else {
            item.rich_text = None;
        }
        if let Some(rich) = self.rich {
            item.rich_text
                .get_or_insert_with(Default::default)
                .append_at(item.text.len(), rich);
        }
        item.text.push_str(&self.text);
        if let Some(rich) = &mut item.rich_text {
            rich.validate_ranges(&item.text);
        }
        item.mark_body_modified();
    }
}

fn writable(item: &Item) -> bool {
    matches!(item.kind, Kind::Text | Kind::Folder)
        && !item.has_linked_media()
        && !item.script_mode()
        && (item.attachments.is_empty() || !item.text.is_empty())
}

fn can_append(project: &Project, id: Uuid) -> bool {
    project.get(id).is_some_and(writable) && !project.duplicate_selection_contains_trash(&[id])
}

fn can_create(project: &Project, id: Uuid, containers_only: bool) -> bool {
    project.get(id).is_some_and(|item| {
        matches!(item.kind, Kind::Draft | Kind::Research | Kind::Folder)
            || writable(item) && (!containers_only || !item.children.is_empty())
    }) && !project.duplicate_selection_contains_trash(&[id])
}

fn binder_label(project: &Project, item: &Item) -> String {
    ancestor_path(project, item.id)
        .into_iter()
        .flatten()
        .filter_map(|id| project.get(id))
        .chain(std::iter::once(item))
        .map(|item| {
            if item.title.is_empty() {
                "Untitled"
            } else {
                &item.title
            }
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

enum Destination {
    New,
    Existing(Uuid),
}

impl Workspace {
    pub(super) fn has_append_selection_prompt(&self, viewport: egui::ViewportId) -> bool {
        self.editor_append
            .pending
            .as_ref()
            .is_some_and(|pending| pending.viewport == viewport)
    }

    pub(super) fn cancel_append_prompt(&mut self, viewport: egui::ViewportId) {
        if self.has_append_selection_prompt(viewport) {
            self.editor_append.pending = None;
        }
    }

    pub(super) fn finish_append_undo_cleanup(&mut self, ctx: &egui::Context) {
        for document in std::mem::take(&mut self.editor_append.undo_cleanup) {
            self.clear_standalone_body_history(ctx, document);
        }
    }

    pub(super) fn append_selection_menu(&mut self, ui: &mut egui::Ui, local_body: Option<Id>) {
        let ranges = self.append_selection_ranges(ui, local_body);
        let mut requested = None;
        ui.add_enabled_ui(!ranges.is_empty(), |ui| {
            ui.menu_button("Append Selection to Document", |ui| {
                if ui.button("New Document…").clicked() {
                    requested = Some(Destination::New);
                    ui.close();
                }
                if let Some(id) = self.editor_append.last_target
                    && can_append(&self.project, id)
                    && ui.button("Repeat Last Destination").clicked()
                {
                    requested = Some(Destination::Existing(id));
                    ui.close();
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(325.0)
                    .show(ui, |ui| {
                        for item in crate::walk(&self.project.items) {
                            let clicked = ui
                                .push_id(item.id, |ui| {
                                    ui.add_enabled(
                                        can_append(&self.project, item.id),
                                        egui::Button::new(binder_label(&self.project, item)),
                                    )
                                    .clicked()
                                })
                                .inner;
                            if clicked {
                                requested = Some(Destination::Existing(item.id));
                                ui.close();
                            }
                        }
                    });
                let mut changed = false;
                ui.menu_button("Separator", |ui| {
                    let separator = &mut self.preferences.append_separator;
                    changed |= ui
                        .selectable_value(separator, AppendSeparator::SingleLine, "Line Break")
                        .changed();
                    changed |= ui
                        .selectable_value(separator, AppendSeparator::BlankLine, "Blank Line")
                        .changed();
                    if ui
                        .selectable_label(matches!(separator, AppendSeparator::Custom(_)), "Custom")
                        .clicked()
                        && !matches!(separator, AppendSeparator::Custom(_))
                    {
                        *separator = AppendSeparator::Custom(String::new());
                        changed = true;
                    }
                    if let AppendSeparator::Custom(text) = separator {
                        changed |= ui.text_edit_singleline(text).changed();
                    }
                });
                if changed {
                    self.persist_preferences();
                }
            });
        });
        if let Some(destination) = requested
            && let Some(fragment) = Fragment::selected(&self.project, ranges)
        {
            match destination {
                Destination::New => self.begin_append_document(ui.ctx().viewport_id(), fragment),
                Destination::Existing(id) => {
                    self.append_to_document(ui.ctx(), id, fragment);
                }
            }
        }
    }

    fn begin_append_document(&mut self, viewport: egui::ViewportId, fragment: Fragment) {
        let title: String = fragment
            .text
            .trim()
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(80)
            .collect();
        let container = self
            .editor_append
            .last_container
            .filter(|id| can_create(&self.project, *id, true))
            .or_else(|| {
                self.project
                    .items
                    .iter()
                    .find(|item| item.kind == Kind::Research)
                    .map(|item| item.id)
            });
        self.editor_append.pending = Some(NewDocument {
            project: self.project.id,
            viewport,
            fragment,
            title,
            container,
            containers_only: true,
        });
    }

    pub(super) fn append_selection_dialog(&mut self, ctx: &egui::Context) {
        if !self.has_append_selection_prompt(ctx.viewport_id()) {
            return;
        }
        let Some(mut pending) = self.editor_append.pending.take() else {
            return;
        };
        if pending.project != self.project.id {
            return;
        }
        let mut cancel = false;
        let mut create = false;
        let modal = egui::Modal::new(Id::new("append selection new document")).show(ctx, |ui| {
            ui.heading("Append to a New Document");
            ui.label("Title");
            ui.text_edit_singleline(&mut pending.title);
            ui.checkbox(&mut pending.containers_only, "Show Containers Only");
            if pending
                .container
                .is_some_and(|id| !can_create(&self.project, id, pending.containers_only))
            {
                pending.container = None;
            }
            egui::ComboBox::from_label("Save In")
                .selected_text(
                    pending
                        .container
                        .and_then(|id| self.project.get(id))
                        .map_or_else(
                            || "Choose a destination".to_owned(),
                            |item| binder_label(&self.project, item),
                        ),
                )
                .show_ui(ui, |ui| {
                    for item in crate::walk(&self.project.items)
                        .into_iter()
                        .filter(|item| can_create(&self.project, item.id, pending.containers_only))
                    {
                        ui.selectable_value(
                            &mut pending.container,
                            Some(item.id),
                            binder_label(&self.project, item),
                        );
                    }
                });
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                create = ui
                    .add_enabled(
                        pending.container.is_some() && !pending.title.trim().is_empty(),
                        egui::Button::new("Create Document"),
                    )
                    .clicked();
            });
        });
        if create {
            self.finish_append_document(pending);
        } else if !cancel && !modal.should_close() {
            self.editor_append.pending = Some(pending);
        }
    }

    fn finish_append_document(&mut self, pending: NewDocument) -> bool {
        let Some(container) = pending
            .container
            .filter(|id| can_create(&self.project, *id, pending.containers_only))
        else {
            return false;
        };
        if pending.project != self.project.id || pending.title.trim().is_empty() {
            return false;
        }
        let mut item = Item::new(pending.title.trim(), Kind::Text);
        let id = item.id;
        pending
            .fragment
            .append(&mut item, &self.preferences.append_separator);
        let writing = self.project.binder_parent_is_in_draft(container);
        let text = item.text.clone();
        let included = item.included;
        if !self.project.insert(item, container, None) {
            return false;
        }
        self.record_append_progress(id, "", &text, included, writing);
        self.editor_append.last_target = Some(id);
        self.editor_append.last_container = Some(container);
        self.edited();
        true
    }

    fn append_to_document(&mut self, ctx: &egui::Context, id: Uuid, fragment: Fragment) -> bool {
        if !can_append(&self.project, id) {
            return false;
        }
        let writing = self.project.binder_parent_is_in_draft(id);
        let item = self.project.get_mut(id).expect("validated append target");
        let before = item.text.clone();
        fragment.append(item, &self.preferences.append_separator);
        let after = item.text.clone();
        let included = item.included;
        self.record_append_progress(id, &before, &after, included, writing);
        self.clear_standalone_body_history(ctx, id);
        for session in &mut self.scrivenings_sessions {
            session.history.clear_document(id);
        }
        self.editor_append.undo_cleanup.insert(id);
        self.editor_append.last_target = Some(id);
        self.edited();
        ctx.request_repaint_of(ctx.parent_viewport_id());
        true
    }

    fn record_append_progress(
        &mut self,
        id: Uuid,
        before: &str,
        after: &str,
        included: bool,
        writing: bool,
    ) {
        let old = scribbler::progress::Document {
            id,
            text: before,
            is_in_writing: writing,
            included,
        };
        let updated = scribbler::progress::Document { text: after, ..old };
        self.project
            .targets
            .get_or_insert_with(Default::default)
            .record_edit(&old, &updated);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::rich_text::FormatChange;

    fn text(title: &str, contents: &str) -> Item {
        let mut item = Item::new(title, Kind::Text);
        item.text = contents.to_owned();
        item
    }

    fn fixture() -> (Workspace, Uuid, Uuid) {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        let mut source = text("Source", "left Alpha right");
        source.rich_text.get_or_insert_with(Default::default).apply(
            &source.text,
            5..10,
            FormatChange::Bold(true),
        );
        let destination = text("Destination", "Existing \n\t");
        let (source_id, destination_id) = (source.id, destination.id);
        assert!(workspace.project.insert(source, draft, None));
        assert!(workspace.project.insert(destination, draft, None));
        (workspace, source_id, destination_id)
    }

    #[test]
    fn eas_01_formatted_append_preserves_source_selection_and_reopens() {
        let (mut workspace, source, destination) = fixture();
        let untouched = workspace.project.get(source).unwrap().clone();
        let body = crate::scrivenings::body_id(source, false);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            crate::find_view::select_editor(ui.ctx(), body, &untouched.text, 5..10);
            ui.memory_mut(|memory| memory.request_focus(body));
            workspace.observe_text_tidying_editor(ui, source, body, None);

            let undo_body = crate::scrivenings::body_id(destination, false);
            let target = workspace.project.get_mut(destination).unwrap();
            let before = crate::rich_view::TextSnapshot::capture(ui.ctx(), undo_body, target);
            target.text.insert_str(0, "Old ");
            workspace
                .shared_text_history
                .record(ui, undo_body, target, before);
            assert!(workspace.shared_text_history.contains(destination));

            let selection = workspace.append_selection_ranges(ui, Some(body));
            assert_eq!(selection, [(source, 5..10)]);
            let selected = Fragment::selected(&workspace.project, selection).unwrap();
            assert!(workspace.append_to_document(ui.ctx(), destination, selected));
            assert_eq!(
                crate::rich_view::selected_bytes(ui.ctx(), body, &untouched.text),
                Some(5..10)
            );
            assert!(!workspace.shared_text_history.contains(destination));
            assert_eq!(workspace.editor_append.last_target, Some(destination));
        });
        assert_eq!(workspace.project.get(source), Some(&untouched));
        let path =
            std::env::temp_dir().join(format!("scribbler-eas-{}.scbr", Uuid::new_v4()));
        workspace.project.write_new(&path).unwrap();
        let reopened = Project::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(reopened.get(source), Some(&untouched));
        let item = reopened.get(destination).unwrap();
        assert_eq!(item.text, "Old Existing\n\nAlpha");
        assert!(item.rich_text.as_ref().unwrap().format_at(14).bold);
    }

    #[test]
    fn eas_01_project_edit_menu_appends_the_body_selection() {
        let (mut workspace, source, destination) = fixture();
        workspace.open_in_pane(Some(source), false);
        let ctx = egui::Context::default();
        let draw = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1300.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.begin_formatting_finder(ui.ctx(), false);
                    workspace.toolbar(ui);
                    workspace.editor_content(ui, false);
                },
            )
        };
        let body = crate::scrivenings::body_id(source, false);
        draw(&mut workspace, vec![]);
        crate::find_view::select_editor(&ctx, body, "left Alpha right", 5..10);
        ctx.memory_mut(|memory| memory.request_focus(body));

        let target = binder_label(
            &workspace.project,
            workspace.project.get(destination).unwrap(),
        );
        for label in ["Edit", "Append Selection to Document", target.as_str()] {
            let output = draw(&mut workspace, vec![]);
            let position = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.pos + text.galley.size() / 2.0)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing menu item {label}"));
            let event = |pressed| egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(
                &mut workspace,
                vec![egui::Event::PointerMoved(position), event(true)],
            );
            draw(&mut workspace, vec![event(false)]);
        }
        assert_eq!(
            workspace.project.get(destination).unwrap().text,
            "Existing\n\nAlpha"
        );
        assert_eq!(workspace.selected, Some(source));
    }

    #[test]
    fn eas_02_empty_read_only_unavailable_and_same_document() {
        let (mut workspace, source, destination) = fixture();
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            let item = workspace.project.get(source).unwrap();
            let body = crate::scrivenings::body_id(source, false);
            crate::find_view::select_editor(ui.ctx(), body, &item.text, 5..5);
            ui.memory_mut(|memory| memory.request_focus(body));
            workspace.observe_text_tidying_editor(ui, source, body, None);
            assert!(workspace.append_selection_ranges(ui, Some(body)).is_empty());
        });
        let fragment = Fragment::selected(&workspace.project, vec![(source, 5..10)]).unwrap();
        let original = workspace.project.get(destination).unwrap().clone();
        for unavailable in [
            Uuid::new_v4(),
            workspace.project.items[1].id,
            workspace.project.items[2].id,
        ] {
            assert!(!workspace.append_to_document(&ctx, unavailable, fragment.clone()));
        }
        assert_eq!(workspace.project.get(destination), Some(&original));
        assert!(workspace.editor_append.last_target.is_none());
        assert!(workspace.append_to_document(&ctx, source, fragment));
        let source = workspace.project.get(source).unwrap();
        assert_eq!(source.text, "left Alpha right\n\nAlpha");
        assert!(source.rich_text.as_ref().unwrap().format_at(18).bold);
    }

    #[test]
    fn eas_03_new_cancel_retry_and_repeat_target() {
        let (mut workspace, source, _) = fixture();
        let research = workspace.project.items[1].id;
        let viewport = egui::ViewportId::ROOT;
        let fragment = Fragment::selected(&workspace.project, vec![(source, 5..10)]).unwrap();
        let untouched = workspace.project.clone();
        workspace.begin_append_document(viewport, fragment.clone());
        let pending = workspace.editor_append.pending.as_ref().unwrap();
        assert_eq!(pending.title, "Alpha");
        assert_eq!(pending.container, Some(research));
        assert!(pending.containers_only);
        workspace.cancel_append_prompt(viewport);
        assert_eq!(workspace.project, untouched);
        workspace.begin_append_document(viewport, fragment.clone());
        let mut pending = workspace.editor_append.pending.take().unwrap();
        pending.title = "Collected quotations".into();
        assert!(workspace.finish_append_document(pending));
        let target = workspace.editor_append.last_target.unwrap();
        let document = workspace.project.get(target).unwrap();
        assert_eq!(document.title, "Collected quotations");
        assert_eq!(document.text, "Alpha");
        assert_eq!(workspace.project.get(source), untouched.get(source));
        assert_eq!(
            workspace.project.get(research).unwrap().children[0].id,
            target
        );
        assert!(workspace.append_to_document(&egui::Context::default(), target, fragment));
        assert_eq!(
            workspace.project.get(target).unwrap().text,
            "Alpha\n\nAlpha"
        );
    }

    #[test]
    fn eas_04_separators_and_disjoint_rich_ranges() {
        let (workspace, source, _) = fixture();
        let fragment =
            Fragment::selected(&workspace.project, vec![(source, 0..4), (source, 5..10)]).unwrap();
        for (initial, mode, expected) in [
            (
                "existing \n",
                AppendSeparator::SingleLine,
                "existing\nleft\nAlpha",
            ),
            (
                "existing \n",
                AppendSeparator::BlankLine,
                "existing\n\nleft\nAlpha",
            ),
            (
                "existing \n",
                AppendSeparator::Custom("***".into()),
                "existing\n***\nleft\nAlpha",
            ),
            (" \t\n\n", AppendSeparator::BlankLine, "left\nAlpha"),
        ] {
            let mut item = text("Target", initial);
            fragment.clone().append(&mut item, &mode);
            assert_eq!(item.text, expected);
            assert!(
                item.rich_text
                    .as_ref()
                    .unwrap()
                    .format_at(item.text.len() - 2)
                    .bold
            );
        }
    }
}
