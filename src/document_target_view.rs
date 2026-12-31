use crate::ui_language::tr;
use super::egui::{self, Color32, Context, Id, Key, Modifiers, Ui};
use super::{Kind, ProjectEdit, Workspace, rich_view};
use scribbler::{
    preferences::PageViewPreferences,
    progress::{Counts, DocumentTarget, DocumentTargetProgress, DocumentTargetUnit},
};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct State {
    pub(super) settings: Option<Settings>,
    suggested_unit: Option<DocumentTargetUnit>,
}

pub(super) enum OutlineTargetEdit {
    Quantity(Uuid),
    Settings(Uuid),
    Unit(Uuid, DocumentTargetUnit),
}

fn parse_quantity(input: &str) -> Option<u64> {
    let input = input.trim();
    if input.bytes().all(|byte| byte.is_ascii_digit()) {
        input.parse().ok()
    } else {
        None
    }
}

pub(super) struct Settings {
    document: Uuid,
    target: DocumentTarget,
    quantities: [String; 3],
    attempted: bool,
    quantity_only: bool,
}

impl Settings {
    fn new(
        document: Uuid,
        mut target: DocumentTarget,
        suggestion: Option<DocumentTargetUnit>,
    ) -> Self {
        if target.goal == 0
            && let Some(unit) = suggestion
        {
            target.unit = unit;
        }
        Self {
            document,
            target,
            quantities: [target.goal, target.minimum, target.allowance]
                .map(|value| value.to_string()),
            attempted: false,
            quantity_only: false,
        }
    }

    fn values(&self) -> [Option<u64>; 3] {
        self.quantities
            .each_ref()
            .map(|input| parse_quantity(input))
    }

    fn validated(&self) -> Option<DocumentTarget> {
        let [Some(goal), Some(minimum), Some(allowance)] = self.values() else {
            return None;
        };
        Some(DocumentTarget {
            goal,
            minimum,
            allowance,
            ..self.target
        })
    }

    fn draw_fields(&mut self, ui: &mut Ui) {
        egui::Grid::new("document target quantities").show(ui, |ui| {
            for (i, label) in ["Goal", "Minimum", "Allowance"].into_iter().enumerate() {
                let label = ui.label(label);
                ui.add(egui::TextEdit::singleline(&mut self.quantities[i]).desired_width(130.0))
                    .labelled_by(label.id);
                if self.attempted && self.values()[i].is_none() {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        "Enter a nonnegative whole number in range.",
                    );
                }
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr("Unit"));
            ui.radio_value(&mut self.target.unit, DocumentTargetUnit::Words, "Words");
            ui.radio_value(
                &mut self.target.unit,
                DocumentTargetUnit::Characters,
                "Characters",
            );
        });
        ui.checkbox(&mut self.target.show_allowance, "Show allowance");
        ui.checkbox(&mut self.target.show_overrun, "Show overrun");
        ui.checkbox(&mut self.target.notify, "Threshold notifications");
    }
}

impl Workspace {
    pub(super) fn document_target(&self, id: Uuid) -> DocumentTarget {
        self.project
            .targets
            .as_ref()
            .map_or_else(DocumentTarget::default, |progress| {
                progress.document_target(id)
            })
    }

    pub(super) fn open_document_target(&mut self, id: Uuid) {
        self.document_targets.settings = Some(Settings::new(
            id,
            self.document_target(id),
            self.document_targets.suggested_unit,
        ));
    }

    pub(super) fn edit_outline_target(&mut self, edit: Option<OutlineTargetEdit>) {
        match edit {
            Some(OutlineTargetEdit::Settings(id)) if self.outline_target_exists(id) => {
                self.open_document_target(id);
            }
            Some(OutlineTargetEdit::Quantity(id)) if self.outline_target_exists(id) => {
                let mut settings = Settings::new(id, self.document_target(id), None);
                settings.quantity_only = true;
                self.document_targets.settings = Some(settings);
            }
            Some(OutlineTargetEdit::Unit(id, unit)) if self.outline_target_exists(id) => {
                self.document_targets.suggested_unit = Some(unit);
                self.apply_document_target(
                    id,
                    DocumentTarget {
                        unit,
                        ..self.document_target(id)
                    },
                );
            }
            _ => {}
        }
    }

