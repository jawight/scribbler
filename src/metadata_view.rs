use crate::ToolbarIcon;
use crate::ui_language::tr;
use std::collections::BTreeSet;
use std::hash::Hash;
use std::path::{Path, PathBuf};

use eframe::egui;
use scribbler::{
    backup::ProjectBackupSettings,
    metadata::{
        Choice, CustomDateDisplay, CustomDateTimezone, CustomTextAlignment, FieldDefinition,
        FieldKind, FieldValue, ProjectMetadata, StoryType, choice_name, valid_date,
    },
    project::{FootnoteMarker, Item, ItemTimestamp, Kind, Project},
};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct SettingsView {
    draft: Option<ProjectMetadata>,
    backup: ProjectBackupSettings,
    footnote_marker: FootnoteMarker,
    new_field_kind: FieldKind,
    show_custom_fields: bool,
    show_story_categories: bool,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct SettingsChanges {
    pub changed: bool,
    pub search_metadata_changed: bool,
    pub backup_preferences: bool,
    pub open_backup_folder: Option<PathBuf>,
}

impl SettingsView {
    pub(super) fn open(&mut self, project: &Project) {
        self.draft = Some(project.metadata.clone());
        self.backup = project.backup_settings.clone();
        self.footnote_marker = project.footnote_marker.clone();
        self.error = None;
        self.new_field_kind = FieldKind::Text;
        self.show_custom_fields = false;
        self.show_story_categories = false;
    }

    pub(super) fn open_custom_fields(&mut self, project: &Project) {
        self.open(project);
        self.show_custom_fields = true;
    }

    pub(super) fn open_categories_and_fields(&mut self, project: &Project) {
        self.open_custom_fields(project);
        self.show_story_categories = true;
    }

    pub(super) fn is_open(&self) -> bool {
        self.draft.is_some()
    }

    pub(super) fn close(&mut self) {
        self.draft = None;
    }

    pub(super) fn draw(
        &mut self,
        ctx: &egui::Context,
        project: &mut Project,
        backup_destination: Option<&Path>,
    ) -> SettingsChanges {
        let mut changes = SettingsChanges::default();
        let Some(mut draft) = self.draft.take() else {
            return changes;
        };
        let mut open = true;
        let mut commit = false;
        let mut cancel = false;
        egui::Window::new("Project Settings")
            .open(&mut open)
            .vscroll(true)
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.collapsing("Labels", |ui| {
                    edit_choices(ui, &mut draft.labels, "Label", true)
                });
                ui.collapsing(tr("Status"), |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Field name");
                        ui.text_edit_singleline(&mut draft.status_field_name);
                    });
                    edit_choices(ui, &mut draft.statuses, "Status", false)
                });
                ui.collapsing("Section Classification", |ui| {
                    edit_choices(ui, &mut draft.sections, "Section", false);
                    for (label, selection) in [
                        ("Groups", &mut draft.section_defaults.group),
                        (
                            "Text at Project Root",
                            &mut draft.section_defaults.top_level_text,
                        ),
                        ("Nested Text", &mut draft.section_defaults.nested_text),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(label);
                            pick_choice(ui, label, selection, &draft.sections, "None");
                        });
                    }
                });
                let show_story_categories = std::mem::take(&mut self.show_story_categories);
                egui::CollapsingHeader::new(tr("Story Categories"))
                    .open(show_story_categories.then_some(true))
                    .show(ui, |ui| edit_choices(ui, &mut draft.story_categories, "Category", false));
                let show_custom_fields = std::mem::take(&mut self.show_custom_fields);
                let custom_fields = egui::CollapsingHeader::new("Custom Fields")
                    .open(show_custom_fields.then_some(true));
                let custom_fields = custom_fields.show(ui, |ui| {
                    let mut remove = None;
                    let mut reorder = None;
                    let field_count = draft.fields.len();
                    for (index, definition) in draft.fields.iter_mut().enumerate() {
                        ui.push_id(definition.id, |ui| {
                            ui.horizontal(|ui| {
                                ui.text_edit_singleline(&mut definition.name);
                                ui.label(definition.kind.title());
                                if ToolbarIcon::MoveUp.action(ui, "Move field up", index > 0).clicked()
                                {
                                    reorder = Some((index, index - 1));
                                }
                                if ToolbarIcon::MoveDown.action(ui, "Move field down", index + 1 < field_count).clicked()
                                {
                                    reorder = Some((index, index + 1));
                                }
                                if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                                    remove = Some(index);
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(tr("Record Type"));
                                egui::ComboBox::from_id_salt("field story type")
                                    .selected_text(definition.story_type.map_or(tr("All Documents"), |kind| tr(kind.name())))
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut definition.story_type, None, tr("All Documents"));
                                        for kind in StoryType::ALL {
                                            ui.selectable_value(&mut definition.story_type, Some(kind), tr(kind.name()));
                                        }
                                    });
                            });
                            match definition.kind {
                                FieldKind::Text => {
                                    ui.checkbox(&mut definition.text_display.wraps, tr("Paragraph"));
                                }
                                FieldKind::Checkbox => {
                                    ui.checkbox(&mut definition.tick_by_default, "Tick by default");
                                }
                                FieldKind::List => {
                                    ui.indent("list options", |ui| {
                                        let mut caption =
                                            definition.none_caption.clone().unwrap_or_default();
                                        ui.horizontal(|ui| {
                                            ui.label("None caption");
                                            if ui.text_edit_singleline(&mut caption).changed() {
                                                definition.none_caption =
                                                    (!caption.is_empty()).then_some(caption);
                                            }
                                        });
                                        edit_choices(ui, &mut definition.options, "Option", false);
                                    });
                                }
                                FieldKind::Date => {
                                    let display_label = |format| match format {
                                        CustomDateDisplay::Numeric => "YYYY-MM-DD",
                                        CustomDateDisplay::NamedMonth => "Named month",
                                    };
                                    egui::ComboBox::from_label("Display format")
                                        .selected_text(display_label(definition.date_display))
                                        .show_ui(ui, |ui| {
                                            for format in [
                                                CustomDateDisplay::Numeric,
                                                CustomDateDisplay::NamedMonth,
                                            ] {
                                                ui.selectable_value(
                                                    &mut definition.date_display,
                                                    format,
                                                    display_label(format),
                                                );
                                            }
                                        });
                                    let timezone_label = |timezone| match timezone {
                                        CustomDateTimezone::Local => "Local",
                                        CustomDateTimezone::Utc => "UTC",
                                    };
                                    egui::ComboBox::from_label("Time zone")
                                        .selected_text(timezone_label(definition.date_timezone))
                                        .show_ui(ui, |ui| {
                                            for timezone in
                                                [CustomDateTimezone::Local, CustomDateTimezone::Utc]
                                            {
                                                ui.selectable_value(
                                                    &mut definition.date_timezone,
                                                    timezone,
                                                    timezone_label(timezone),
                                                );
                                            }
                                        });
                                }
                            }
                        });
                    }
                    if let Some(index) = remove {
                        draft.fields.remove(index);
                    } else if let Some((from, to)) = reorder {
                        draft.fields.swap(from, to);
                    }
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("new field type")
                            .selected_text(self.new_field_kind.title())
                            .show_ui(ui, |ui| {
                                for kind in FieldKind::ALL {
                                    ui.selectable_value(
                                        &mut self.new_field_kind,
                                        kind,
                                        kind.title(),
                                    );
                                }
                            });
                        if ui.button("Add Field").clicked() {
                            let name = next_name(
                                "Field",
                                draft
                                    .fields
                                    .iter()
                                    .map(|definition| definition.name.as_str()),
                            );
                            draft
                                .fields
                                .push(FieldDefinition::new(name, self.new_field_kind));
                        }
                    });
                });
                if show_custom_fields {
                    custom_fields.header_response.scroll_to_me(Some(egui::Align::TOP));
                }
                ui.collapsing("Formatting", |ui| {
                    ui.checkbox(&mut self.footnote_marker.enabled, "Use Footnote Marker");
                    ui.add_enabled_ui(self.footnote_marker.enabled, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Footnote Marker");
                            ui.text_edit_singleline(&mut self.footnote_marker.text);
                        });
                    });
                });
                if let Some(default) = backup_destination {
                    ui.collapsing("Backup", |ui| {
                        ui.checkbox(&mut self.backup.excluded, "Exclude from automatic backups");
                        if ui.button("Choose Custom Backup Folder…").clicked()
                            && let Some(folder) = rfd::FileDialog::new().pick_folder()
                        {
                            self.backup.custom_folder = Some(folder);
                        }
                        if let Some(folder) = &self.backup.custom_folder {
                            let clear = ui
                                .horizontal(|ui| {
                                    ui.label(folder.to_string_lossy());
                                    ui.button("Use Default Folder").clicked()
                                })
                                .inner;
                            if clear {
                                self.backup.custom_folder = None;
                            }
                        }
                        let effective = self.backup.effective_folder(default);
                        ui.label(effective.to_string_lossy());
                        if ui.button("Open Backup Folder").clicked() {
                            changes.open_backup_folder = Some(effective.to_owned());
                        }
                        if ui.button("Open Backup Preferences").clicked() {
                            changes.backup_preferences = true;
                        }
                    });
                }
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    cancel = ui.button(tr("Cancel")).clicked();
                    commit = ui.button(tr("Apply")).clicked();
                });
            });
        if !open || cancel {
            return changes;
        }
        if commit {
            match validate_settings(&draft) {
                Ok(()) => {
                    changes.search_metadata_changed = project.metadata != draft;
                    changes.changed = changes.search_metadata_changed
                        || project.backup_settings != self.backup
                        || project.footnote_marker != self.footnote_marker;
                    project.group_views.migrate_custom_columns(&project.metadata.fields);
                    project.group_views.reconcile_custom_columns(&draft.fields);
                    update_story_categories(&mut project.items, &project.metadata.story_categories, &draft.story_categories);
                    project.metadata = draft;
                    project.backup_settings = std::mem::take(&mut self.backup);
                    project.footnote_marker = std::mem::take(&mut self.footnote_marker);
                    return changes;
                }
                Err(error) => self.error = Some(error.into()),
            }
        }
        self.draft = Some(draft);
        changes
    }
}

