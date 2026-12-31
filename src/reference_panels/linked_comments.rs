use crate::ToolbarIcon;
use std::{collections::HashSet, ops::Range};

use eframe::egui::{self, Id, Key, Modifiers, Pos2};
use scribbler::{
    organization::ReferenceTarget,
    preferences::{InspectorTab, ReferencePanelLayout, ReferencePanelMode},
    project::Item,
    rich_text::{Annotation, AnnotationKind, RichText, TextLink},
};
use uuid::Uuid;

use super::super::{Workspace, beep, find_view, rich_view};
use rich_view::table_structure::{self, Cell};

#[derive(Default)]
pub(crate) struct LinkedComments {
    selected: Option<Uuid>,
    collapsed: HashSet<Uuid>,
    editing: Option<Uuid>,
    focus_editor: bool,
    reveal_card: bool,
    find_match: Option<(Uuid, Range<usize>)>,
    popover: Option<Pos2>,
    restore_pane: bool,
}

#[derive(Clone, Copy, Default)]
struct AnchorClick {
    id: Uuid,
    cell: Option<Cell>,
    pointer: Option<Pos2>,
    override_route: bool,
}

fn scope(body: Id) -> Id {
    body.with("quick reference linked comments")
}

pub(in crate::reference_panels) fn enable(ctx: &egui::Context, body: Id) {
    ctx.data_mut(|data| data.insert_temp(scope(body), true));
}

pub(crate) fn enabled(ctx: &egui::Context, body: Id) -> bool {
    ctx.data(|data| data.get_temp(scope(body))).unwrap_or(false)
}

pub(crate) fn anchor_clicked(ui: &egui::Ui, body: Id, id: Uuid, pointer: Option<Pos2>) {
    send_anchor_click(ui, body, None, id, pointer);
}

pub(crate) fn cell_anchor_clicked(
    ui: &egui::Ui,
    body: Id,
    cell: Cell,
    id: Uuid,
    pointer: Option<Pos2>,
) {
    send_anchor_click(ui, body, Some(cell), id, pointer);
}

pub(crate) fn request_cell_comment(ui: &egui::Ui, body: Id, cell: Cell, pointer: Option<Pos2>) {
    ui.data_mut(|data| {
        data.insert_temp(scope(body).with("new cell comment"), Some((cell, pointer)))
    });
}

fn new_cell_comment(ui: &egui::Ui, body: Id) -> Option<(Cell, Option<Pos2>)> {
    ui.data_mut(|data| {
        data.remove_temp::<Option<(Cell, Option<Pos2>)>>(scope(body).with("new cell comment"))
    })
    .flatten()
}

fn take_anchor(ui: &egui::Ui, body: Id) -> Option<AnchorClick> {
    ui.data_mut(|data| data.remove_temp::<AnchorClick>(scope(body).with("anchor click")))
}

pub(crate) fn has_linked_notes(item: &Item) -> bool {
    located_notes(item).next().is_some()
}

fn send_anchor_click(ui: &egui::Ui, body: Id, cell: Option<Cell>, id: Uuid, pointer: Option<Pos2>) {
    let override_route = ui.input(|input| input.modifiers.command || input.modifiers.alt);
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            scope(body).with("anchor click"),
            AnchorClick {
                id,
                cell,
                pointer,
                override_route,
            },
        );
    });
}

#[cfg(test)]
fn linked_notes(item: &Item) -> impl Iterator<Item = &Annotation> {
    located_notes(item).map(|(_, _, note)| note)
}

fn notes_in<'a>(text: &'a str, rich: &'a RichText) -> impl Iterator<Item = &'a Annotation> {
    rich.annotations().iter().filter(|note| {
        !note.kind.is_inline() && !note.range.is_empty() && text.get(note.range.clone()).is_some()
    })
}