    fn outline_target_exists(&self, id: Uuid) -> bool {
        self.project
            .get(id)
            .is_some_and(super::group_document_targets::eligible)
    }

    fn apply_outline_quantity(&mut self, id: Uuid, input: &str) -> bool {
        let Some(goal) = parse_quantity(input).filter(|_| self.outline_target_exists(id)) else {
            return false;
        };
        self.apply_document_target(
            id,
            DocumentTarget {
                goal,
                ..self.document_target(id)
            },
        );
        true
    }

    pub(super) fn draw_document_target_settings(&mut self, ctx: &Context) {
        let Some(settings) = &mut self.document_targets.settings else {
            return;
        };
        let document = settings.document;
        let Some(item) = self.project.get(document).filter(|item| {
            if settings.quantity_only {
                super::group_document_targets::eligible(item)
            } else {
                matches!(item.kind, Kind::Draft | Kind::Folder | Kind::Text)
            }
        }) else {
            self.document_targets.settings = None;
            return;
        };
        let enter = ctx.input(|input| input.key_pressed(Key::Enter));
        let response = egui::Modal::new(Id::new("document target settings")).show(ctx, |ui| {
            ui.heading("Document Target");
            ui.label(&item.title);
            if settings.quantity_only {
                let label = ui.label(tr("Goal"));
                ui.text_edit_singleline(&mut settings.quantities[0])
                    .labelled_by(label.id);
                if settings.attempted && parse_quantity(&settings.quantities[0]).is_none() {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        "Enter a nonnegative whole number in range.",
                    );
                }
            } else {
                settings.draw_fields(ui);
            }
            ui.horizontal(|ui| {
                let cancel = ui.button(tr("Cancel")).clicked();
                let apply = ui.button(tr("Apply")).clicked();
                (cancel, apply)
            })
            .inner
        });
        let (cancel, apply) = response.inner;
        if cancel || response.should_close() {
            self.document_targets.settings = None;
        } else if apply || enter {
            settings.attempted = true;
            if settings.quantity_only {
                let input = settings.quantities[0].clone();
                if self.apply_outline_quantity(document, &input) {
                    self.document_targets.settings = None;
                    ctx.request_repaint();
                }
            } else if let Some(target) = settings.validated() {
                self.document_targets.settings = None;
                self.apply_document_target(document, target);
                ctx.request_repaint();
            }
        }
    }

    fn apply_document_target(&mut self, id: Uuid, after: DocumentTarget) {
        if after.goal > 0 {
            self.document_targets.suggested_unit = Some(after.unit);
        }
        let before = self.document_target(id);
        if before == after || !self.project.set_document_target(id, after) {
            return;
        }
        self.binder_undo
            .push(ProjectEdit::DocumentTarget { id, before, after });
        self.binder_redo.clear();
        self.edited();
    }

    pub(super) fn project_metadata_history_shortcut(&mut self, ui: &Ui) {
        let redo = ui.input(|input| input.modifiers.shift);
        if self.binder_history_entry(redo).is_some_and(ProjectEdit::editor_fallback)
            && self.can_replay_binder_history(redo)
            && self
                .focused_scrivenings_pane(ui)
                .is_none_or(|pane| self.scrivenings_history_target(pane, redo).is_none())
            && self.editor_history_target(ui).is_none_or(|(body, item)| {
                !self.can_replay_text_history(ui.ctx(), body, item, redo)
            })
            && ui.input_mut(|input| {
                input.consume_key(
                    Modifiers::COMMAND
                        | if redo {
                            Modifiers::SHIFT
                        } else {
                            Modifiers::NONE
                        },
                    Key::Z,
                )
            })
        {
            self.replay_binder_history(redo);
            ui.ctx().request_repaint();
        }
    }
}