fn update_story_categories(items: &mut [Item], previous: &[Choice], next: &[Choice]) {
    for item in items {
        if let Some(old) = previous.iter().find(|old| old.name == item.metadata.story_category) {
            item.metadata.story_category = next.iter()
                .find(|choice| choice.id == old.id)
                .map_or_else(String::new, |choice| choice.name.clone());
        }
        update_story_categories(&mut item.children, previous, next);
    }
}

fn next_name<'a>(base: &str, names: impl Iterator<Item = &'a str>) -> String {
    let names: BTreeSet<_> = names.map(|name| name.trim().to_lowercase()).collect();
    (1..)
        .map(|index| format!("{base} {index}"))
        .find(|name| !names.contains(&name.to_lowercase()))
        .expect("finite list leaves an available name")
}

fn validate_settings(metadata: &ProjectMetadata) -> Result<(), &'static str> {
    fn unique<'a>(names: impl Iterator<Item = &'a str>) -> bool {
        let mut seen = BTreeSet::new();
        names
            .map(|name| name.trim().to_lowercase())
            .all(|name| !name.is_empty() && seen.insert(name))
    }
    if metadata.status_field_name.trim().is_empty() {
        return Err("The status field name must be nonempty.");
    }
    for choices in [&metadata.labels, &metadata.statuses, &metadata.sections, &metadata.story_categories] {
        if !unique(choices.iter().map(|choice| choice.name.as_str())) {
            return Err("Names must be nonempty and unique within each definition list.");
        }
    }
    if !unique(
        metadata
            .fields
            .iter()
            .map(|definition| definition.name.as_str()),
    ) {
        return Err("Custom field names must be nonempty and unique.");
    }
    if metadata
        .fields
        .iter()
        .any(|definition| !unique(definition.options.iter().map(|choice| choice.name.as_str())))
    {
        return Err("List options must be nonempty and unique within their field.");
    }
    Ok(())
}