fn located_notes(item: &Item) -> impl Iterator<Item = (Option<Cell>, &str, &Annotation)> {
    let body = item
        .rich_text
        .iter()
        .flat_map(|rich| notes_in(&item.text, rich))
        .map(|note| (None, item.text.as_str(), note));
    let cells = item
        .rich_text
        .iter()
        .flat_map(RichText::tables)
        .flat_map(|table| {
            table
                .formatted_cells()
                .flat_map(move |(row, column, text, rich)| {
                    let cell = Cell {
                        table: table.id,
                        row,
                        column,
                    };
                    notes_in(text, rich).map(move |note| (Some(cell), text, note))
                })
        });
    body.chain(cells)
}

fn locate_note(item: &Item, id: Uuid) -> Option<(Option<Cell>, &str, &Annotation)> {
    let mut matches = located_notes(item).filter(|(_, _, note)| note.id == id);
    let note = matches.next()?;
    matches.next().is_none().then_some(note)
}

fn change_annotation(
    item: &mut Item,
    id: Uuid,
    change: impl FnOnce(&mut RichText) -> bool,
) -> bool {
    let Some((cell, _, _)) = locate_note(item, id) else {
        return false;
    };
    let Some(rich) = item.rich_text.as_mut() else {
        return false;
    };
    if let Some(cell) = cell {
        let Some(table) = rich.table_mut(cell.table) else {
            return false;
        };
        let Some(mut formatting) = table.cell_formatting(cell.row, cell.column).cloned() else {
            return false;
        };
        change(&mut formatting) && table.set_cell_formatting(cell.row, cell.column, formatting)
    } else {
        change(rich)
    }
}

fn focus_anchor(ui: &egui::Ui, item: &Item, body: Id, id: Uuid) -> bool {
    let Some((cell, text, note)) = locate_note(item, id) else {
        return false;
    };
    let widget = cell.map_or(body, |cell| cell.widget(body));
    find_view::select_and_scroll(ui.ctx(), widget, text, note.range.clone(), true);
    ui.ctx().request_repaint();
    true
}

fn note_name(kind: AnnotationKind) -> &'static str {
    if kind == AnnotationKind::Footnote {
        "Footnote"
    } else {
        "Comment"
    }
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn add_or_convert(item: &mut Item, range: Range<usize>, kind: AnnotationKind) -> Option<Uuid> {
    if range.is_empty() || item.text.get(range.clone()).is_none() {
        return None;
    }
    let rich = item.rich_text.get_or_insert_with(Default::default);
    add_at_range(&item.text, rich, range, kind)
}

fn add_at_range(
    text: &str,
    rich: &mut RichText,
    range: Range<usize>,
    kind: AnnotationKind,
) -> Option<Uuid> {
    if range.is_empty() || text.get(range.clone()).is_none() {
        return None;
    }
    let existing = {
        let mut matches = notes_in(text, rich).filter(|note| overlaps(&note.range, &range));
        let existing = matches.next().map(|note| (note.id, note.range.clone()));
        if matches.next().is_some()
            || rich
                .links()
                .iter()
                .any(|link| overlaps(&link.range, &range))
        {
            return None;
        }
        existing
    };
    if let Some((id, anchor)) = existing {
        if range.start < anchor.start || range.end > anchor.end {
            return None;
        }
        let note = rich.annotation_mut(id)?;
        note.kind = kind;
        Some(id)
    } else {
        rich.add_annotation(text, range, kind, "")
    }
}

fn add_in_cell(
    ui: &egui::Ui,
    item: &mut Item,
    body: Id,
    cell: Cell,
    kind: AnnotationKind,
) -> Option<Uuid> {
    if !table_structure::single_cell_selected(ui, body, cell) {
        return None;
    }
    let table = item.rich_text.as_mut()?.table_mut(cell.table)?;
    let text = table.rows().get(cell.row)?.get(cell.column)?;
    let mut range = rich_view::cursor_bytes(ui.ctx(), cell.widget(body), text)?;
    if range.is_empty() {
        range = crate::spell_check::word_at(text, range.start)?;
    }
    let mut formatting = table
        .cell_formatting(cell.row, cell.column)
        .cloned()
        .unwrap_or_default();
    let id = add_at_range(text, &mut formatting, range, kind)?;
    table.set_cell_formatting(cell.row, cell.column, formatting);
    Some(id)
}

