use eframe::egui::{self, Ui};

const DEFAULT_WIDTH: u16 = 165;
const MIN_WIDTH: u16 = 128;
const MAX_WIDTH: u16 = 640;
pub(super) const DIVIDER: &str = "Resize Title Column";

pub(super) struct TitleWidth {
    pub display: f32,
    pub frozen: Option<f32>,
}

impl TitleWidth {
    pub(super) fn stored(width: Option<u16>) -> Self {
        Self {
            display: f32::from(width.unwrap_or(DEFAULT_WIDTH).clamp(MIN_WIDTH, MAX_WIDTH)),
            frozen: None,
        }
    }
}

pub(super) struct TitleDrag {
    start: f32,
    preview: f32,
}

pub(super) fn title_header(
    ui: &mut Ui,
    stored: Option<u16>,
    drag: &mut Option<TitleDrag>,
    defer_resize: bool,
    heading: impl FnOnce(&mut Ui),
) -> (TitleWidth, Option<u16>) {
    let mut width = TitleWidth::stored(stored);
    let previous = drag.as_ref().map_or(width.display, |drag| drag.preview);
    let height = ui.spacing().interact_size.y;
    let mut committed = None;
    let id = ui.make_persistent_id("outline title divider");
    ui.allocate_ui_with_layout(
        egui::vec2(previous, height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(previous);
            heading(ui);
            let right = ui.max_rect().right();
            let center = egui::pos2(right - 3.0, ui.max_rect().center().y);
            let rect = egui::Rect::from_center_size(center, egui::vec2(6.0, height));
            let response = ui.interact(rect, id, egui::Sense::drag());
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, DIVIDER));
            let response = response
                .on_hover_text(DIVIDER)
                .on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
            let stroke = ui.style().interact(&response).fg_stroke;
            ui.painter().vline(
                center.x,
                egui::Rangef::new(rect.top() + 3.0, rect.bottom() - 3.0),
                stroke,
            );

            if response.drag_started_by(egui::PointerButton::Primary) {
                *drag = Some(TitleDrag {
                    start: width.display,
                    preview: width.display,
                });
            }
            if let Some(active) = drag.as_mut() {
                if let Some(delta) = response.total_drag_delta() {
                    active.preview =
                        (active.start + delta.x).clamp(f32::from(MIN_WIDTH), f32::from(MAX_WIDTH));
                    width.display = active.preview;
                    width.frozen = defer_resize.then_some(active.start);
                    ui.ctx().request_repaint();
                } else if response.drag_stopped_by(egui::PointerButton::Primary) {
                    width.display = active.preview.round();
                    if width.display != active.start {
                        committed = Some(width.display as u16);
                    }
                    *drag = None;
                    ui.ctx().request_repaint();
                } else {
                    *drag = None;
                }
            }
        },
    );
    (width, committed)
}