fn edit_choices(ui: &mut egui::Ui, choices: &mut Vec<Choice>, noun: &str, color: bool) {
    let mut remove = None;
    for (index, choice) in choices.iter_mut().enumerate() {
        ui.push_id(choice.id, |ui| {
            ui.horizontal(|ui| {
                if color {
                    let mut rgb = choice.color.unwrap_or([130, 130, 130]);
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        choice.color = Some(rgb);
                    }
                }
                ui.text_edit_singleline(&mut choice.name);
                if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        choices.remove(index);
    }
    if ui.button(format!("Add {noun}")).clicked() {
        let name = next_name(noun, choices.iter().map(|choice| choice.name.as_str()));
        choices.push(Choice::new(name));
    }
}

pub(super) fn pick_choice(
    ui: &mut egui::Ui,
    id: impl Hash,
    selection: &mut Option<Uuid>,
    choices: &[Choice],
    empty_label: &str,
) -> bool {
    let label = choice_name(choices, *selection).unwrap_or_else(|| {
        if selection.is_some() {
            "Unavailable"
        } else {
            empty_label
        }
    });
    let mut picked = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(selection.is_none(), empty_label)
                .clicked()
            {
                *selection = None;
                picked = true;
            }
            for choice in choices {
                if ui
                    .selectable_label(*selection == Some(choice.id), &choice.name)
                    .clicked()
                {
                    *selection = Some(choice.id);
                    picked = true;
                }
            }
        });
    picked
}

pub(super) fn item_labels(
    ui: &mut egui::Ui,
    definitions: &ProjectMetadata,
    item: &mut Item,
) -> bool {
    let mut changed = false;
    let status_name = definitions.status_field_name.as_str();
    let status_label = if status_name == "Status" {
        tr("Status")
    } else {
        status_name
    };
    for (title, label, choices, chosen, legacy) in [
        (
            "Label",
            tr("Label"),
            definitions.labels.as_slice(),
            &mut item.metadata.label,
            &mut item.label,
        ),
        (
            status_name,
            status_label,
            definitions.statuses.as_slice(),
            &mut item.metadata.status,
            &mut item.status,
        ),
    ] {
        changed |= ui
            .horizontal(|ui| {
                ui.label(label);
                item_choice(ui, (title, item.id), choices, chosen, legacy)
            })
            .inner;
    }

    changed
}

pub(super) fn item_choice(
    ui: &mut egui::Ui,
    id: impl Hash,
    choices: &[Choice],
    chosen: &mut Option<Uuid>,
    legacy: &mut Option<String>,
) -> bool {
    if choices.is_empty() && chosen.is_none() {
        let mut value = legacy.clone().unwrap_or_default();
        let edited = ui
            .add(
                egui::TextEdit::singleline(&mut value)
                    .id_salt(id)
                    .desired_width(105.0),
            )
            .changed();
        if edited {
            *legacy = (!value.is_empty()).then_some(value);
        }
        return edited;
    }

    ui.horizontal(|ui| {
        let before = *chosen;
        let empty = legacy.as_deref().unwrap_or_else(|| tr("None"));
        let changed = pick_choice(ui, id, chosen, choices, empty) && *chosen != before;
        if changed {
            *legacy = None;
        }
        if legacy.is_some() && ui.small_button(tr("Clear")).clicked() {
            *legacy = None;
            *chosen = None;
            return true;
        }
        changed
    })
    .inner
}

pub(super) fn story_category_picker(
    ui: &mut egui::Ui,
    categories: &mut Vec<Choice>,
    document: Uuid,
    value: &mut String,
) -> bool {
    let before = value.clone();
    let mut saved = false;
    egui::ComboBox::from_id_salt(("story category", document))
        .selected_text(if value.is_empty() {
            tr("None")
        } else {
            value.as_str()
        })
        .truncate()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(value)
                        .desired_width(160.0)
                        .hint_text(tr("Category name")),
                );
                let name = value.trim();
                let can_save = !name.is_empty()
                    && !categories.iter().any(|category| category.name == *value);
                if ui.add_enabled(can_save, egui::Button::new(tr("Save"))).clicked() {
                    let normalized = name.to_lowercase();
                    if let Some(category) = categories.iter().find(|category| {
                        category.name.trim().to_lowercase() == normalized
                    }) {
                        value.clone_from(&category.name);
                    } else {
                        *value = name.to_owned();
                        categories.push(Choice::new(value.clone()));
                        saved = true;
                    }
                    ui.close();
                }
            });
            if ui
                .selectable_value(value, String::new(), tr("None"))
                .clicked()
            {
                ui.close();
            }
            for category in categories {
                if ui
                    .selectable_value(value, category.name.clone(), &category.name)
                    .clicked()
                {
                    ui.close();
                }
            }
        });
    saved || *value != before
}