fn use_pane(pane_active: bool, prefer_pane: bool, override_route: bool) -> bool {
    pane_active || (prefer_pane != override_route)
}

fn repaint(ctx: &egui::Context) {
    ctx.request_repaint();
    ctx.request_repaint_of(ctx.parent_viewport_id());
}

fn change_note(
    ui: &egui::Ui,
    workspace: &mut Workspace,
    document: Uuid,
    body: Id,
    action: &'static str,
    change: impl FnOnce(&mut Item) -> bool,
) -> bool {
    let Some(item) = workspace.project.get_mut(document) else {
        beep();
        return false;
    };
    let before = rich_view::TextSnapshot::capture(ui.ctx(), body, item);
    if !change(item) {
        beep();
        return false;
    }
    workspace
        .shared_text_history
        .record_action(ui, body, item, before, Some(action));
    item.mark_body_modified();
    workspace.edited();
    repaint(ui.ctx());
    true
}

enum BodyLinkAction {
    Set(Range<usize>, String),
    Remove(Range<usize>),
    Open(TextLink),
}

fn body_link_address_field(
    ui: &mut egui::Ui,
    draft_id: Id,
    address: &str,
    button: &str,
) -> Option<String> {
    let mut draft = ui
        .ctx()
        .data(|data| data.get_temp::<String>(draft_id))
        .unwrap_or_else(|| address.to_owned());
    let submit = ui
        .horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut draft).hint_text("https://"));
            ui.button(button).clicked()
        })
        .inner;
    ui.ctx().data_mut(|data| {
        if submit {
            data.remove::<String>(draft_id);
        } else {
            data.insert_temp(draft_id, draft.clone());
        }
    });
    submit.then(|| draft.trim().to_owned())
}

fn body_link_menu(
    ui: &mut egui::Ui,
    note: &Annotation,
    editor: Id,
    selection: Option<Range<usize>>,
) -> Option<BodyLinkAction> {
    ui.menu_button("Links", |ui| {
        if let Some(range) = selection {
            let draft = editor.with(("new link", &range, &note.body));
            if let Some(address) = body_link_address_field(ui, draft, "", "Link Selection") {
                ui.close();
                return Some(BodyLinkAction::Set(range, address));
            }
        } else if note.body_links().is_empty() {
            ui.label("Select note text to add a link.");
        }

        for link in note.body_links() {
            let Some(address) = note.body_link_address(link) else {
                continue;
            };
            let label = &note.body[link.range.clone()];
            let label: String = label.chars().take(50).collect();
            let action = ui
                .push_id(link.range.start, |ui| {
                    ui.menu_button(label, |ui| {
                        if ui.button("Open Link").clicked() {
                            ui.close_kind(egui::UiKind::Menu);
                            return Some(BodyLinkAction::Open(link.clone()));
                        }
                        let draft = editor.with(("edit link", &link.range, address, &note.body));
                        if let Some(address) =
                            body_link_address_field(ui, draft, address, "Save Link")
                        {
                            ui.close_kind(egui::UiKind::Menu);
                            return Some(BodyLinkAction::Set(link.range.clone(), address));
                        }
                        if ToolbarIcon::Trash.action(ui, "Remove Link", true).clicked() {
                            ui.close_kind(egui::UiKind::Menu);
                            return Some(BodyLinkAction::Remove(link.range.clone()));
                        }
                        None
                    })
                    .inner
                    .flatten()
                })
                .inner;
            if action.is_some() {
                ui.close();
                return action;
            }
        }
        None
    })
    .inner
    .flatten()
}