pub(super) fn footer(
    ui: &mut Ui,
    body: Id,
    text: &str,
    preferences: &PageViewPreferences,
    target: DocumentTarget,
) -> bool {
    let selected = rich_view::cursor_bytes(ui.ctx(), body, text)
        .filter(|range| !range.is_empty())
        .and_then(|range| text.get(range));
    let whole = Counts::from_text(text);
    let selection = selected.map(Counts::from_text);
    for (unit, visible) in [
        (DocumentTargetUnit::Words, preferences.words),
        (DocumentTargetUnit::Characters, preferences.characters),
    ] {
        if visible {
            ui.label(count_label(whole, selection, unit, target));
        }
    }
    let count = target.unit.count(whole);
    if let Some(progress) = target.progress(count) {
        draw_progress(ui, progress).on_hover_text(format!(
            "{count} / {} {}",
            target.goal,
            tr(target.unit.label())
        ));
    }
    ui.button(tr("Target…"))
        .on_hover_text(tr("Document target settings"))
        .clicked()
}

fn count_label(
    whole: Counts,
    selection: Option<Counts>,
    unit: DocumentTargetUnit,
    target: DocumentTarget,
) -> String {
    let count = unit.count(selection.unwrap_or(whole));
    if selection.is_none() && target.goal > 0 && target.unit == unit {
        let count = if count < target.minimum {
            format!("({count})")
        } else {
            count.to_string()
        };
        format!("{count} / {} {}", target.goal, tr(unit.label()))
    } else {
        format!("{count} {}", tr(unit.label()))
    }
}

pub(super) fn draw_progress(ui: &mut Ui, progress: DocumentTargetProgress) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(88.0, 12.0), egui::Sense::hover());
    let painter = ui.painter();
    let x = |fraction: f32| rect.left() + fraction * rect.width();
    painter.rect_filled(rect, 2.0, ui.visuals().widgets.inactive.bg_fill);
    let fill = if progress.below_minimum {
        ui.visuals().warn_fg_color
    } else {
        ui.visuals().selection.bg_fill
    };
    painter.rect_filled(
        egui::Rect::from_min_max(rect.min, egui::pos2(x(progress.fill), rect.bottom())),
        2.0,
        fill,
    );
    if let Some(overrun) = progress.overrun {
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.center().y),
                egui::pos2(x(overrun), rect.bottom()),
            ),
            1.0,
            ui.visuals().error_fg_color,
        );
    }
    let marker = |fraction, y, color| {
        let x = x(fraction).clamp(rect.left() + 1.0, rect.right() - 1.0);
        painter.line_segment(
            [egui::pos2(x, y), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(2.0_f32, color),
        );
    };
    if let Some(goal) = progress.goal_marker {
        marker(goal, rect.top(), ui.visuals().text_color());
    }
    if let Some(minimum) = progress.minimum_marker {
        marker(minimum, rect.center().y, Color32::from_rgb(235, 178, 45));
    }
    response
}

pub(super) fn edited(
    target: DocumentTarget,
    focused: bool,
    previous: &str,
    current: &str,
    request: impl FnOnce(String),
) {
    if target.goal == 0 || !target.notify || !focused {
        return;
    }
    let count = |text| target.unit.count(Counts::from_text(text));
    if let Some((outcome, threshold)) = target.crossing(focused, count(previous), count(current)) {
        request(format!(
            "{} ({threshold} {})",
            outcome.label(),
            target.unit.label()
        ));
    }
}

#[cfg(test)]
impl Workspace {
    pub(super) fn test_document_target_sheet(&mut self, id: Uuid) -> DocumentTarget {
        self.open_document_target(id);
        self.document_targets
            .settings
            .take()
            .unwrap()
            .validated()
            .unwrap()
    }

    pub(super) fn test_apply_document_target(&mut self, id: Uuid, target: DocumentTarget) {
        self.apply_document_target(id, target);
    }
}

#[cfg(test)]
mod tests;
