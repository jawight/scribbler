use super::OutlineRow;
use eframe::egui::{self, Sense};
use uuid::Uuid;

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(super) struct OutlineCell {
    pub(super) item: Uuid,
    pub(super) field: OutlineTextField,
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(super) enum OutlineTextField {
    Title,
    Synopsis,
    Custom(Uuid),
}

#[derive(Clone)]
pub(super) struct OutlineEdit {
    pub(super) cell: OutlineCell,
    pub(super) draft: String,
    pub(super) request_focus: bool,
}

impl OutlineEdit {
    pub(super) fn begin(cell: OutlineCell) -> Self {
        Self {
            cell,
            draft: String::new(),
            request_focus: true,
        }
    }
}

pub(super) struct TextDisplay<'a> {
    pub value: &'a str,
    pub preview: Option<&'a str>,
    pub wrap: bool,
    pub fixed: bool,
    pub width: f32,
    pub frozen_height_width: Option<f32>,
    pub defer_edit_resize: bool,
}

pub(super) fn outline_text_cell(
    ui: &mut egui::Ui,
    cell: OutlineCell,
    display: TextDisplay<'_>,
    edit_id: egui::Id,
    edit: &mut Option<OutlineEdit>,
    pending: &mut Option<OutlineEdit>,
) -> egui::Response {
    let widget_id = edit_id.with(cell);
    let width = display.width;
    if let Some(active) = edit.as_mut().filter(|edit| edit.cell == cell) {
        let starting = active.request_focus;
        if starting {
            active.draft = display.value.to_owned();
            ui.memory_mut(|memory| memory.request_focus(widget_id));
        }
        let response = if cell.field == OutlineTextField::Synopsis && !display.fixed {
            let editor = egui::TextEdit::multiline(&mut active.draft)
                .id(widget_id)
                .lock_focus(true)
                .font(egui::TextStyle::Small)
                .margin(egui::Margin::ZERO)
                .desired_width(width)
                .desired_rows(1);
            if display.defer_edit_resize {
                let frozen_height = synopsis_galley(ui, display.value, width).size().y.max(16.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(width, frozen_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(width);
                        egui::ScrollArea::vertical()
                            .id_salt(widget_id)
                            .max_height(frozen_height)
                            .min_scrolled_height(frozen_height)
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                            )
                            .show(ui, |ui| ui.add_sized([width, 16.0], editor))
                            .inner
                    },
                )
                .inner
            } else {
                ui.add_sized([width, 16.0], editor)
            }
        } else {
            ui.add(
                egui::TextEdit::singleline(&mut active.draft)
                    .id(widget_id)
                    .lock_focus(true)
                    .desired_width(width),
            )
        };
        if starting {
            response.scroll_to_me(None);
        }
        active.request_focus = false;
        if response.has_focus() {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    widget_id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                )
            });
        }
        if response.lost_focus() {
            *pending = edit.take();
        }
        return response;
    }
    // The fallback preview is display text. The editor opens the stored synopsis.
    let text = display.preview.unwrap_or(display.value);
    let text = if text.is_empty() { " " } else { text };
    let mut label = egui::RichText::new(text);
    if cell.field == OutlineTextField::Synopsis {
        label = label.small();
    }
    if display.preview.is_some() {
        label = label.weak();
    }
    let wrap = if display.wrap && !display.fixed {
        egui::TextWrapMode::Wrap
    } else {
        egui::TextWrapMode::Truncate
    };
    let galley = egui::WidgetText::from(label).into_galley(
        ui,
        Some(wrap),
        width,
        egui::FontSelection::Default,
    );
    let minimum_height = if display.fixed {
        ui.spacing().interact_size.y
    } else {
        16.0
    };
    let response = if let Some(old_width) = display.frozen_height_width.filter(|_| !display.fixed) {
        let height = synopsis_galley(ui, text, old_width)
            .size()
            .y
            .max(minimum_height);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
        ui.painter()
            .with_clip_rect(rect)
            .galley(rect.min, galley, ui.visuals().text_color());
        response
    } else {
        let height = galley.size().y.max(minimum_height);
        ui.add_sized(
            [width, height],
            egui::Label::new(galley).sense(Sense::click()),
        )
    };
    let enter = response.has_focus()
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    if response.double_clicked() || enter {
        if let Some(previous) = edit.replace(OutlineEdit::begin(cell)) {
            *pending = Some(previous);
        }
        ui.ctx().request_repaint();
    }
    response
}