fn apply_body_link_action(
    ui: &egui::Ui,
    workspace: &mut Workspace,
    document: Uuid,
    body: Id,
    id: Uuid,
    action: BodyLinkAction,
) {
    if let BodyLinkAction::Open(link) = action {
        let address = workspace
            .project
            .get(document)
            .and_then(|item| locate_note(item, id))
            .and_then(|(_, _, note)| {
                note.body_links()
                    .contains(&link)
                    .then(|| note.body_link_address(&link))
                    .flatten()
            });
        if let Some(address) = address {
            workspace.open_editor_link(
                ui.ctx(),
                ReferenceTarget::External(address.to_owned()),
                false,
            );
        }
        return;
    }
    if let BodyLinkAction::Set(_, address) = &action
        && let Err(error) = ReferenceTarget::External(address.clone()).validate()
    {
        workspace.problem = Some(error.to_string());
        return;
    }
    change_note(ui, workspace, document, body, "Edit Linked Note", |item| {
        change_annotation(item, id, |rich| {
            let Some(note) = rich.annotation_mut(id) else {
                return false;
            };
            match action {
                BodyLinkAction::Set(range, address) => {
                    note.set_body_link(range, address).unwrap_or(false)
                }
                BodyLinkAction::Remove(range) => note.remove_body_link(&range),
                BodyLinkAction::Open(_) => unreachable!("handled before editing"),
            }
        })
    });
}

impl LinkedComments {
    pub(super) fn retarget(&mut self) {
        *self = Self {
            restore_pane: self.restore_pane,
            ..Self::default()
        };
    }

    pub(super) fn update_layout(&mut self, layout: &mut ReferencePanelLayout, text: bool) {
        if !text && layout.mode == ReferencePanelMode::CommentsFootnotes {
            self.restore_pane = true;
            layout.mode = ReferencePanelMode::EditorOnly;
        } else if text && std::mem::take(&mut self.restore_pane) {
            layout.mode = ReferencePanelMode::CommentsFootnotes;
        }
    }

    pub(super) fn leave_pane(&mut self) {
        self.editing = None;
        self.focus_editor = false;
        self.reveal_card = false;
    }

    pub(super) fn editor_focused(&self, ctx: &egui::Context, body: Id) -> bool {
        self.editing
            .is_some_and(|note| ctx.memory(|memory| memory.has_focus(note_editor(body, note))))
    }

    pub(super) fn history(
        &mut self,
        ui: &egui::Ui,
        workspace: &mut Workspace,
        document: Uuid,
        body: Id,
    ) {
        if !ui.is_enabled() || !self.editor_focused(ui.ctx(), body) {
            return;
        }
        if let Some(redo) = rich_view::history_shortcut(ui)
            && let Some(item) = workspace.project.get_mut(document)
            && matches!(
                workspace.shared_text_history.action(item, redo),
                Some(
                    "Add Comment"
                        | "Add Footnote"
                        | "Edit Linked Note"
                        | "Convert Linked Note"
                        | "Remove Linked Note"
                )
            )
            && workspace.shared_text_history.replay(ui, body, item, redo)
        {
            item.mark_body_modified();
            workspace.edited();
            repaint(ui.ctx());
        }
    }

    fn open(
        &mut self,
        ui: &egui::Ui,
        layout: &mut ReferencePanelLayout,
        id: Uuid,
        pane: bool,
        edit: bool,
        pointer: Option<Pos2>,
    ) {
        self.selected = Some(id);
        self.editing = (edit || !pane).then_some(id);
        self.focus_editor = edit;
        self.collapsed.remove(&id);
        self.reveal_card = pane;
        self.popover = (!pane).then(|| pointer.unwrap_or_else(|| ui.min_rect().center()));
        if pane {
            layout.mode = ReferencePanelMode::CommentsFootnotes;
        }
        ui.ctx().request_repaint();
    }

    pub(super) fn receive_anchor(
        &mut self,
        ui: &egui::Ui,
        workspace: &Workspace,
        document: Uuid,
        body: Id,
        layout: &mut ReferencePanelLayout,
    ) {
        if let Some(click) = take_anchor(ui, body) {
            if !workspace
                .project
                .get(document)
                .and_then(|item| locate_note(item, click.id))
                .is_some_and(|(cell, _, _)| cell == click.cell)
            {
                beep();
                return;
            }
            let pane = use_pane(
                layout.mode == ReferencePanelMode::CommentsFootnotes,
                workspace.preferences.reference_notes_open_in_pane,
                click.override_route,
            );
            self.open(ui, layout, click.id, pane, false, click.pointer);
        }
    }