pub(super) fn item_fields(
    ui: &mut egui::Ui,
    definitions: &mut ProjectMetadata,
    item: &mut Item,
    inherited_section: Option<Uuid>,
) -> bool {
    let mut changed = false;
    if matches!(item.kind, Kind::Folder | Kind::Text) {
        changed |= created_date(ui, item);
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Modified"));
            if let Some(timestamp) = &item.modified_at {
                ui.label(timestamp.to_string());
            }
        });
    }

    changed |= item_labels(ui, definitions, item);
    if matches!(item.kind, Kind::Text | Kind::Folder) {
        let previous = item.metadata.story_type;
        ui.horizontal(|ui| {
            ui.label(tr("Record Type"));
            egui::ComboBox::from_id_salt("story type")
                .selected_text(previous.map_or_else(|| tr("None"), |kind| tr(kind.name())))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut item.metadata.story_type, None, tr("None"));
                    for kind in StoryType::ALL {
                        ui.selectable_value(
                            &mut item.metadata.story_type,
                            Some(kind),
                            tr(kind.name()),
                        );
                    }
                });
        });
        changed |= previous != item.metadata.story_type;
        changed |= ui
            .horizontal(|ui| {
                ui.label(tr("Story Category"));
                story_category_picker(
                    ui,
                    &mut definitions.story_categories,
                    item.id,
                    &mut item.metadata.story_category,
                )
            })
            .inner;
    }
    if !definitions.sections.is_empty() || item.metadata.section.is_some() {
        let inherited = choice_name(&definitions.sections, inherited_section);
        let default_text = inherited.map_or_else(
            || tr("Use Structure").to_owned(),
            |name| tr("Use Structure ({name})").replace("{name}", name),
        );
        ui.horizontal(|ui| {
            ui.label("Section");
            let before = item.metadata.section;
            pick_choice(
                ui,
                ("section", item.id),
                &mut item.metadata.section,
                &definitions.sections,
                &default_text,
            );
            changed |= before != item.metadata.section;
        });
    }

    if !definitions.sections.is_empty() || item.metadata.child_section.is_some() {
        ui.horizontal(|ui| {
            ui.label(tr("Section Type for Children"));
            let before = item.metadata.child_section;
            pick_choice(
                ui,
                ("child section", item.id),
                &mut item.metadata.child_section,
                &definitions.sections,
                tr("Use Inherited Default"),
            );
            changed |= before != item.metadata.child_section;
        });
    }

    let section = crate::inspector_keyboard::Section::Metadata;
    let document = item.id;
    let expand = crate::inspector_keyboard::requested(ui, section, document);
    let disclosure = egui::CollapsingHeader::new(tr("Custom Metadata"))
        .default_open(true)
        .open(expand.then_some(true))
        .show(ui, |ui| custom_fields(ui, definitions, item));
    crate::inspector_keyboard::request_widget(ui, section, document, &disclosure.header_response);
    changed | disclosure.body_returned.unwrap_or_default()
}

