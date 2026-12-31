use eframe::egui::{self, Ui};
use scribbler::{
    group_views::{OutlineColumns, OutlineCountColumns, OutlineCustomColumn},
    metadata::{FieldDefinition, FieldKind, FieldValue, valid_date},
    project::{Item, Project},
};
use uuid::Uuid;

use super::BoardOutcome;

pub(super) fn chooser(
    ui: &mut Ui,
    project: &mut Project,
    secondary: bool,
    outcome: &mut BoardOutcome,
) {
    let index = usize::from(secondary);
    let mut columns = project.group_views.outline_columns;
    let mut counts = project.group_views.outline_count_columns[index];
    let mut keywords = project.group_views.outline_keywords[index];
    let mut keywords_visible = project.group_views.outline_keywords_visible(secondary);
    let mut custom = project
        .group_views
        .custom_columns(&project.metadata.fields, secondary);
    let previous = (columns, counts, custom.clone(), keywords);
    crate::editor_icon_menu(ui, crate::ToolbarIcon::Columns, "Columns", |ui| {
        ui.checkbox(&mut columns.title, "Title");
        ui.checkbox(&mut columns.label, "Label");
        ui.checkbox(&mut columns.status, "Status");
        if ui.checkbox(&mut keywords_visible, "Keywords").changed() {
            keywords.visible = Some(keywords_visible);
        }
        ui.indent("keyword presentation", |ui| {
            ui.add_enabled(
                keywords_visible,
                egui::Checkbox::new(&mut keywords.color_chips, "As Color Chips"),
            );
        });
        ui.checkbox(&mut columns.section_type, "Section Type");
        ui.checkbox(&mut columns.created_date, "Created Date");
        ui.checkbox(&mut columns.modified_date, "Modified Date");
        ui.checkbox(
            &mut columns.compile_inclusion,
            crate::outline_compile_inclusion::LABEL,
        );
        ui.checkbox(&mut columns.targets, "Document Targets");
        for (visible, heading) in [
            &mut counts.words,
            &mut counts.characters,
            &mut counts.total_words,
            &mut counts.total_characters,
        ]
        .into_iter()
        .zip(OutlineCountColumns::HEADINGS)
        {
            ui.checkbox(visible, heading);
        }
        ui.checkbox(
            &mut columns.compile_only_totals,
            "Count Only Compile-Included Items in Target Totals",
        );
        ui.separator();
        for field in &project.metadata.fields {
            let state = custom.iter_mut().find(|column| column.field == field.id);
            let mut visible = state.as_ref().is_some_and(|column| column.visible);
            if ui
                .push_id(field.id, |ui| ui.checkbox(&mut visible, &field.name))
                .inner
                .changed()
            {
                if let Some(state) = state {
                    state.visible = visible;
                } else {
                    custom.push(OutlineCustomColumn::new(field.id));
                }
            }
        }
        if ui.button("Custom Columns…").clicked() {
            outcome.custom_columns_settings = true;
            ui.close();
        }
    });
    if previous.0 == columns
        && previous.1 == counts
        && previous.2 == custom
        && previous.3 == keywords
    {
        return;
    }
    let has_columns = has_visible_columns(columns, counts, &custom, keywords_visible);
    let standard_changed = previous.0 != columns;
    let companion_has_columns = !standard_changed
        || has_visible_columns(
            columns,
            project.group_views.outline_count_columns[1 - index],
            &project
                .group_views
                .custom_columns(&project.metadata.fields, !secondary),
            project.group_views.outline_keywords_visible(!secondary),
        );
    if !has_columns || !companion_has_columns {
        crate::beep();
        return;
    }
    project.group_views.outline_columns = columns;
    project.group_views.outline_count_columns[index] = counts;
    project.group_views.outline_keywords[index] = keywords;
    if previous.2 != custom {
        project.group_views.outline_custom_columns[index] = Some(custom);
    }
    outcome.changed = true;
}

fn has_visible_columns(
    mut columns: OutlineColumns,
    counts: OutlineCountColumns,
    custom: &[OutlineCustomColumn],
    keywords_visible: bool,
) -> bool {
    columns.keywords = keywords_visible;
    columns.has_visible_columns()
        || counts.visibility().into_iter().any(|visible| visible)
        || custom.iter().any(|column| column.visible)
}

pub(super) enum LayoutChange {
    Width(Uuid, u16),
    Move(Uuid, bool),
}

pub(super) fn cell_width<R>(ui: &mut Ui, width: u16, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = f32::from(width.clamp(
        OutlineCustomColumn::MIN_WIDTH,
        OutlineCustomColumn::MAX_WIDTH,
    ));
    ui.allocate_ui_with_layout(
        egui::vec2(width, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            ui.spacing_mut().combo_width = width;
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            add(ui)
        },
    )
    .inner
}

