use crate::ToolbarIcon;
use crate::ui_language::tr;
use std::{collections::VecDeque, ops::Range};

use eframe::egui;
use scribbler::{
    organization::ReferenceTarget,
    project::DocumentNote,
    rich_text::{CharacterFormat, FormatChange, FormatSpan, TextLink},
};
use uuid::Uuid;

use crate::{Workspace, rich_view, walk};

#[derive(Clone)]
struct Draft {
    range: Range<usize>,
    web: bool,
    item: Option<Uuid>,
    address: String,
}

impl Draft {
    fn new(range: Range<usize>, target: Option<&ReferenceTarget>) -> Self {
        let mut draft = Self {
            range,
            web: false,
            item: None,
            address: String::new(),
        };
        match target {
            Some(ReferenceTarget::Item(id)) => draft.item = Some(*id),
            Some(ReferenceTarget::External(address)) => {
                draft.web = true;
                draft.address = address.clone();
            }
            None => {}
        }
        draft
    }

    fn target(&self) -> Option<ReferenceTarget> {
        if self.web {
            Some(ReferenceTarget::External(self.address.trim().to_owned()))
        } else {
            self.item.map(ReferenceTarget::Item)
        }
    }
}

#[derive(Clone, Default)]
struct NoteHistory {
    current: Option<DocumentNote>,
    undo: VecDeque<DocumentNote>,
    redo: Vec<DocumentNote>,
}

impl NoteHistory {
    fn sync(&mut self, current: &DocumentNote) -> bool {
        if self.current.as_ref() == Some(current) {
            return false;
        }
        *self = Self::default();
        true
    }

    fn record(&mut self, before: DocumentNote, after: DocumentNote) {
        if before != after {
            if self.undo.len() == egui::util::undoer::Settings::default().max_undos {
                self.undo.pop_front();
            }
            self.undo.push_back(before);
            self.redo.clear();
        }
        self.current = Some(after);
    }

    fn replay(&mut self, current: DocumentNote, redo: bool) -> Option<DocumentNote> {
        let previous = if redo {
            let previous = self.redo.pop()?;
            self.undo.push_back(current);
            previous
        } else {
            let previous = self.undo.pop_back()?;
            self.redo.push(current);
            previous
        };
        self.current = Some(previous.clone());
        Some(previous)
    }
}

impl Workspace {
    pub(super) fn inspector_note_links(&mut self, ui: &mut egui::Ui, document: Uuid) {
        let secondary = self.inspector_pane.unwrap_or(self.active_secondary);
        self.draw_document_notes(ui, document, secondary, true);
    }

    pub(super) fn clear_note_history(&self, ctx: &egui::Context) {
        ctx.data_mut(|data| data.remove_by_type::<NoteHistory>());
    }