fn custom_fields(ui: &mut egui::Ui, definitions: &ProjectMetadata, item: &mut Item) -> bool {
    let mut changed = false;
    let story_type = item.metadata.story_type;
    let mut fields = definitions.fields.iter()
        .filter(|field| field.story_type.is_none() || field.story_type == story_type)
        .peekable();
    if fields.peek().is_none() {
        ui.label(tr("No custom fields."));
    }
    for field in fields {
        let current = item.metadata.custom.get(&field.id);
        let mut updated = None;
        let id = (item.id, field.id);
        ui.push_id(id, |ui| {
            ui.label(&field.name);
            match field.kind {
                FieldKind::Text => {
                    let mut text = match current {
                        Some(FieldValue::Text(text)) => text.clone(),
                        _ => String::new(),
                    };
                    let edit = if field.text_display.wraps {
                        egui::TextEdit::multiline(&mut text).desired_rows(1)
                    } else {
                        egui::TextEdit::singleline(&mut text)
                    };
                    let align = match field.text_display.alignment {
                        CustomTextAlignment::Left => egui::Align::Min,
                        CustomTextAlignment::Center => egui::Align::Center,
                        CustomTextAlignment::Right => egui::Align::Max,
                    };
                    let color = field
                        .text_display
                        .color
                        .map(|[r, g, b]| egui::Color32::from_rgb(r, g, b));
                    let response = ui.add(edit.horizontal_align(align).text_color_opt(color));
                    crate::inspector_keyboard::request_widget(
                        ui, crate::inspector_keyboard::Section::Metadata, item.id, &response,
                    );
                    if response.changed() {
                        updated = Some((!text.is_empty()).then_some(FieldValue::Text(text)));
                    }
                }
                FieldKind::Checkbox => {
                    let mut yes = field.checked(current);
                    let response = ui.checkbox(&mut yes, "Checked");
                    crate::inspector_keyboard::request_widget(
                        ui, crate::inspector_keyboard::Section::Metadata, item.id, &response,
                    );
                    if response.changed() {
                        updated = Some(Some(FieldValue::Checkbox(yes)));
                    }
                }
                FieldKind::Date => {
                    let initial = match current {
                        Some(FieldValue::Date(date)) => date.as_str(),
                        _ => "",
                    };
                    let draft_id = ui.make_persistent_id("date draft");
                    let mut draft = ui
                        .data(|data| data.get_temp::<String>(draft_id))
                        .unwrap_or_else(|| initial.to_owned());
                    let result =
                        ui.add(egui::TextEdit::singleline(&mut draft).hint_text("YYYY-MM-DD"));
                    crate::inspector_keyboard::request_widget(
                        ui, crate::inspector_keyboard::Section::Metadata, item.id, &result,
                    );
                    if let Some(display) = field.formatted_date(initial) {
                        ui.label(display);
                    }
                    if result.changed() {
                        if draft.is_empty() || FieldDefinition::valid_date_input(&draft) {
                            updated = Some((!draft.is_empty()).then(|| {
                                let stored = if valid_date(&draft) {
                                    format!("{draft} 00:00:00.000")
                                } else {
                                    draft.clone()
                                };
                                FieldValue::Date(stored)
                            }));
                            ui.data_mut(|data| data.remove::<String>(draft_id));
                        } else {
                            ui.data_mut(|data| data.insert_temp(draft_id, draft.clone()));
                        }
                    }
                    if !draft.is_empty() && !FieldDefinition::valid_date_input(&draft) {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            "Enter a valid date or timestamp starting with YYYY-MM-DD.",
                        );
                    }
                }
                FieldKind::List => {
                    let mut value = match current {
                        Some(FieldValue::List(id)) => Some(*id),
                        _ => None,
                    };
                    let before = value;
                    if value.is_some_and(|id| choice_name(&field.options, Some(id)).is_none()) {
                        value = None;
                    }
                    if pick_choice(
                        ui,
                        id,
                        &mut value,
                        &field.options,
                        field.none_caption.as_deref().unwrap_or("None"),
                    ) && value != before
                    {
                        updated = Some(value.map(FieldValue::List));
                    }
                }
            }
        });
        if let Some(value) = updated {
            changed |= item.metadata.set(field, value);
        }
    }
    changed
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DateDraft {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    offset: Option<String>,
}