    pub(super) fn receive_creation(
        &mut self,
        ui: &egui::Ui,
        workspace: &mut Workspace,
        document: Uuid,
        body: Id,
        layout: &mut ReferencePanelLayout,
    ) {
        if let Some((cell, pointer)) = new_cell_comment(ui, body)
            && let Some(id) = create_cell_comment(ui, workspace, document, body, cell)
        {
            self.open(
                ui,
                layout,
                id,
                workspace.preferences.reference_notes_open_in_pane,
                true,
                pointer,
            );
        }
    }

    pub(super) fn add_menu(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        document: Uuid,
        body: Id,
        layout: &mut ReferencePanelLayout,
    ) {
        ui.menu_button("Add Linked Note", |ui| {
            if self.add_buttons(ui, workspace, document, body, layout) {
                ui.close();
            }
        });
    }

    fn add_buttons(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        document: Uuid,
        body: Id,
        layout: &mut ReferencePanelLayout,
    ) -> bool {
        for (kind, label) in [
            (AnnotationKind::Comment, "Add Comment"),
            (AnnotationKind::Footnote, "Add Footnote"),
        ] {
            let response = ui.button(label);
            if !response.clicked() {
                continue;
            }
            let cell = table_structure::remembered(ui.ctx(), body);
            let mut added = None;
            if change_note(ui, workspace, document, body, label, |item| {
                added = if let Some(cell) = cell {
                    add_in_cell(ui, item, body, cell, kind)
                } else {
                    rich_view::cursor_bytes(ui.ctx(), body, &item.text)
                        .and_then(|range| add_or_convert(item, range, kind))
                };
                added.is_some()
            }) {
                self.open(
                    ui,
                    layout,
                    added.unwrap(),
                    workspace.preferences.reference_notes_open_in_pane,
                    true,
                    response.interact_pointer_pos(),
                );
                return true;
            }
        }
        false
    }

    pub(super) fn select_find_match(&mut self, note: Uuid, range: Range<usize>) {
        self.selected = Some(note);
        self.collapsed.remove(&note);
        self.reveal_card = true;
        self.find_match = Some((note, range));
    }

    pub(super) fn draw_cards(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        document: Uuid,
        body: Id,
        layout: &mut ReferencePanelLayout,
    ) {
        ui.horizontal_wrapped(|ui| self.add_buttons(ui, workspace, document, body, layout));
        self.draw_note_cards(ui, workspace, document, body, false);
    }