    pub(super) fn draw_document_notes(
        &mut self,
        ui: &mut egui::Ui,
        document: Uuid,
        link_secondary: bool,
        inspector: bool,
    ) {
        let editor = note_editor_id(ui, document);
        let settings = self.preferences.revisions;
        let mut revision = self.project.revision_level;
        let original_revision = revision;
        let eligible = inspector && settings.inspector_notes;
        let default_zoom = f32::from(self.preferences.default_text_zoom);
        let scale = if inspector {
            let target = egui::Id::new((ui.ctx().viewport_id(), "inspector notes zoom"));
            let mut stored = self.project.editor_magnification.notes;
            let (scale, _) = super::editor_zoom::text(
                ui,
                target,
                editor,
                &mut stored,
                default_zoom,
                false,
                false,
            );
            if stored != self.project.editor_magnification.notes {
                self.project.editor_magnification.notes = stored;
                self.edited();
            }
            scale
        } else {
            super::editor_zoom::temporary(ui, editor, editor, default_zoom)
        };
        let draft_id = editor.with("link draft");
        let mut draft = ui.ctx().data(|data| data.get_temp::<Draft>(draft_id));
        let Some(item) = self.project.get_mut(document) else {
            return;
        };
        let history_id = editor.with("note history");
        let mut history = ui.ctx().data_mut(|data| {
            data.remove_temp::<NoteHistory>(history_id)
                .unwrap_or_default()
        });
        let original = item.note_snapshot();
        if history.sync(&original) {
            draft = None;
        }
        let replayed = if ui.is_enabled() && ui.memory(|memory| memory.has_focus(editor)) {
            rich_view::history_shortcut(ui)
                .or_else(|| {
                    ui.input_mut(|input| {
                        input
                            .consume_key(egui::Modifiers::COMMAND, egui::Key::Y)
                            .then_some(true)
                    })
                })
                .and_then(|redo| history.replay(original, redo))
                .is_some_and(|snapshot| {
                    item.restore_note(snapshot);
                    draft = None;
                    true
                })
        } else {
            false
        };
        // TextEdit's plain-text undo cannot restore note formatting and links.
        if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), editor) {
            state.clear_undoer();
            state.store(ui.ctx(), editor);
        }
        let before = item.note_snapshot();
        let baseline = item.notes.as_deref().unwrap_or_default();
        let cursor = rich_view::cursor_bytes(ui.ctx(), editor, baseline);
        let clipboard =
            crate::smart_clipboard::prepare(ui, editor, baseline, before.formatting(), false, &[]);
        let mut text = baseline.to_owned();
        let find_changed = self.find.metadata(ui, editor, &mut text, true);
        ui.label("Notes");
        let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, width| {
            let text = buffer.as_str();
            let mut layout = if text == baseline {
                note_layout(ui, text, item.note_links(), item.note_formats(), width)
            } else {
                note_layout(ui, text, &[], &[], width)
            };
            super::editor_zoom::scale_job(&mut layout, scale);
            ui.fonts_mut(|fonts| fonts.layout_job(layout))
        };
        let preserved_selection = crate::selection_as_title::secondary_click_selection(ui, editor);
        let mut response = rich_view::with_revision_caret(
            ui,
            revision
                .filter(|_| eligible)
                .map(|level| settings.color(level)),
            |ui| {
                egui::TextEdit::multiline(&mut text)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .id(editor)
                    .clipboard_cut(clipboard.as_ref().and_then(|edit| edit.cut.clone()))
                    .layouter(&mut layouter)
                    .show(ui)
            },
        );
        crate::selection_as_title::restore_secondary_click_selection(
            ui.ctx(),
            editor,
            &mut response,
            preserved_selection,
        );
        if inspector {
            crate::inspector_keyboard::request_widget(
                ui, crate::inspector_keyboard::Section::Notes, document, &response.response.response,
            );
        }
        crate::find_view::scroll_to_match(ui, &response);
        let clipboard = clipboard.filter(|edit| edit.matches(baseline, &text));
        let clipboard_format = clipboard
            .as_ref()
            .filter(|edit| {
                edit.match_style
                    || edit
                        .paste
                        .as_ref()
                        .is_some_and(|paste| paste.rich.is_some())
            })
            .map(|edit| edit.apply_rich(baseline, before.formatting()));
        let edit_range = clipboard
            .and_then(|edit| edit.deletion.or(Some(edit.selection)))
            .or_else(|| {
                cursor.map(|selection| {
                    if selection.is_empty()
                        && let Some(removed) = baseline.len().checked_sub(text.len())
                        && removed != 0
                        && let Some(after) = response.cursor_range.filter(|range| range.is_empty())
                        && let Some(start) = crate::char_byte(&text, after.primary.index)
                    {
                        // The resulting caret identifies which repeated text was deleted.
                        start..start + removed
                    } else {
                        selection
                    }
                })
            });
        let mut changed = (find_changed || response.response.changed())
            && item.set_notes_with_revision(
                text,
                if find_changed { None } else { edit_range },
                inspector.then_some((revision.filter(|_| eligible), settings)),
            );
        if let Some(formatting) = clipboard_format {
            let mut after = item.note_snapshot();
            if after.set_formatting(formatting) {
                item.restore_note(after);
                changed = true;
            }
        }
        if changed {
            item.mark_notes_modified();
            // A draft selected against the previous note cannot edit the updated text.
            draft = None;
        }
        let selection =
            rich_view::selected_bytes(ui.ctx(), editor, item.notes.as_deref().unwrap_or_default());
        if !item.kind.is_root()
            && let Some(title) = crate::selection_as_title::selected_title(
                ui,
                editor,
                item.notes.as_deref().unwrap_or_default(),
            )
        {
            response.response.context_menu(|ui| {
                crate::selection_as_title::title_command(ui, editor, document, &title);
            });
        }
        let format = selection
            .as_ref()
            .and_then(|range| {
                item.note_formats()
                    .iter()
                    .find(|span| span.range.contains(&range.start))
            })
            .map_or_else(CharacterFormat::default, |span| span.format);
        let (formatted, link_selected) = ui
            .horizontal_wrapped(|ui| {
                let mut changed = false;
                for (label, icon, active, change) in [
                    (
                        "Bold",
                        ToolbarIcon::Bold,
                        format.bold,
                        FormatChange::Bold(!format.bold),
                    ),
                    (
                        "Italic",
                        ToolbarIcon::Italic,
                        format.italic,
                        FormatChange::Italic(!format.italic),
                    ),
                    (
                        "Underline",
                        ToolbarIcon::Underline,
                        format.underline,
                        FormatChange::Underline(!format.underline),
                    ),
                ] {
                    let label = crate::tr(label);
                    if icon.toggle(ui, label, selection.is_some(), active, label).clicked()
                        && let Some(range) = &selection
                    {
                        changed |= item.format_note(range.clone(), change);
                        if eligible
                            && let Some(color) =
                                rich_view::revision_decoration_color(change, revision, settings)
                        {
                            changed |= item.format_note(range.clone(), color);
                        }
                    }
                }
                if eligible {
                    let current_selection_color = settings.can_remove_current(
                        revision,
                        selection.as_ref(),
                        item.note_formats(),
                    );
                    if let Some(change) = rich_view::revision_menu(
                        ui,
                        editor,
                        &mut revision,
                        settings,
                        selection.is_some(),
                        current_selection_color,
                    ) {
                        let range = selection
                            .clone()
                            .unwrap_or(0..item.notes.as_deref().unwrap_or_default().len());
                        changed |= item.format_note(range, change);
                    }
                }
                let link = ToolbarIcon::LinkHorizontal
                    .action(ui, "Link Selected Note Text…", selection.is_some());
                (changed, link.clicked())
            })
            .inner;
        if formatted || replayed {
            item.mark_notes_modified();
        }
        if revision != original_revision {
            self.project.revision_level = revision;
        }
        if changed || formatted || replayed || revision != original_revision {
            self.edited();
            repaint_note_views(ui.ctx());
        }

        let Some(item) = self.project.get(document) else {
            return;
        };
        let text = item.notes.as_deref().unwrap_or_default();
        if link_selected && let Some(range) = selection {
            let target = item.note_links().iter().find(|link| link.range == range);
            draft = Some(Draft::new(range, target.map(|link| &link.target)));
        }

        let mut open = None;
        let mut remove = None;
        if !item.note_links().is_empty() {
            ui.collapsing("Note Links", |ui| {
                for link in item.note_links() {
                    let Some(label) = text.get(link.range.clone()) else {
                        continue;
                    };
                    ui.push_id(link.range.start, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(label);
                            if ui.small_button("Open").clicked() {
                                open = Some(link.target.clone());
                            }
                            if ToolbarIcon::Pencil.action(ui, "Edit…", true).clicked() {
                                draft = Some(Draft::new(link.range.clone(), Some(&link.target)));
                            }
                            if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                                remove = Some(link.range.clone());
                            }
                        });
                        ui.label(self.note_link_destination(&link.target));
                    });
                }
            });
        }

        if let Some(range) = remove {
            if let Some(item) = self.project.get_mut(document)
                && item.remove_note_link(&range)
            {
                item.mark_notes_modified();
                self.edited();
                repaint_note_views(ui.ctx());
            }
            if draft.as_ref().is_some_and(|draft| draft.range == range) {
                draft = None;
            }
        }

        if let Some(edit) = &mut draft {
            ui.separator();
            ui.horizontal(|ui| {
                ui.selectable_value(&mut edit.web, false, "Document");
                ui.selectable_value(&mut edit.web, true, "Web Address");
            });
            if edit.web {
                ui.add(egui::TextEdit::singleline(&mut edit.address).hint_text("https://"));
            } else {
                let label = edit.item.map_or_else(
                    || "Select a document".into(),
                    |id| self.note_link_destination(&ReferenceTarget::Item(id)),
                );
                egui::ComboBox::from_id_salt(draft_id)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for target in walk(&self.project.items) {
                            ui.push_id(target.id, |ui| {
                                ui.selectable_value(&mut edit.item, Some(target.id), &target.title);
                            });
                        }
                    });
            }
            let target = edit.target();
            let (save, cancel) = ui
                .horizontal(|ui| {
                    let save = ui
                        .add_enabled(target.is_some(), egui::Button::new("Save Link"))
                        .clicked();
                    (save, ui.button(tr("Cancel")).clicked())
                })
                .inner;
            if cancel {
                draft = None;
            } else if save
                && let Some(target) = target
                && self.commit_note_link(document, edit.range.clone(), target)
            {
                draft = None;
                repaint_note_views(ui.ctx());
            }
        }

        if let Some(item) = self.project.get(document) {
            history.record(before, item.note_snapshot());
        }
        ui.ctx().data_mut(|data| {
            data.insert_temp(history_id, history);
            if let Some(draft) = draft {
                data.insert_temp(draft_id, draft);
            } else {
                data.remove::<Draft>(draft_id);
            }
        });
        self.apply_title_selection(ui.ctx(), editor);
        if let Some(target) = open {
            self.open_editor_link(ui.ctx(), target, link_secondary);
        }
    }

    fn commit_note_link(
        &mut self,
        document: Uuid,
        range: Range<usize>,
        target: ReferenceTarget,
    ) -> bool {
        if let Err(error) = target.validate() {
            self.problem = Some(error.to_string());
            return false;
        }
        if let Some(item) = self.project.get_mut(document)
            && item.set_note_link(range, target)
        {
            item.mark_notes_modified();
            self.edited();
        }
        true
    }

    fn note_link_destination(&self, target: &ReferenceTarget) -> String {
        match target {
            ReferenceTarget::Item(id) => self
                .project
                .get(*id)
                .map_or_else(|| "Missing document".into(), |item| item.title.clone()),
            ReferenceTarget::External(address) => address.clone(),
        }
    }
}