impl DateDraft {
    fn for_timestamp(timestamp: &ItemTimestamp) -> Option<Self> {
        match timestamp {
            ItemTimestamp::UnixSeconds(seconds) | ItemTimestamp::UnixTime { seconds, .. } => {
                local_date(*seconds)
            }
            ItemTimestamp::Imported(timestamp) => Self::parse(timestamp),
        }
    }

    fn parse(value: &str) -> Option<Self> {
        let parts: Vec<_> = value
            .split([' ', 'T'])
            .filter(|part| !part.is_empty())
            .collect();
        let [date, time, offset @ ..] = parts.as_slice() else {
            return None;
        };
        if !valid_date(date) || time.len() < 8 {
            return None;
        }
        let (time, attached_offset) = time.split_at_checked(8)?;
        let mut clock = time.split(':');
        let hour = clock.next()?.parse().ok()?;
        let minute = clock.next()?.parse().ok()?;
        let second = clock.next()?.parse().ok()?;
        if clock.next().is_some() || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let offset = match (attached_offset, offset) {
            ("", []) => None,
            ("", [offset]) => Some(date_offset(offset)?),
            (offset, []) => Some(date_offset(offset)?),
            _ => return None,
        };
        Some(Self {
            year: date[..4].parse().ok()?,
            month: date[5..7].parse().ok()?,
            day: date[8..].parse().ok()?,
            hour,
            minute,
            second,
            offset,
        })
    }

    fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    fn date_time(&self) -> String {
        format!(
            "{} {:02}:{:02}:{:02}",
            self.date(),
            self.hour,
            self.minute,
            self.second
        )
    }

    fn timestamp(&self) -> Option<ItemTimestamp> {
        if !valid_date(&self.date()) || self.hour > 23 || self.minute > 59 || self.second > 59 {
            return None;
        }
        if let Some(offset) = &self.offset {
            return Some(ItemTimestamp::Imported(format!(
                "{} {offset}",
                self.date_time()
            )));
        }
        local_timestamp(self)
    }
}

fn date_offset(value: &str) -> Option<String> {
    if value == "Z" {
        return Some("+0000".to_owned());
    }
    let compact = value.replace(':', "");
    let [
        sign @ (b'+' | b'-'),
        hour_tens,
        hour_ones,
        minute_tens,
        minute_ones,
    ] = compact.as_bytes()
    else {
        return None;
    };
    let digits = [hour_tens, hour_ones, minute_tens, minute_ones];
    if !digits.into_iter().all(u8::is_ascii_digit) {
        return None;
    }
    let hour = (hour_tens - b'0') * 10 + (hour_ones - b'0');
    let minute = (minute_tens - b'0') * 10 + (minute_ones - b'0');
    (hour < 24 && minute < 60).then(|| format!("{}{hour:02}{minute:02}", char::from(*sign)))
}

#[cfg(target_os = "macos")]
fn local_date_formatter() -> objc2::rc::Retained<objc2_foundation::NSDateFormatter> {
    use objc2_foundation::{NSDateFormatter, NSLocale, ns_string};

    let formatter = NSDateFormatter::new();
    formatter.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(ns_string!(
        "en_US_POSIX"
    ))));
    formatter.setDateFormat(Some(ns_string!("yyyy-MM-dd HH:mm:ss")));
    formatter.setLenient(false);
    formatter
}

#[cfg(target_os = "macos")]
fn local_date(seconds: u64) -> Option<DateDraft> {
    use objc2_foundation::NSDate;

    objc2::rc::autoreleasepool(|_| {
        let date = NSDate::dateWithTimeIntervalSince1970(i64::try_from(seconds).ok()? as f64);
        DateDraft::parse(&local_date_formatter().stringFromDate(&date).to_string())
    })
}