    fn draw_note_cards(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        document: Uuid,
        body: Id,
        inspector: bool,
    ) {
        let Some(item) = workspace.project.get(document) else {
            return;
        };
        let mut notes = located_notes(item)
            .map(|(cell, text, note)| (cell, note.clone(), text[note.range.clone()].to_owned()))
            .collect::<Vec<_>>();
        notes.sort_by_key(|(cell, note, _)| (cell.is_some(), note.range.start));
        if notes.is_empty() && !inspector {
            ui.label("No linked comments or footnotes.");
        }
        egui::ScrollArea::vertical()
            .id_salt("linked comments")
            .show(ui, |ui| {
                let mut focus_rows = crate::inspector_keyboard::Rows::default();
                for (cell, note, anchor) in notes {
                    let selected = self.selected == Some(note.id);
                    let card = egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.push_id((cell, note.id), |ui| {
                            ui.horizontal(|ui| {
                                let collapsed = self.collapsed.contains(&note.id);
                                if ui
                                    .small_button(if collapsed { "▸" } else { "▾" })
                                    .on_hover_text(if collapsed { "Expand" } else { "Collapse" })
                                    .clicked()
                                {
                                    if collapsed {
                                        self.collapsed.remove(&note.id);
                                    } else {
                                        self.collapsed.insert(note.id);
                                    }
                                }
                                let row = ui.selectable_label(
                                    selected, format!("{} · {anchor}", note_name(note.kind)),
                                );
                                if inspector {
                                    focus_rows.push(&row, selected);
                                }
                                if row.clicked() {
                                    self.selected = Some(note.id);
                                    if !workspace
                                        .project
                                        .get(document)
                                        .is_some_and(|item| focus_anchor(ui, item, body, note.id))
                                    {
                                        beep();
                                    }
                                }
                            });
                            if !self.collapsed.contains(&note.id) {
                                self.note_controls(ui, workspace, document, body, &note, false);
                            }
                        });
                    });
                    if selected && std::mem::take(&mut self.reveal_card) {
                        card.response.scroll_to_me(Some(egui::Align::Center));
                    }
                }
                if inspector {
                    focus_rows.finish(
                        ui, crate::inspector_keyboard::Section::Comments, document,
                        "No linked comments or footnotes.",
                    );
                }
            });
    }

    fn note_controls(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        document: Uuid,
        body: Id,
        note: &Annotation,
        popover: bool,
    ) {
        let author = note
            .comment_details
            .as_ref()
            .map(|details| details.author.as_str())
            .filter(|author| !author.is_empty());
        let number = note
            .footnote_number
            .filter(|_| note.kind == AnnotationKind::Footnote);
        if author.is_some() || number.is_some() || note.color.is_some() {
            ui.horizontal_wrapped(|ui| {
                if let Some(author) = author {
                    ui.label(author);
                }
                if let Some(number) = number {
                    ui.label(format!("#{number}"));
                }
                if let Some(color) = note.color {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        rect,
                        2.0,
                        egui::Color32::from_rgba_unmultiplied(
                            color.red,
                            color.green,
                            color.blue,
                            color.alpha,
                        ),
                    );
                    response.on_hover_text(format!(
                        "Note color #{:02X}{:02X}{:02X}",
                        color.red, color.green, color.blue,
                    ));
                }
            });
        }
        let editing = self.editing == Some(note.id) && self.popover.is_some() == popover;
        let editor = note_editor(body, note.id);
        let mut selection = None;
        let mut text_changed = false;
        if editing {
            let (focused, previously_focused) = ui.memory(|memory| {
                (
                    memory.has_focus(editor),
                    memory.had_focus_last_frame(editor),
                )
            });
            let done = ui.input_mut(|input| {
                ((focused || previously_focused) && input.consume_key(Modifiers::NONE, Key::Escape))
                    || (focused && input.consume_key(Modifiers::NONE, Key::Enter))
            });
            // Shared history restores body text, emphasis, and links together.
            if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), editor) {
                state.clear_undoer();
                state.store(ui.ctx(), editor);
            }
            let before = rich_view::cursor_bytes(ui.ctx(), editor, &note.body);
            let mut text = note.body.clone();
            let find_changed = workspace.find.metadata(ui, editor, &mut text, false);
            let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, width| {
                let text = buffer.as_str();
                let mut layout = if text == note.body {
                    rich_view::comment_body_layout(ui, note, None)
                } else {
                    let mut updated = note.clone();
                    updated.update_body(text.to_owned(), before.clone(), None);
                    rich_view::comment_body_layout(ui, &updated, None)
                };
                layout.wrap.max_width = width;
                ui.fonts_mut(|fonts| fonts.layout_job(layout))
            };
            let output = egui::TextEdit::multiline(&mut text)
                .id(editor)
                .desired_rows(3)
                .desired_width(ui.available_width())
                .hint_text("Note text")
                .layouter(&mut layouter)
                .show(ui);
            find_view::scroll_to_match(ui, &output);
            let caret = output
                .cursor_range
                .filter(|range| range.is_empty())
                .and_then(|range| crate::char_byte(&text, range.primary.index));
            let response = output.response;
            if std::mem::take(&mut self.focus_editor) {
                response.request_focus();
            }
            text_changed = find_changed || response.changed();
            if text_changed {
                let (before, caret) = if find_changed {
                    (None, None)
                } else {
                    (before, caret)
                };
                change_note(ui, workspace, document, body, "Edit Linked Note", |item| {
                    change_annotation(item, note.id, |rich| {
                        let Some(note) = rich.annotation_mut(note.id) else {
                            return false;
                        };
                        note.update_body(text, before, caret);
                        true
                    })
                });
            } else if !done {
                selection = rich_view::selected_bytes(ui.ctx(), editor, &text);
            }
            if done {
                response.surrender_focus();
                if let Some(item) = workspace.project.get(document)
                    && locate_note(item, note.id).is_some_and(|(cell, _, _)| cell.is_some())
                {
                    focus_anchor(ui, item, body, note.id);
                }
                self.editing = None;
                if popover {
                    self.popover = None;
                }
            }
        } else {
            let highlight = self
                .find_match
                .as_ref()
                .filter(|(id, _)| *id == note.id)
                .map(|(_, range)| range);
            ui.label(rich_view::comment_body_layout(ui, note, highlight));
        }
        ui.horizontal_wrapped(|ui| {
            if !text_changed
                && (editing || !note.body_links().is_empty())
                && let Some(action) = body_link_menu(ui, note, editor, selection)
            {
                apply_body_link_action(ui, workspace, document, body, note.id, action);
                if editing {
                    ui.memory_mut(|memory| memory.request_focus(editor));
                }
            }
            if !editing && ToolbarIcon::Pencil.action(ui, "Edit", true).clicked() {
                if workspace
                    .project
                    .get(document)
                    .is_some_and(|item| locate_note(item, note.id).is_some())
                {
                    self.selected = Some(note.id);
                    self.editing = Some(note.id);
                    self.focus_editor = true;
                    ui.ctx().request_repaint();
                } else {
                    beep();
                }
            }
            let kind = if note.kind == AnnotationKind::Comment {
                AnnotationKind::Footnote
            } else {
                AnnotationKind::Comment
            };
            if ui
                .button(format!("Convert to {}", note_name(kind)))
                .clicked()
                && change_note(
                    ui,
                    workspace,
                    document,
                    body,
                    "Convert Linked Note",
                    |item| {
                        change_annotation(item, note.id, |rich| {
                            let Some(note) = rich.annotation_mut(note.id) else {
                                return false;
                            };
                            note.kind = kind;
                            true
                        })
                    },
                )
            {
                self.selected = Some(note.id);
                self.editing = Some(note.id);
                self.focus_editor = true;
            }
            if ToolbarIcon::Trash.action(ui, "Remove", true).clicked()
                && change_note(
                    ui,
                    workspace,
                    document,
                    body,
                    "Remove Linked Note",
                    |item| change_annotation(item, note.id, |rich| rich.remove_annotation(note.id)),
                )
            {
                if self.editing == Some(note.id) {
                    self.editing = None;
                    ui.memory_mut(|memory| memory.request_focus(body));
                }
                if self.selected == Some(note.id) {
                    self.selected = None;
                }
                if popover {
                    self.popover = None;
                }
            }
        });
    }

    pub(super) fn draw_popover(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        document: Uuid,
        body: Id,
    ) {
        let Some((position, id)) = self.popover.zip(self.selected) else {
            return;
        };
        let Some(note) = workspace
            .project
            .get(document)
            .and_then(|item| locate_note(item, id).map(|(_, _, note)| note))
            .cloned()
        else {
            self.popover = None;
            return;
        };
        let clip = ui.clip_rect();
        let width = (clip.width() - 16.0).clamp(80.0, 270.0);
        let position = egui::pos2(
            position
                .x
                .clamp(clip.left(), (clip.right() - width - 16.0).max(clip.left())),
            position
                .y
                .clamp(clip.top(), (clip.bottom() - 130.0).max(clip.top())),
        );
        let focused = self.editor_focused(ui.ctx(), body);
        egui::Area::new(scope(body).with("popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(position)
            .show(ui.ctx(), |popup| {
                egui::Frame::popup(popup.style()).show(popup, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.strong(note_name(note.kind));
                        if ui.button("Close").clicked()
                            || (!focused
                                && ui.input_mut(|input| {
                                    input.consume_key(Modifiers::NONE, Key::Escape)
                                }))
                        {
                            self.popover = None;
                            self.editing = None;
                            if let Some(item) = workspace.project.get(document)
                                && locate_note(item, note.id)
                                    .is_some_and(|(cell, _, _)| cell.is_some())
                            {
                                focus_anchor(ui, item, body, note.id);
                            }
                        }
                    });
                    if self.popover.is_some() {
                        self.note_controls(ui, workspace, document, body, &note, true);
                    }
                });
            });
    }
}