pub(super) fn heading(
    ui: &mut Ui,
    column: OutlineCustomColumn,
    name: &str,
    index: usize,
    visible_count: usize,
) -> Option<LayoutChange> {
    let mut change = None;
    cell_width(ui, column.width, |ui| {
        ui.push_id(column.field, |ui| {
            ui.add(
                egui::Label::new(egui::RichText::new(name).strong()).sense(egui::Sense::click()),
            )
            .context_menu(|ui| {
                if ui
                    .add_enabled(index > 0, egui::Button::new("Move Left"))
                    .clicked()
                {
                    change = Some(LayoutChange::Move(column.field, false));
                    ui.close();
                }
                if ui
                    .add_enabled(index + 1 < visible_count, egui::Button::new("Move Right"))
                    .clicked()
                {
                    change = Some(LayoutChange::Move(column.field, true));
                    ui.close();
                }
                ui.horizontal(|ui| {
                    let mut width = column.width;
                    ui.label("Width");
                    if ui
                        .add(
                            egui::DragValue::new(&mut width).range(
                                OutlineCustomColumn::MIN_WIDTH..=OutlineCustomColumn::MAX_WIDTH,
                            ),
                        )
                        .changed()
                    {
                        change = Some(LayoutChange::Width(column.field, width));
                    }
                });
            });
        });
    });
    change
}

pub(super) fn apply_layout(project: &mut Project, secondary: bool, change: LayoutChange) -> bool {
    let mut columns = project
        .group_views
        .custom_columns(&project.metadata.fields, secondary);
    let id = match change {
        LayoutChange::Width(id, _) | LayoutChange::Move(id, _) => id,
    };
    let Some(index) = columns
        .iter()
        .position(|column| column.field == id && column.visible)
    else {
        return false;
    };
    match change {
        LayoutChange::Width(_, width) => columns[index].width = width,
        LayoutChange::Move(_, right) => {
            let target = if right {
                (index + 1..columns.len()).find(|&index| columns[index].visible)
            } else {
                (0..index).rev().find(|&index| columns[index].visible)
            };
            let Some(target) = target else { return false };
            columns.swap(index, target);
        }
    }
    project.group_views.outline_custom_columns[usize::from(secondary)] = Some(columns);
    true
}

pub(super) fn typed_cell(
    ui: &mut Ui,
    field: &FieldDefinition,
    item: &Item,
) -> Option<Option<FieldValue>> {
    let current = item.metadata.custom.get(&field.id);
    match field.kind {
        FieldKind::Checkbox => {
            let mut checked = field.checked(current);
            ui.checkbox(&mut checked, "")
                .on_hover_text(&field.name)
                .changed()
                .then_some(Some(FieldValue::Checkbox(checked)))
        }
        FieldKind::List => {
            let mut selected = match current {
                Some(FieldValue::List(id)) => Some(*id),
                _ => None,
            };
            crate::metadata_view::pick_choice(
                ui,
                "list",
                &mut selected,
                &field.options,
                field.none_caption.as_deref().unwrap_or("None"),
            )
            .then_some(selected.map(FieldValue::List))
        }
        FieldKind::Date => {
            let initial = match current {
                Some(FieldValue::Date(date)) => date.as_str(),
                _ => "",
            };
            date_cell(ui, field, initial)
        }
        FieldKind::Text => None,
    }
}

fn date_cell(ui: &mut Ui, field: &FieldDefinition, initial: &str) -> Option<Option<FieldValue>> {
    let draft_id = ui.make_persistent_id("Outliner date draft");
    let mut update = None;
    let display = if initial.is_empty() {
        "Set Date…".into()
    } else {
        field
            .formatted_date(initial)
            .unwrap_or_else(|| initial.into())
    };
    let popup = ui.menu_button(display, |ui| {
        let mut draft = ui
            .data(|data| data.get_temp::<String>(draft_id))
            .unwrap_or_else(|| initial.into());
        ui.add(egui::TextEdit::singleline(&mut draft).hint_text("YYYY-MM-DD"));
        let valid = draft.is_empty() || FieldDefinition::valid_date_input(&draft);
        if !valid {
            ui.colored_label(
                ui.visuals().error_fg_color,
                "Enter a valid date or timestamp.",
            );
        }
        if ui.add_enabled(valid, egui::Button::new("Apply")).clicked() {
            update = Some((!draft.is_empty()).then(|| {
                FieldValue::Date(if valid_date(&draft) {
                    format!("{draft} 00:00:00.000")
                } else {
                    draft.clone()
                })
            }));
            ui.close();
        } else {
            ui.data_mut(|data| data.insert_temp(draft_id, draft));
        }
    });
    if popup.inner.is_none() || update.is_some() {
        ui.data_mut(|data| data.remove::<String>(draft_id));
    }
    update
}