#[cfg(target_os = "macos")]
fn local_timestamp(draft: &DateDraft) -> Option<ItemTimestamp> {
    use objc2_foundation::{NSString, ns_string};

    objc2::rc::autoreleasepool(|_| {
        let formatter = local_date_formatter();
        let input = draft.date_time();
        let date = formatter.dateFromString(&NSString::from_str(&input))?;
        if formatter.stringFromDate(&date).to_string() != input {
            return None;
        }
        let seconds = date.timeIntervalSince1970();
        if seconds >= 0.0 {
            Some(ItemTimestamp::UnixSeconds(seconds as u64))
        } else {
            formatter.setDateFormat(Some(ns_string!("yyyy-MM-dd HH:mm:ss Z")));
            Some(ItemTimestamp::Imported(
                formatter.stringFromDate(&date).to_string(),
            ))
        }
    })
}

// Gregorian day index, with 0001-01-01 (Monday) as day zero.
fn calendar_day(year: i32, month: u32, day: u32) -> i64 {
    let previous_year = i64::from(year - 1);
    let year_days =
        365 * previous_year + previous_year / 4 - previous_year / 100 + previous_year / 400;
    let month_days = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let leap_day = month > 2 && year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    year_days + month_days[(month - 1) as usize] + i64::from(leap_day) + i64::from(day - 1)
}

#[cfg(not(target_os = "macos"))]
fn local_date(seconds: u64) -> Option<DateDraft> {
    let day_index = calendar_day(1970, 1, 1) + i64::try_from(seconds / 86_400).ok()?;
    let year = (1970..=9999).find(|year| calendar_day(year + 1, 1, 1) > day_index)?;
    let month = (1..=12).rfind(|month| calendar_day(year, *month, 1) <= day_index)?;
    Some(DateDraft {
        year,
        month,
        day: (day_index - calendar_day(year, month, 1)) as u32 + 1,
        hour: (seconds / 3600 % 24) as u32,
        minute: (seconds / 60 % 60) as u32,
        second: (seconds % 60) as u32,
        offset: None,
    })
}

#[cfg(not(target_os = "macos"))]
fn local_timestamp(draft: &DateDraft) -> Option<ItemTimestamp> {
    let days = calendar_day(draft.year, draft.month, draft.day) - calendar_day(1970, 1, 1);
    let seconds = days * 86_400 + i64::from(draft.hour * 3600 + draft.minute * 60 + draft.second);
    Some(match u64::try_from(seconds) {
        Ok(seconds) => ItemTimestamp::UnixSeconds(seconds),
        Err(_) => ItemTimestamp::Imported(format!("{} +0000", draft.date_time())),
    })
}

#[derive(Clone)]
struct CreatedDatePicker {
    draft: DateDraft,
    original: Option<DateDraft>,
    invalid: bool,
}

fn created_date(ui: &mut egui::Ui, item: &mut Item) -> bool {
    let id = ui.make_persistent_id(("created date picker", item.id));
    let mut picker = ui.data(|data| data.get_temp::<CreatedDatePicker>(id));
    ui.horizontal_wrapped(|ui| {
        let label = |value| egui::Label::new(value).sense(egui::Sense::click());
        let mut row = ui.add(label(tr("Created").to_owned()));
        if let Some(timestamp) = &item.created_at {
            row = row.union(ui.add(label(timestamp.to_string())));
        }
        row.context_menu(|ui| {
            if ui.button("Change Date").clicked() {
                let original = item.created_at.as_ref().and_then(DateDraft::for_timestamp);
                let draft = original.clone().or_else(|| {
                    let seconds = std::time::UNIX_EPOCH.elapsed().ok()?.as_secs();
                    local_date(seconds)
                });
                if let Some(draft) = draft {
                    picker = Some(CreatedDatePicker {
                        draft,
                        original,
                        invalid: false,
                    });
                }
                ui.close();
            }
        });
    });

    let Some(mut picker) = picker else {
        return false;
    };
    let mut apply = false;
    let modal = egui::Modal::new(id.with("modal")).show(ui.ctx(), |ui| {
        ui.heading("Change Created Date");
        date_controls(ui, &mut picker.draft);
        if picker.invalid {
            ui.colored_label(ui.visuals().error_fg_color, "Choose a valid date and time.");
        }
        ui.horizontal(|ui| {
            if ui.button(tr("Cancel")).clicked() {
                ui.close();
            }
            apply = ui.button(tr("Apply")).clicked();
        });
    });
    if modal.should_close() || (apply && picker.original.as_ref() == Some(&picker.draft)) {
        ui.data_mut(|data| data.remove::<CreatedDatePicker>(id));
        return false;
    }
    if apply {
        if let Some(timestamp) = picker.draft.timestamp() {
            ui.data_mut(|data| data.remove::<CreatedDatePicker>(id));
            item.created_at = Some(timestamp);
            return true;
        }
        picker.invalid = true;
    }
    ui.data_mut(|data| data.insert_temp(id, picker));
    false
}