fn note_editor_id(ui: &egui::Ui, document: Uuid) -> egui::Id {
    ui.make_persistent_id(("document notes", ui.ctx().viewport_id(), document))
}

fn repaint_note_views(ctx: &egui::Context) {
    ctx.request_repaint();
    ctx.request_repaint_of(ctx.parent_viewport_id());
}

fn note_layout(
    ui: &egui::Ui,
    text: &str,
    links: &[TextLink],
    styles: &[FormatSpan],
    width: f32,
) -> egui::text::LayoutJob {
    let mut layout = egui::text::LayoutJob::default();
    layout.wrap.max_width = width;
    let mut boundaries = vec![0, text.len()];
    for range in links
        .iter()
        .map(|link| &link.range)
        .chain(styles.iter().map(|span| &span.range))
    {
        if text.get(range.clone()).is_some() {
            boundaries.extend([range.start, range.end]);
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    let font = egui::TextStyle::Body.resolve(ui.style());
    if text.is_empty() {
        layout.append(
            "",
            0.0,
            egui::TextFormat::simple(font, ui.visuals().text_color()),
        );
        return layout;
    }
    let mut styles = styles.iter().peekable();
    let mut links = links.iter().peekable();
    for edges in boundaries.windows(2) {
        let [start, end] = [edges[0], edges[1]];
        while styles.peek().is_some_and(|span| span.range.end <= start) {
            styles.next();
        }
        while links.peek().is_some_and(|link| link.range.end <= start) {
            links.next();
        }
        let style = styles
            .peek()
            .filter(|span| span.range.contains(&start))
            .map_or_else(CharacterFormat::default, |span| span.format);
        let mut appearance = rich_view::appearance(ui, style);
        appearance.font_id.size = font.size;
        if !style.bold {
            appearance.font_id.family = font.family.clone();
        }
        if links.peek().is_some_and(|link| link.range.contains(&start)) {
            appearance.color = ui.visuals().hyperlink_color;
            appearance.underline = egui::Stroke::new(1.0_f32, appearance.color);
        }
        layout.append(&text[start..end], 0.0, appearance);
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::{
        project::{Item, Kind, Project},
        templates::NewDocument,
    };

    fn label_range(text: &str, label: &str) -> Range<usize> {
        let start = text.find(label).unwrap();
        start..start + label.len()
    }

    fn reopen(project: &Project) -> Project {
        let path = std::env::temp_dir().join(format!(
            "scribbler-note-links-{}.scbr",
            Uuid::new_v4()
        ));
        project.write_new(&path).unwrap();
        let reopened = Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        reopened
    }

    #[test]
    fn est_03_quick_reference_notes_title_keeps_prior_notes_undo() {
        use crate::selection_as_title::tests::{click, text_position};
        use egui::{Event, Key, Modifiers, PointerButton, Pos2};

        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        workspace.project.get_mut(id).unwrap().text = "Alpha beta.".into();
        let ctx = egui::Context::default();
        let mut editor = egui::Id::NULL;
        let _ = ctx.run_ui(Default::default(), |ui| {
            editor = note_editor_id(ui, id);
            workspace.draw_document_notes(ui, id, false, false);
        });
        let draw = |workspace: &mut Workspace, events, modifiers| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ui| workspace.draw_document_notes(ui, id, false, false),
            )
        };
        ctx.memory_mut(|memory| memory.request_focus(editor));
        draw(
            &mut workspace,
            vec![Event::Text("Note witness".into())],
            Modifiers::NONE,
        );
        let before = workspace.project.get(id).unwrap();
        assert_eq!(before.notes.as_deref(), Some("Note witness"));
        let snapshot = before.note_snapshot();
        crate::find_view::select_editor(&ctx, editor, "Note witness", 0..4);
        let output = draw(&mut workspace, vec![], Modifiers::NONE);
        let note = text_position(&output, "Note witness").expect("notes text");
        click(
            Pos2::new(note.x - 19.0, note.y),
            PointerButton::Secondary,
            |events| draw(&mut workspace, events, Modifiers::NONE),
        );
        let output = draw(&mut workspace, vec![], Modifiers::NONE);
        let command = text_position(&output, "Set Selected Text as Title")
            .expect("notes title context command");
        click(command, PointerButton::Primary, |events| {
            draw(&mut workspace, events, Modifiers::NONE)
        });
        let updated = workspace.project.get(id).unwrap();
        assert_eq!(updated.title, "Note");
        assert!(updated.note_snapshot() == snapshot);
        assert_eq!(updated.text, "Alpha beta.");
        assert!(workspace.binder_history_entry(false).is_none());
        assert!(ctx.memory(|memory| memory.has_focus(editor)));
        draw(
            &mut workspace,
            vec![Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
            Modifiers::COMMAND,
        );
        let updated = workspace.project.get(id).unwrap();
        assert!(updated.notes.is_none());
        assert_eq!(updated.title, "Note");
        assert_eq!(updated.text, "Alpha beta.");
        let reopened = reopen(&workspace.project);
        assert_eq!(reopened.get(id).unwrap().title, "Note");
        assert!(reopened.get(id).unwrap().notes.is_none());
    }

    #[test]
    fn document_note_links_author_retarget_unlink_and_reject_invalid() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let before = "See café and website";
        let café = label_range(before, "café");
        let site = label_range(before, "website");
        let item = workspace.project.get_mut(id).unwrap();
        item.set_notes(before.into(), None);
        item.text = "See manuscript".into();
        let body = ReferenceTarget::External("https://example.org/".into());
        assert!(
            item.rich_text
                .get_or_insert_with(Default::default)
                .set_link(&item.text, 4..14, body.clone(),)
        );

        let first = workspace.project.items[1].id;
        let second = workspace.project.items[2].id;
        assert!(workspace.commit_note_link(id, café.clone(), ReferenceTarget::Item(first)));
        assert!(workspace.commit_note_link(
            id,
            site.clone(),
            ReferenceTarget::External("https://example.com/".into())
        ));

        let initial = workspace.project.get(id).unwrap().note_links().to_vec();
        assert_eq!(initial[0].range, café);
        assert_eq!(initial[1].range, site);
        // Starting and then discarding a draft does not apply its target.
        let mut canceled = Draft::new(café.clone(), Some(&initial[0].target));
        canceled.item = Some(second);
        assert_eq!(canceled.target(), Some(ReferenceTarget::Item(second)));
        assert_eq!(workspace.project.get(id).unwrap().note_links(), initial);

        assert!(!workspace.commit_note_link(
            id,
            café.clone(),
            ReferenceTarget::External("file:///unsupported".into())
        ));
        assert!(workspace.problem.is_some());
        assert_eq!(workspace.project.get(id).unwrap().note_links(), initial);
        assert!(workspace.commit_note_link(id, café, ReferenceTarget::Item(second)));
        let item = workspace.project.get_mut(id).unwrap();
        assert!(item.remove_note_link(&site));
        assert_eq!(item.notes.as_deref(), Some(before));
        assert_eq!(item.note_links().len(), 1);
        assert_eq!(item.note_links()[0].target, ReferenceTarget::Item(second));
        assert_eq!(item.rich_text.as_ref().unwrap().links()[0].target, body);
    }

    #[test]
    fn document_note_links_reopen_and_explicitly_activate_both_targets() {
        let mut workspace = Workspace::blank();
        let source = workspace.selected.unwrap();
        let target = Item::new("Target", Kind::Text);
        let target_id = target.id;
        assert!(
            workspace
                .project
                .insert(target, workspace.project.items[1].id, None)
        );
        let address = "https://example.com/";
        let text = "internal and external";
        let item = workspace.project.get_mut(source).unwrap();
        item.set_notes(text.into(), None);
        assert!(item.set_note_link(0..8, ReferenceTarget::Item(target_id)));
        assert!(item.set_note_link(13..21, ReferenceTarget::External(address.into())));
        workspace.project.get_mut(target_id).unwrap().title = "Renamed Target".into();
        workspace.open_in_pane(Some(target_id), false);
        workspace.project = reopen(&workspace.project);
        workspace.open_in_pane(Some(source), false);
        let links = workspace.project.get(source).unwrap().note_links().to_vec();

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            workspace.inspector_note_links(ui, source)
        });
        assert_eq!(workspace.selected, Some(source));
        assert!(workspace.open_editor_link(&ctx, links[0].target.clone(), false));
        assert_eq!(workspace.selected, Some(target_id));
        assert_eq!(
            workspace.project.get(target_id).unwrap().title,
            "Renamed Target"
        );
        let output = ctx.run_ui(Default::default(), |ui| {
            assert!(!workspace.open_editor_link(ui.ctx(), links[1].target.clone(), false));
        });
        assert!(output.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::OpenUrl(url) if url.url == address)
        }));

        assert!(workspace.project.trash(&[target_id]));
        assert!(workspace.project.purge_trash_items(&[target_id]));
        workspace.open_in_pane(Some(source), false);
        assert!(!workspace.open_editor_link(&ctx, links[0].target.clone(), false));
        assert_eq!(workspace.selected, Some(source));
        assert_eq!(
            workspace.problem.as_deref(),
            Some("The linked item has been removed.")
        );
    }

    #[test]
    fn document_note_links_track_unicode_edits_and_legacy_notes() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let text = "Read café, then 漢字";
        workspace.project.get_mut(id).unwrap().notes = Some(text.into());
        workspace.project = reopen(&workspace.project);
        let item = workspace.project.get_mut(id).unwrap();
        assert_eq!(item.notes.as_deref(), Some(text));
        assert!(item.note_links().is_empty());
        assert!(item.set_note_link(label_range(text, "café"), ReferenceTarget::Item(id)));
        let address = ReferenceTarget::External("https://example.com/".into());
        assert!(item.set_note_link(label_range(text, "漢字"), address.clone()));

        let ctx = egui::Context::default();
        let mut editor = egui::Id::NULL;
        let _ = ctx.run_ui(Default::default(), |ui| {
            editor = note_editor_id(ui, id);
            workspace.inspector_note_links(ui, id);
        });
        ctx.memory_mut(|memory| memory.request_focus(editor));
        let mut state = egui::text_edit::TextEditState::load(&ctx, editor).unwrap();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(0),
            )));
        state.store(&ctx, editor);
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Text("🙂 ".into())],
                ..Default::default()
            },
            |ui| workspace.inspector_note_links(ui, id),
        );

        let item = workspace.project.get_mut(id).unwrap();
        let prefixed = format!("🙂 {text}");
        assert_eq!(item.notes.as_deref(), Some(prefixed.as_str()));
        let first = label_range(&prefixed, "café");
        assert_eq!(item.note_links()[0].range, first);
        let mut edited = prefixed;
        edited.replace_range(first.clone(), "");
        assert!(item.set_notes(edited.clone(), Some(first)));
        let reopened = reopen(&workspace.project);
        let item = reopened.get(id).unwrap();
        assert_eq!(item.notes.as_deref(), Some(edited.as_str()));
        assert_eq!(
            item.note_links(),
            &[TextLink {
                range: label_range(&edited, "漢字"),
                target: address,
                proof_reference: false,
            }]
        );
    }

    #[test]
    fn document_note_links_backspace_preserves_repeated_label() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let item = workspace.project.get_mut(id).unwrap();
        item.set_notes("漢漢".into(), None);
        assert!(item.set_note_link(3..6, ReferenceTarget::Item(id)));
        let ctx = egui::Context::default();
        let mut editor = egui::Id::NULL;
        let _ = ctx.run_ui(Default::default(), |ui| {
            editor = note_editor_id(ui, id);
            workspace.inspector_note_links(ui, id);
        });
        ctx.memory_mut(|memory| memory.request_focus(editor));
        let mut state = egui::text_edit::TextEditState::load(&ctx, editor).unwrap();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(1),
            )));
        state.store(&ctx, editor);
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| workspace.inspector_note_links(ui, id));
        let item = workspace.project.get(id).unwrap();
        assert_eq!(item.notes.as_deref(), Some("漢"));
        assert_eq!(
            item.note_links(),
            &[TextLink {
                range: 0..3,
                target: ReferenceTarget::Item(id),
                proof_reference: false,
            }]
        );
    }

    #[test]
    fn document_split_ds_t05_clears_notes_and_binder_undo() {
        use egui::{
            Event, Key, Modifiers, TextEdit,
            text::{CCursor, CCursorRange},
        };

        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let item = workspace.project.get_mut(id).unwrap();
        item.set_notes("Notes".into(), None);
        item.text = "First.Second".into();
        workspace.commit_reference_title(id, "Renamed".into());
        assert!(workspace.binder_history_entry(false).is_some());

        let ctx = egui::Context::default();
        let mut notes = egui::Id::NULL;
        let _ = ctx.run_ui(Default::default(), |ui| {
            notes = note_editor_id(ui, id);
            workspace.inspector_note_links(ui, id);
        });
        let mut state = TextEdit::load_state(&ctx, notes).unwrap();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(5))));
        state.store(&ctx, notes);
        ctx.memory_mut(|memory| memory.request_focus(notes));
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![Event::Text(" edit".into())],
                ..Default::default()
            },
            |ui| workspace.inspector_note_links(ui, id),
        );
        assert_eq!(
            workspace.project.get(id).unwrap().notes.as_deref(),
            Some("Notes edit")
        );
        assert!(
            ctx.data(|data| data
                .get_temp::<NoteHistory>(notes.with("note history"))
                .unwrap()
                .undo
                .len())
                > 0
        );

        let body = crate::scrivenings::body_id(id, false);
        let _ = ctx.run_ui(Default::default(), |ui| {
            workspace.edit_text_item(ui, id, false)
        });
        let mut state = TextEdit::load_state(&ctx, body).unwrap();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(6))));
        state.store(&ctx, body);
        ctx.memory_mut(|memory| memory.request_focus(body));
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![key(Key::K, Modifiers::COMMAND | Modifiers::ALT)],
                ..Default::default()
            },
            |ui| workspace.edit_text_item(ui, id, false),
        );
        let next = workspace.selected.unwrap();
        assert_ne!(id, next);
        assert_eq!(workspace.project.get(next).unwrap().text, "Second");
        assert!(workspace.binder_history_entry(false).is_none());
        assert!(workspace.binder_history_entry(true).is_none());

        ctx.memory_mut(|memory| memory.request_focus(notes));
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![key(Key::Z, Modifiers::COMMAND)],
                ..Default::default()
            },
            |ui| workspace.inspector_note_links(ui, id),
        );
        assert_eq!(
            workspace.project.get(id).unwrap().notes.as_deref(),
            Some("Notes edit")
        );
        assert_eq!(workspace.project.get(id).unwrap().title, "Renamed");
    }

    #[test]
    fn document_note_undo_restores_formatting_and_links_after_deleting_the_whole_note() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let item = workspace.project.get_mut(id).unwrap();
        item.set_notes("café".into(), None);
        assert!(item.set_note_link(0..5, ReferenceTarget::Item(id)));
        assert!(item.format_note(0..5, FormatChange::Bold(true)));

        let ctx = egui::Context::default();
        let mut editor = egui::Id::NULL;
        let _ = ctx.run_ui(Default::default(), |ui| {
            editor = note_editor_id(ui, id);
            workspace.inspector_note_links(ui, id);
        });
        ctx.memory_mut(|memory| memory.request_focus(editor));
        let mut state = egui::text_edit::TextEditState::load(&ctx, editor).unwrap();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(4),
            )));
        state.store(&ctx, editor);
        let mut draw = |key, modifiers| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ui| workspace.inspector_note_links(ui, id),
            );
            workspace.project.get(id).unwrap().notes.clone()
        };
        assert_eq!(draw(egui::Key::Backspace, egui::Modifiers::NONE), None);
        assert_eq!(
            draw(egui::Key::Z, egui::Modifiers::COMMAND).as_deref(),
            Some("café")
        );
        let project = reopen(&workspace.project);
        let item = project.get(id).unwrap();
        assert!(item.note_formats()[0].format.bold);
        assert_eq!(item.note_formats()[0].range, 0..5);
        assert_eq!(item.note_links()[0].range, 0..5);
    }

    #[test]
    fn document_note_links_survive_deep_duplicate_and_leaf_template() {
        let mut project = Project::new("Note links");
        let draft = project.items[0].id;
        let research = project.items[1].id;
        let outside = project.items[0].children[0].id;
        let mut originals = Vec::new();
        for (parent, group_title) in [(draft, "Chapters"), (research, "Templates")] {
            let mut group = Item::new(group_title, Kind::Folder);
            let mut source = Item::new("A", Kind::Text);
            let sibling = Item::new("B", Kind::Text);
            let note = "self sibling outside web";
            source.set_notes(note.into(), None);
            for (label, target) in [
                ("self", ReferenceTarget::Item(source.id)),
                ("sibling", ReferenceTarget::Item(sibling.id)),
                ("outside", ReferenceTarget::Item(outside)),
                (
                    "web",
                    ReferenceTarget::External("https://example.com/".into()),
                ),
            ] {
                assert!(source.set_note_link(label_range(note, label), target));
            }
            originals.push((group.id, source.id));
            group.children.extend([source, sibling]);
            assert!(project.insert(group, parent, None));
        }
        let [(group, original), (templates, template)] = originals.as_slice() else {
            unreachable!();
        };
        assert!(project.set_template_group(Some(*templates)));
        let group_copy = project.duplicate_item(*group, true).unwrap();
        let duplicate = project.get(group_copy).unwrap().children[0].id;
        let from_template = project
            .add_text_from_template(Some(draft), "Untitled", NewDocument::Template(*template))
            .unwrap();
        let mut project = reopen(&project);
        for (copy, source) in [(duplicate, *original), (from_template, *template)] {
            let original = project.get(source).unwrap().clone();
            let copied = project.get_mut(copy).unwrap();
            assert_ne!(copied.id, source);
            assert_eq!(copied.notes, original.notes);
            assert_eq!(copied.note_links(), original.note_links());
            assert!(copied.set_note_link(0..4, ReferenceTarget::Item(outside)));
            assert_eq!(project.get(source).unwrap(), &original);
        }
    }
}