fn create_cell_comment(
    ui: &egui::Ui,
    workspace: &mut Workspace,
    document: Uuid,
    body: Id,
    cell: Cell,
) -> Option<Uuid> {
    let mut added = None;
    change_note(ui, workspace, document, body, "Add Comment", |item| {
        added = add_in_cell(ui, item, body, cell, AnnotationKind::Comment);
        added.is_some()
    });
    added
}

impl Workspace {
    fn take_table_comments(&mut self, secondary: bool, body: Id) -> LinkedComments {
        let slot = &mut self.table_comments[usize::from(secondary)];
        let mut state = std::mem::take(&mut slot.1);
        if slot.0.replace(body) != Some(body) {
            state.retarget();
        }
        state
    }

    pub(crate) fn linked_comment_actions(
        &mut self,
        ui: &mut egui::Ui,
        document: Uuid,
        body: Id,
        secondary: bool,
    ) {
        let clicked = take_anchor(ui, body);
        let creation = new_cell_comment(ui, body);
        let active = self.table_comments[usize::from(secondary)].0 == Some(body);
        if clicked.is_none() && creation.is_none() && !active {
            return;
        }
        let mut state = self.take_table_comments(secondary, body);
        let mut layout = ReferencePanelLayout::default();
        let route = creation
            .and_then(|(cell, pointer)| {
                let id = create_cell_comment(ui, self, document, body, cell)?;
                Some((id, pointer, true, false))
            })
            .or_else(|| {
                let click = clicked?;
                let item = self.project.get(document)?;
                let (cell, _, _) = locate_note(item, click.id)?;
                (cell == click.cell).then_some((
                    click.id,
                    click.pointer,
                    false,
                    click.override_route,
                ))
            });
        if let Some((id, pointer, edit, popup)) = route {
            self.active_secondary = secondary;
            let pane = !popup && self.focus.is_none() && self.inspector_target() == Some(document);
            if pane {
                self.inspector = true;
                self.inspector_tab = InspectorTab::Annotations;
            }
            state.open(ui, &mut layout, id, pane, edit, pointer);
        }
        if state.popover.is_some() {
            state.history(ui, self, document, body);
            state.draw_popover(ui, self, document, body);
        }
        self.table_comments[usize::from(secondary)].1 = state;
    }

    pub(crate) fn inspector_linked_comments(&mut self, ui: &mut egui::Ui, document: Uuid) {
        if !self.project.get(document).is_some_and(has_linked_notes) {
            crate::inspector_keyboard::Rows::default().finish(
                ui, crate::inspector_keyboard::Section::Comments, document,
                "No linked comments or footnotes.",
            );
            return;
        }
        let secondary = self.inspector_pane.unwrap_or(self.active_secondary);
        let body = Id::new(("body", document, secondary));
        let mut state = self.take_table_comments(secondary, body);
        state.history(ui, self, document, body);
        let section = crate::inspector_keyboard::Section::Comments;
        let expand = crate::inspector_keyboard::requested(ui, section, document);
        let disclosure = egui::CollapsingHeader::new("Linked Comments and Footnotes")
            .default_open(true)
            .open(expand.then_some(true))
            .show(ui, |ui| {
                state.draw_note_cards(ui, self, document, body, true);
            });
        crate::inspector_keyboard::request_widget(ui, section, document, &disclosure.header_response);
        self.table_comments[usize::from(secondary)].1 = state;
    }
}

fn note_editor(body: Id, note: Uuid) -> Id {
    scope(body).with(note)
}

#[cfg(test)]
mod tests;