fn date_controls(ui: &mut egui::Ui, date: &mut DateDraft) {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("month")
            .selected_text(MONTHS[(date.month - 1) as usize])
            .show_ui(ui, |ui| {
                for (index, name) in MONTHS.into_iter().enumerate() {
                    ui.selectable_value(&mut date.month, index as u32 + 1, name);
                }
            });
        ui.add(egui::DragValue::new(&mut date.year).range(1..=9999));
    });

    let month_start = calendar_day(date.year, date.month, 1);
    let (next_year, next_month) = if date.month == 12 {
        (date.year + 1, 1)
    } else {
        (date.year, date.month + 1)
    };
    let days = (calendar_day(next_year, next_month, 1) - month_start) as u32;
    date.day = date.day.min(days);
    let offset = (month_start % 7) as u32;
    egui::Grid::new("calendar")
        .min_col_width(28.0)
        .show(ui, |ui| {
            for name in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
                ui.label(name);
            }
            ui.end_row();
            for slot in 0_u32..42 {
                let day = (slot + 1).checked_sub(offset);
                match day.filter(|day| (1..=days).contains(day)) {
                    Some(day) => {
                        ui.selectable_value(&mut date.day, day, day.to_string());
                    }
                    None => {
                        ui.label("");
                    }
                }
                if slot % 7 == 6 {
                    ui.end_row();
                }
            }
        });
    ui.horizontal(|ui| {
        ui.label("Time");
        for (value, maximum) in [
            (&mut date.hour, 23),
            (&mut date.minute, 59),
            (&mut date.second, 59),
        ] {
            ui.add(
                egui::DragValue::new(value)
                    .range(0..=maximum)
                    .min_decimals(0)
                    .custom_formatter(|value, _| format!("{value:02.0}")),
            );
        }
        ui.label(
            date.offset
                .as_deref()
                .unwrap_or(if cfg!(target_os = "macos") {
                    "Local"
                } else {
                    "UTC"
                }),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn created_date_rejects_invalid_days_and_preserves_imported_offset() {
        let timestamp = ItemTimestamp::Imported("2024-02-29 10:11:12 -0700".into());
        let mut draft = DateDraft::for_timestamp(&timestamp).unwrap();
        assert_eq!(draft.timestamp(), Some(timestamp));
        draft.year = 2023;
        assert_eq!(draft.timestamp(), None);
        draft.day = 28;
        assert_eq!(
            draft.timestamp(),
            Some(ItemTimestamp::Imported("2023-02-28 10:11:12 -0700".into()))
        );
    }

    #[test]
    fn created_date_picker_opens_from_timestamp_and_commits_only_on_apply() {
        fn text_center(shapes: &[egui::epaint::ClippedShape], target: &str) -> egui::Pos2 {
            fn find(shape: &egui::Shape, target: &str) -> Option<egui::Pos2> {
                match shape {
                    egui::Shape::Text(text) if text.galley.job.text == target => {
                        Some(text.visual_bounding_rect().center())
                    }
                    egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, target)),
                    _ => None,
                }
            }
            shapes
                .iter()
                .find_map(|shape| find(&shape.shape, target))
                .unwrap_or_else(|| panic!("missing label {target:?}"))
        }
        let ctx = egui::Context::default();
        let original = "2024-02-29 10:11:12 -0700";
        let mut item = Item::new("Scene", Kind::Text);
        item.created_at = Some(ItemTimestamp::Imported(original.into()));
        let frame = |item: &mut Item, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    created_date(ui, item);
                },
            )
        };
        let click = |item: &mut Item, label, button| {
            let shapes = frame(item, vec![]).shapes;
            let pos = text_center(&shapes, label);
            for pressed in [true, false] {
                frame(
                    item,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };

        for (label, expected) in [("Cancel", original), ("Apply", "2024-02-20 10:11:12 -0700")] {
            click(&mut item, original, egui::PointerButton::Secondary);
            click(&mut item, "Change Date", egui::PointerButton::Primary);
            click(&mut item, "20", egui::PointerButton::Primary);
            click(&mut item, label, egui::PointerButton::Primary);
            assert_eq!(
                item.created_at,
                Some(ItemTimestamp::Imported(expected.into()))
            );
        }
    }
}
