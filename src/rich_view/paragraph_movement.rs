use super::{cursor_bytes, table_structure};
use crate::egui::{self, Id, Key, Ui};
use scribbler::{
    project::{Item, Project},
    rich_text::RichText,
};
use uuid::Uuid;

#[derive(Clone, Copy)]
struct Target {
    body: Id,
    document: Uuid,
    cell: Option<table_structure::Cell>,
    writable: bool,
    frame: u64,
}

#[derive(Clone, Copy)]
struct Request {
    target: Target,
    up: bool,
}

fn target_key(ui: &Ui) -> Id {
    Id::new(("paragraph movement target", ui.ctx().viewport_id()))
}

fn request_key(body: Id) -> Id {
    body.with("paragraph movement request")
}

pub(crate) fn block_spanning_selection(ui: &Ui, body: Id) {
    let frame = ui.ctx().cumulative_frame_nr();
    ui.data_mut(|data| data.insert_temp(body.with("paragraph movement blocked"), frame));
}

fn spanning_selection(ui: &Ui, body: Id) -> bool {
    ui.data(|data| data.get_temp::<u64>(body.with("paragraph movement blocked")))
        == Some(ui.ctx().cumulative_frame_nr())
}

pub(super) fn observe(ui: &Ui, body: Id, document: Uuid) {
    let focus = ui.memory(|memory| memory.focused());
    let cell = table_structure::remembered(ui.ctx(), body);
    let frame = ui.ctx().cumulative_frame_nr();
    let key = target_key(ui);
    let writable = ui.is_enabled() && !spanning_selection(ui, body);
    if focus == Some(body) || cell.is_some_and(|cell| focus == Some(cell.widget(body))) {
        ui.data_mut(|data| {
            data.insert_temp(
                key,
                Target {
                    body,
                    document,
                    cell: cell.filter(|cell| focus == Some(cell.widget(body))),
                    writable,
                    frame,
                },
            );
        });
    } else if focus.is_none()
        && (egui::Popup::is_any_open(ui.ctx()) || ui.input(|input| input.pointer.any_down()))
    {
        // Edit can take keyboard focus while its popup is opening.
        ui.data_mut(|data| {
            if let Some(mut target) = data.get_temp::<Target>(key)
                && target.body == body
                && target.document == document
                && frame.saturating_sub(target.frame) <= 1
            {
                target.frame = frame;
                target.writable = writable;
                data.insert_temp(key, target);
            }
        });
    }
}

pub(crate) fn menu(ui: &mut Ui, project: &Project, local_body: Option<Id>) {
    let focus = ui.memory(|memory| memory.focused());
    let frame = ui.ctx().cumulative_frame_nr();
    let target = ui.data(|data| data.get_temp::<Target>(target_key(ui)));
    let target = target.filter(|target| {
        target.writable
            && !crate::style_selection::active(ui.ctx(), target.body)
            && frame.saturating_sub(target.frame) <= 1
            && local_body.is_none_or(|body| target.body == body)
            && focus.is_none_or(|focus| {
                focus
                    == target
                        .cell
                        .map_or(target.body, |cell| cell.widget(target.body))
            })
    });
    ui.menu_button("Move", |ui| {
        for (up, label) in [(true, "Up"), (false, "Down")] {
            let request = target.and_then(|target| {
                let item = project
                    .get(target.document)
                    .filter(|item| crate::reference_panels::editable(item))?;
                let unformatted = RichText::default();
                let rich = item.rich_text.as_ref().unwrap_or(&unformatted);
                let enabled = if let Some(cell) = target.cell {
                    table_structure::row_move(rich, cell, up).is_some()
                } else {
                    cursor_bytes(ui.ctx(), target.body, &item.text).is_some_and(|range| {
                        rich.can_move_paragraph_block_across_table(&item.text, range.clone(), up)
                            || rich.can_move_paragraphs(&item.text, range, up)
                    })
                };
                enabled.then_some(Request { target, up })
            });
            let shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                table_structure::movement_modifiers(),
                if up { Key::ArrowUp } else { Key::ArrowDown },
            ));
            if ui
                .add_enabled(
                    request.is_some(),
                    egui::Button::new(label).shortcut_text(shortcut),
                )
                .clicked()
                && let Some(request) = request
            {
                ui.data_mut(|data| {
                    data.insert_temp(request_key(request.target.body), Some(request))
                });
                ui.close();
            }
        }
    });
}

pub(super) fn apply(
    ui: &Ui,
    body: Id,
    item: &mut Item,
    baseline: &str,
) -> (bool, Option<table_structure::Edit>, Option<&'static str>) {
    let request = ui.data_mut(|data| {
        data.remove_temp::<Option<Request>>(request_key(body))
            .flatten()
    });
    if !ui.is_enabled() || item.text != baseline || !crate::reference_panels::editable(item) {
        return (false, None, None);
    }
    let up = if let Some(request) = request.filter(|request| request.target.document == item.id) {
        if let Some(cell) = request.target.cell {
            let edit = item
                .rich_text
                .as_ref()
                .and_then(|rich| table_structure::row_move(rich, cell, request.up));
            return (false, edit, None);
        }
        request.up
    } else {
        if !ui.memory(|memory| memory.has_focus(body)) {
            return (false, None, None);
        }
        let Some((up, _)) = [(true, Key::ArrowUp), (false, Key::ArrowDown)]
            .into_iter()
            .find(|(_, key)| {
                crate::script_view::consume_exact(ui, table_structure::movement_modifiers(), *key)
            })
        else {
            return (false, None, None);
        };
        up
    };
    if spanning_selection(ui, body) {
        return (false, None, None);
    }
    if let Some(range) = cursor_bytes(ui.ctx(), body, &item.text) {
        let mut unformatted = RichText::default();
        let rich = item.rich_text.as_mut().unwrap_or(&mut unformatted);
        let across_table = rich.move_paragraph_block_across_table(&item.text, range.clone(), up);
        let keep_selection = across_table.as_ref().is_some_and(|moved| moved.count == 1);
        let moved = across_table.or_else(|| rich.move_paragraphs(&mut item.text, range, up));
        if let Some(moved) = moved {
            if !keep_selection {
                crate::find_view::select_and_scroll(
                    ui.ctx(),
                    body,
                    &item.text,
                    moved.selection,
                    true,
                );
            }
            let action = match (up, moved.count == 1) {
                (true, true) => "Move Paragraph Up",
                (false, true) => "Move Paragraph Down",
                (true, false) => "Move Paragraphs Up",
                (false, false) => "Move Paragraphs Down",
            };
            return (true, None, Some(action));
        }
    }
    crate::beep();
    (false, None, None)
}

#[cfg(test)]
mod tests;