fn synopsis_galley(ui: &egui::Ui, text: &str, width: f32) -> std::sync::Arc<egui::Galley> {
    egui::WidgetText::from(egui::RichText::new(text).small()).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        width,
        egui::FontSelection::Default,
    )
}

pub(super) fn outline_edit_key(
    ui: &egui::Ui,
    edit_id: egui::Id,
    edit: &mut Option<OutlineEdit>,
    rows: &[OutlineRow],
    fields: &[OutlineTextField],
    show_synopses: bool,
    fixed_rows: bool,
) -> Option<OutlineEdit> {
    use egui::{Key, Modifiers};
    let active = edit.as_ref()?;
    let row = rows.iter().position(|row| row.id == active.cell.item);
    let column = fields.iter().position(|field| *field == active.cell.field);
    let widget_id = edit_id.with(active.cell);
    if row.is_none()
        || (column.is_none()
            && !(active.cell.field == OutlineTextField::Synopsis
                && show_synopses
                && fields.contains(&OutlineTextField::Title)))
    {
        ui.memory_mut(|memory| memory.surrender_focus(widget_id));
        return edit.take().filter(|edit| !edit.request_focus);
    }
    if active.request_focus || !ui.memory(|memory| memory.has_focus(widget_id)) {
        return None;
    }
    if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
        ui.memory_mut(|memory| memory.surrender_focus(widget_id));
        *edit = None;
        return None;
    }
    let row = row.unwrap_or_default();
    let column = column.unwrap_or_default();
    let cursor = egui::TextEdit::load_state(ui.ctx(), widget_id)
        .and_then(|state| state.cursor.char_range())
        .filter(|range| range.is_empty())
        .map(|range| range.primary.index);
    let index = row * fields.len() + column;
    let multiline = !fixed_rows && active.cell.field == OutlineTextField::Synopsis;
    let (target, commit) = ui.input_mut(|input| {
        let key = |input: &mut egui::InputState, key| {
            if let Some(index) = input.events.iter().position(|event| {
                matches!(event, egui::Event::Key { key: pressed, pressed: true, modifiers, .. }
                    if *pressed == key && modifiers.matches_exact(Modifiers::NONE))
            }) {
                input.events.remove(index);
                true
            } else {
                false
            }
        };
        if key(input, Key::Enter) {
            (None, true)
        } else if input.consume_key(Modifiers::SHIFT, Key::Tab) {
            (index.checked_sub(1), true)
        } else if key(input, Key::Tab) {
            (Some(index + 1), true)
        } else if !multiline && row > 0 && key(input, Key::ArrowUp) {
            (Some(index - fields.len()), true)
        } else if !multiline && row + 1 < rows.len() && key(input, Key::ArrowDown) {
            (Some(index + fields.len()), true)
        } else if column > 0 && cursor == Some(0) && key(input, Key::ArrowLeft) {
            (Some(index - 1), true)
        } else if column + 1 < fields.len()
            && cursor == Some(active.draft.chars().count())
            && key(input, Key::ArrowRight)
        {
            (Some(index + 1), true)
        } else {
            (None, false)
        }
    });
    if !commit {
        return None;
    }
    ui.memory_mut(|memory| memory.surrender_focus(widget_id));
    let pending = edit.take();
    if let Some(index) =
        target.filter(|index| !fields.is_empty() && *index < rows.len() * fields.len())
    {
        *edit = Some(OutlineEdit::begin(OutlineCell {
            item: rows[index / fields.len()].id,
            field: fields[index % fields.len()],
        }));
    }
    pending
}
