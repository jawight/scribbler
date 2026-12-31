use crate::ui_language::tr;
use eframe::egui;
use scribbler::{
    compile::{
        ColumnStart, CompileFormat, CompilePreset, CompileSettings, CustomFormat, CustomFormatKey,
        CustomFormatScope, CustomSectionLayout, HeadingCase, LayoutFormattingSample,
        LegacyCompileArchive, SectionLayout, SectionSeparator, SectionSeparatorSet,
        SectionSeparators, TextColumns,
    },
    print::{PageLayout, PageMargins, Paper},
    rich_text::{FontFormat, ParagraphAlignment, TextColor},
};
use std::path::Path;

#[derive(Default)]
pub(super) struct FormatEditor {
    draft: Option<FormatDraft>,
    legacy_name: String,
    error: Option<String>,
}

struct FormatDraft {
    previous: Option<CustomFormatKey>,
    scope: CustomFormatScope,
    context: CompileFormat,
    format: CustomFormat,
}

impl FormatEditor {
    pub(super) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut CompileSettings,
        shared_path: Option<&Path>,
        legacy_archive: Option<&LegacyCompileArchive>,
    ) -> bool {
        let mut changed = false;
        let output = settings.format;
        let active = settings.custom_format();
        let preset = settings.preset();
        let mut next_preset = None;
        let mut next_custom = None;
        egui::ComboBox::from_label("Preset")
            .selected_text(
                settings
                    .active_custom_name()
                    .unwrap_or_else(|| tr(output.preset_name(preset))),
            )
            .show_ui(ui, |ui| {
                let default = if output == CompileFormat::Fountain {
                    CompilePreset::ScriptOrScreenplay
                } else {
                    CompilePreset::Default
                };
                if ui
                    .selectable_label(
                        active.is_none() && preset == default,
                        tr(output.preset_name(default)),
                    )
                    .clicked()
                {
                    next_preset = Some(default);
                }
                for scope in [CustomFormatScope::Project, CustomFormatScope::Shared] {
                    let mut formats = settings
                        .custom_formats(scope)
                        .filter(|format| format.supports_output(output))
                        .peekable();
                    if formats.peek().is_some() {
                        ui.separator();
                        ui.label(tr(scope.name()));
                    }
                    for format in formats {
                        let key = CustomFormatKey {
                            scope,
                            id: format.id,
                        };
                        if ui
                            .selectable_label(active == Some(key), &format.name)
                            .clicked()
                        {
                            next_custom = Some(key);
                        }
                    }
                }
                if output.presets().len() > 1 {
                    ui.separator();
                    ui.label(tr("Built-in Formats"));
                }
                for &option in output.presets().iter().skip(1) {
                    if ui
                        .selectable_label(
                            active.is_none() && option == preset,
                            tr(output.preset_name(option)),
                        )
                        .clicked()
                    {
                        next_preset = Some(option);
                    }
                }
                if active.is_none() && !output.presets().contains(&preset) {
                    ui.selectable_label(true, tr(preset.name()))
                        .on_hover_text(tr("Saved legacy preset"));
                }
            });
        if let Some(preset) = next_preset {
            settings.set_preset(preset);
        }
        if let Some(key) = next_custom {
            settings.select_custom_format(key);
        }

        let active = settings.custom_format();
        let source = active
            .and_then(|key| {
                settings
                    .custom_formats(key.scope)
                    .find(|format| format.id == key.id)
            })
            .cloned();
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("New Format")).clicked() {
                self.draft = Some(FormatDraft {
                    previous: None,
                    scope: CustomFormatScope::Project,
                    context: output,
                    format: CustomFormat::new(
                        String::new(),
                        CompilePreset::Default,
                        &CompileSettings::default(),
                    ),
                });
            }
            if ui.button(tr("Duplicate & Edit")).clicked() {
                let retain_identity = ui.input(|input| input.modifiers.alt);
                let format = source.as_ref().map_or_else(
                    || {
                        CustomFormat::from_preset(
                            format!("{} Copy", output.preset_name(settings.preset())),
                            settings.preset(),
                            settings,
                        )
                    },
                    |format| format.duplicate(retain_identity),
                );
                self.draft = Some(FormatDraft {
                    previous: None,
                    scope: if retain_identity
                        && active.is_some_and(|key| key.scope == CustomFormatScope::Project)
                    {
                        CustomFormatScope::Shared
                    } else {
                        CustomFormatScope::Project
                    },
                    context: output,
                    format,
                });
            }
            if let (Some(key), Some(format)) = (active, source.as_ref()) {
                if ui.button(tr("Edit Format")).clicked() {
                    self.draft = Some(FormatDraft {
                        previous: Some(key),
                        scope: key.scope,
                        context: output,
                        format: format.clone(),
                    });
                }
                if ui.button(tr("Delete Format")).clicked() {
                    let mut updated = settings.clone();
                    updated.delete_custom_format(key);
                    changed |= self.commit(
                        settings,
                        updated,
                        key.scope == CustomFormatScope::Shared,
                        shared_path,
                    );
                }
                if settings.has_identity_conflict(key) {
                    ui.label(tr("Project Formats and My Formats share this identity."));
                    if ui.button(tr("Repair Identity")).clicked() {
                        let mut updated = settings.clone();
                        updated.repair_custom_identity(key);
                        changed |= self.commit(
                            settings,
                            updated,
                            key.scope == CustomFormatScope::Shared,
                            shared_path,
                        );
                    }
                }
            }
            if ui.button(tr("Export Format…")).clicked() {
                let format = source.unwrap_or_else(|| {
                    CustomFormat::from_preset(
                        output.preset_name(settings.preset()).into(),
                        settings.preset(),
                        settings,
                    )
                });
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(tr("Compile format"), &["scribbler-format"])
                    .set_file_name(format!("{}.scribbler-format", format.name))
                    .save_file()
                {
                    self.error = format.write(&path).err().map(|error| error.to_string());
                }
            }
            ui.menu_button("Import Scrivener 2 Preset", |ui| {
                if let Some(archive) = legacy_archive
                    && ui.button(tr("Last Settings Used")).clicked()
                {
                    self.open_legacy_draft(output, archive.draft());
                    ui.close();
                }
                if ui.button(tr("Import Other…")).clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(tr("Scrivener 2 preset"), &["plist"])
                        .pick_file()
                    {
                        self.open_legacy_draft(output, CustomFormat::read_legacy_preset(&path));
                    }
                    ui.close();
                }
            });
            ui.menu_button(tr("Import Formats…"), |ui| {
                for scope in [CustomFormatScope::Project, CustomFormatScope::Shared] {
                    if ui.button(tr(scope.name())).clicked() {
                        if let Some(paths) = rfd::FileDialog::new()
                            .add_filter(tr("Compile format"), &["scribbler-format"])
                            .pick_files()
                        {
                            let mut updated = settings.clone();
                            let mut failures = Vec::new();
                            let mut imported = false;
                            for path in paths {
                                match CustomFormat::read(&path).and_then(|format| {
                                    updated.store_custom_format(None, scope, format)
                                }) {
                                    Ok(_) => imported = true,
                                    Err(error) => {
                                        failures.push(format!("{}: {error}", path.display()))
                                    }
                                }
                            }
                            if imported {
                                changed |= self.commit(
                                    settings,
                                    updated,
                                    scope == CustomFormatScope::Shared,
                                    shared_path,
                                );
                            }
                            if !failures.is_empty() {
                                if let Some(error) = self.error.take() {
                                    failures.push(error);
                                }
                                self.error = Some(failures.join(
                                    "
",
                                ));
                            }
                        }
                        ui.close();
                    }
                }
            });
        });

        if let Some(mut draft) = self.draft.take() {
            let mut open = true;
            let mut cancel = false;
            let mut save = false;
            egui::Window::new(tr("Compile Format Designer"))
                .open(&mut open)
                .collapsible(false)
                .vscroll(true)
                .show(ui.ctx(), |ui| {
                    ui.label("Format name");
                    ui.text_edit_singleline(&mut draft.format.name);
                    egui::ComboBox::from_label("Save to")
                        .selected_text(draft.scope.name())
                        .show_ui(ui, |ui| {
                            for scope in [CustomFormatScope::Project, CustomFormatScope::Shared] {
                                ui.selectable_value(&mut draft.scope, scope, scope.name());
                            }
                        });
                    ui.collapsing("Supported outputs", |ui| {
                        for output in CompileFormat::ALL {
                            let mut supported = draft.format.outputs.contains(&output);
                            if ui
                                .add_enabled(
                                    !supported || draft.format.outputs.len() > 1,
                                    egui::Checkbox::new(&mut supported, output.name()),
                                )
                                .changed()
                            {
                                draft.format.set_output_supported(output, supported);
                            }
                        }
                    });
                    if !draft.format.outputs.contains(&draft.context)
                        && let Some(output) = draft.format.outputs.first()
                    {
                        draft.context = *output;
                    }
                    egui::ComboBox::from_label("Design for")
                        .selected_text(draft.context.name())
                        .show_ui(ui, |ui| {
                            for &output in &draft.format.outputs {
                                ui.selectable_value(&mut draft.context, output, output.name());
                            }
                        });
                    let design = &mut draft.format.design;
                    if let Some(options) = &mut draft.format.legacy_options {
                        legacy_flag(
                            ui,
                            "Notes order",
                            &mut options.notes_after_text,
                            "Before body text",
                            "After body text",
                        );
                        legacy_flag(
                            ui,
                            "Section subtitles",
                            &mut options.suppress_section_subtitles,
                            "Include",
                            "Omit",
                        );
                        if !options.unsupported.is_empty() {
                            ui.collapsing("Unsupported legacy settings", |ui| {
                                ui.label(
                                    "Review section layouts and output options before compiling.",
                                );
                                for setting in &options.unsupported {
                                    ui.label(setting);
                                }
                            });
                        }
                    } else {
                        ui.checkbox(&mut design.notes_after_text, "Put notes after body text");
                        ui.checkbox(
                            &mut design.suppress_section_subtitles,
                            "Omit section subtitles",
                        );
                    }
                    edit_section_layouts(
                        ui,
                        &mut draft.format.section_layouts,
                        draft.format.legacy_options.is_some(),
                        draft.context.supports_section_separators(),
                    );
                    if draft.context.supports_section_separators() {
                        let mut context = design.clone();
                        context.format = draft.context;
                        section_separators(ui, &context, &mut design.section_separators);
                    }
                    compile_table_options(ui, draft.context, &mut design.table_options);
                    if draft.context.supports_text_columns() {
                        compile_text_columns(ui, &mut design.text_columns);
                    }
                    if draft.context.has_paper_dimensions() {
                        compile_page_options(ui, design);
                    }
                    if draft.context == CompileFormat::PlainText {
                        ui.checkbox(&mut design.plain_text_notes.inline, "Inline footnotes");
                        ui.checkbox(&mut design.plain_text_notes.separator, "Separate endnotes");
                    }
                    if draft.context == CompileFormat::Rtfd {
                        ui.collapsing("Endnotes", |ui| {
                            rtfd_endnotes(ui, &mut design.rtfd_endnotes)
                        });
                    }
                    if draft.context == CompileFormat::PandocEpub {
                        pandoc_epub_design(ui, &mut design.pandoc_epub_design);
                    }
                    ui.horizontal(|ui| {
                        cancel = ui.button("Cancel").clicked();
                        save = ui.button("Save Format").clicked();
                    });
                });
            if save {
                let mut updated = settings.clone();
                match updated.store_custom_format(draft.previous, draft.scope, draft.format.clone())
                {
                    Ok(key) => {
                        if draft.format.legacy_options.is_none() {
                            updated.normalize_custom_selection();
                            updated.select_custom_format(key);
                        } else if draft.previous.is_some() {
                            updated.normalize_custom_selection();
                        }
                        let shared = draft.scope == CustomFormatScope::Shared
                            || draft
                                .previous
                                .is_some_and(|key| key.scope == CustomFormatScope::Shared);
                        if self.commit(settings, updated, shared, shared_path) {
                            changed = true;
                            open = false;
                        }
                    }
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
            if open && !cancel {
                self.draft = Some(draft);
            }
        }

        if settings.saved_format_names().next().is_some() {
            ui.collapsing("Saved Formats", |ui| {
                let mut picked = None;
                egui::ComboBox::from_label("Choose a saved format")
                    .selected_text(&self.legacy_name)
                    .show_ui(ui, |ui| {
                        for name in settings.saved_format_names() {
                            if ui
                                .selectable_label(self.legacy_name == name, name)
                                .clicked()
                            {
                                picked = Some(name.to_owned());
                            }
                        }
                    });
                if let Some(name) = picked {
                    settings.apply_saved_format(&name);
                    self.legacy_name = name;
                }
                if !self.legacy_name.is_empty() && ui.button("Update Selected Format").clicked() {
                    settings.update_saved_format(&self.legacy_name);
                }
            });
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        changed
    }

    fn open_legacy_draft(&mut self, context: CompileFormat, result: std::io::Result<CustomFormat>) {
        match result {
            Ok(format) => {
                self.draft = Some(FormatDraft {
                    previous: None,
                    scope: CustomFormatScope::Project,
                    context,
                    format,
                });
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn commit(
        &mut self,
        settings: &mut CompileSettings,
        updated: CompileSettings,
        shared: bool,
        shared_path: Option<&Path>,
    ) -> bool {
        self.error = if shared {
            shared_path
                .ok_or_else(|| "My Formats storage is unavailable.".to_owned())
                .and_then(|path| {
                    updated
                        .write_shared_formats(path)
                        .map_err(|error| error.to_string())
                })
                .err()
        } else {
            None
        };
        if self.error.is_some() {
            return false;
        }
        *settings = updated;
        true
    }
}

pub(super) fn pandoc_epub_design(
    ui: &mut egui::Ui,
    design: &mut scribbler::compile::PandocEpubDesign,
) {
    use scribbler::compile::PandocEpubVersion;
    ui.horizontal(|ui| {
        ui.label("EPUB version");
        ui.selectable_value(&mut design.version, PandocEpubVersion::Epub2, "EPUB 2");
        ui.selectable_value(&mut design.version, PandocEpubVersion::Epub3, "EPUB 3");
    });
    ui.collapsing("Custom stylesheet", |ui| {
        ui.add(egui::TextEdit::multiline(&mut design.css).code_editor());
    });
}

fn heading_case(ui: &mut egui::Ui, label: &str, choice: &mut HeadingCase) {
    egui::ComboBox::from_label(label)
        .selected_text(choice.name())
        .show_ui(ui, |ui| {
            for option in HeadingCase::ALL {
                ui.selectable_value(choice, option, option.name());
            }
        });
}

fn edit_opening_words(ui: &mut egui::Ui, layout: &mut CustomSectionLayout) {
    let rejected = std::cell::Cell::new(None);
    ui.horizontal(|ui| {
        ui.label("Opening words");
        let response = ui.add(
            egui::DragValue::new(&mut layout.opening_word_count)
                .range(0..=CustomSectionLayout::MAX_OPENING_WORD_COUNT)
                .speed(1)
                .update_while_editing(false)
                .custom_parser(|value| {
                    let count = CustomSectionLayout::parse_opening_word_count(value);
                    rejected.set(Some(count.is_none()));
                    count.map(f64::from)
                }),
        );
        let feedback = response.id.with("invalid opening word count");
        let invalid = ui.data_mut(|data| {
            if let Some(rejected) = rejected.get() {
                data.insert_temp(feedback, rejected);
            } else if response.changed() || response.gained_focus() {
                data.remove::<bool>(feedback);
            }
            data.get_temp::<bool>(feedback).unwrap_or(false)
        });
        if invalid {
            ui.label("Enter a whole number from 0 to 10.");
        }
    });
    ui.checkbox(&mut layout.opening_words_small_caps, "Small Caps");
    ui.checkbox(
        &mut layout.opening_words_without_break,
        "Apply opening-word formatting without a break",
    );
}

fn edit_section_layouts(
    ui: &mut egui::Ui,
    layouts: &mut Vec<CustomSectionLayout>,
    imported: bool,
    supports_separators: bool,
) {
    ui.collapsing(tr("Section Layouts"), |ui| {
        if imported && layouts.is_empty() {
            ui.label("No section layouts were imported.");
        }
        for layout in layouts.iter_mut() {
            egui::CollapsingHeader::new(&layout.name)
                .id_salt(layout.id)
                .show(ui, |ui| {
                    super::compile_text_field(ui, "Layout name", "", &mut layout.name);
                    ui.checkbox(&mut layout.include_title, "Title");
                    heading_case(ui, "Title case", &mut layout.title_case);
                    ui.checkbox(&mut layout.run_in_heading, "Run-in Heading");
                    ui.checkbox(&mut layout.include_metadata, "Metadata");
                    ui.checkbox(&mut layout.include_synopsis, "Synopsis");
                    ui.checkbox(&mut layout.include_notes, "Notes");
                    ui.checkbox(&mut layout.include_text, "Body text");
                    edit_opening_words(ui, layout);
                    ui.checkbox(
                        &mut layout.override_text_and_notes,
                        "Override text and notes formatting",
                    );
                    sample_editor(ui, "Main Text formatting", &mut layout.main_text_sample);
                    sample_editor(ui, "Notes formatting", &mut layout.notes_sample);
                    super::compile_text_field(ui, "Title prefix", "", &mut layout.title_prefix);
                    heading_case(ui, "Title prefix case", &mut layout.title_prefix_case);
                    super::compile_text_field(ui, "Title suffix", "", &mut layout.title_suffix);
                    heading_case(ui, "Title suffix case", &mut layout.title_suffix_case);
                    if supports_separators {
                        let mut inherit = layout.separators.is_none();
                        if ui.checkbox(&mut inherit, "Use format separators").changed() {
                            layout.separators = (!inherit).then(SectionSeparatorSet::default);
                        }
                        if let Some(rules) = &mut layout.separators {
                            separator_set(ui, rules);
                        }
                    }
                });
        }
        if ui.button("Add Section Layout").clicked() {
            layouts.push(CustomSectionLayout::new("New Section Layout".to_owned()));
        }
    });
}

fn sample_editor(ui: &mut egui::Ui, label: &str, sample: &mut LayoutFormattingSample) {
    ui.collapsing(label, |ui| {
        let mut family = sample.font.as_ref().map(|font| font.family.clone());
        if font_family_picker(ui, &mut family, "Default font") {
            let half_points = sample.font.as_ref().map_or(24, |font| font.half_points);
            sample.font = family.map(|family| FontFormat {
                family,
                half_points,
            });
        }
        if let Some(font) = &mut sample.font {
            let mut points = f32::from(font.half_points) / 2.0;
            ui.horizontal(|ui| {
                ui.label("Font size");
                if ui
                    .add(
                        egui::DragValue::new(&mut points)
                            .range(0.5..=32_767.5)
                            .speed(0.5)
                            .suffix(" pt"),
                    )
                    .changed()
                {
                    font.half_points = (points * 2.0).round() as u16;
                }
            });
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut sample.bold, "Bold");
            ui.checkbox(&mut sample.italic, "Italic");
        });
        ui.horizontal(|ui| {
            ui.label("Text color");
            let color = sample.foreground.unwrap_or_else(|| {
                let [red, green, blue, _] = ui.visuals().text_color().to_array();
                TextColor::rgb(red, green, blue)
            });
            let mut rgba = [color.red, color.green, color.blue, color.alpha];
            if ui.color_edit_button_srgba_unmultiplied(&mut rgba).changed() {
                let [red, green, blue, alpha] = rgba;
                sample.foreground = Some(TextColor {
                    red,
                    green,
                    blue,
                    alpha,
                });
            }
            if ui
                .add_enabled(
                    sample.foreground.is_some(),
                    egui::Button::new("Use default"),
                )
                .clicked()
            {
                sample.foreground = None;
            }
        });
        let alignment_label = |alignment| match alignment {
            ParagraphAlignment::Left => "Left",
            ParagraphAlignment::Center => "Center",
            ParagraphAlignment::Right => "Right",
            ParagraphAlignment::Justified => "Justified",
        };
        let paragraph = &mut sample.paragraph;
        egui::ComboBox::from_label("Alignment")
            .selected_text(alignment_label(paragraph.alignment))
            .show_ui(ui, |ui| {
                for alignment in [
                    ParagraphAlignment::Left,
                    ParagraphAlignment::Center,
                    ParagraphAlignment::Right,
                    ParagraphAlignment::Justified,
                ] {
                    ui.selectable_value(
                        &mut paragraph.alignment,
                        alignment,
                        alignment_label(alignment),
                    );
                }
            });
        for (label, twips) in [
            ("Left indent", &mut paragraph.left_inset_twips),
            ("First-line offset", &mut paragraph.first_line_offset_twips),
            ("Space before", &mut paragraph.space_before_twips),
            ("Space after", &mut paragraph.space_after_twips),
        ] {
            ui.horizontal(|ui| {
                ui.label(label);
                let mut points = f64::from(*twips) / 20.0;
                if ui
                    .add(egui::DragValue::new(&mut points).speed(0.5).suffix(" pt"))
                    .changed()
                {
                    *twips = (points * 20.0).round() as i32;
                }
            });
        }
    });
}

pub(super) fn font_family_picker(
    ui: &mut egui::Ui,
    family: &mut Option<String>,
    default: &str,
) -> bool {
    let mut changed = false;
    egui::ComboBox::from_label("Font family")
        .selected_text(family.as_deref().unwrap_or(default))
        .show_ui(ui, |ui| {
            changed |= ui.selectable_value(family, None, default).changed();
            for installed in font_families() {
                if ui
                    .selectable_label(family.as_ref() == Some(installed), installed)
                    .clicked()
                {
                    *family = Some(installed.clone());
                    changed = true;
                }
            }
        });
    changed
}

fn font_families() -> &'static [String] {
    static FAMILIES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    FAMILIES.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            use objc2::{
                class, msg_send,
                rc::{Retained, autoreleasepool},
                runtime::AnyObject,
            };
            use objc2_foundation::{NSArray, NSString};
            autoreleasepool(|_| unsafe {
                let manager: Retained<AnyObject> =
                    msg_send![class!(NSFontManager), sharedFontManager];
                let families: Retained<NSArray<NSString>> =
                    msg_send![&*manager, availableFontFamilies];
                families
                    .to_vec()
                    .iter()
                    .map(|name| name.to_string())
                    .collect()
            })
        }
        #[cfg(not(target_os = "macos"))]
        ["Arial", "Courier New", "Times New Roman"]
            .map(str::to_owned)
            .into()
    })
}

fn section_separators(
    ui: &mut egui::Ui,
    context: &CompileSettings,
    design: &mut Option<SectionSeparators>,
) {
    ui.collapsing("Section Separators", |ui| {
        let mut enabled = design.is_some();
        if ui
            .checkbox(&mut enabled, "Use section separators")
            .changed()
        {
            *design = enabled.then(SectionSeparators::default);
        }
        let Some(separators) = design else {
            return;
        };
        ui.collapsing("Folders", |ui| separator_set(ui, &mut separators.folder));
        ui.collapsing("Text", |ui| separator_set(ui, &mut separators.text));
        ui.collapsing(tr("Section Layouts"), |ui| {
            let mut layouts = super::section_layout_choices(context, None)
                .into_iter()
                .flatten()
                .chain(separators.layouts.keys().copied())
                .collect::<Vec<SectionLayout>>();
            layouts.sort_unstable();
            layouts.dedup();
            for layout in layouts {
                let label = super::section_layout_name(Some(layout));
                ui.collapsing(label, |ui| {
                    let mut inherit = !separators.layouts.contains_key(&layout);
                    if ui.checkbox(&mut inherit, "Use format defaults").changed() {
                        if inherit {
                            separators.layouts.remove(&layout);
                        } else {
                            separators
                                .layouts
                                .insert(layout, SectionSeparatorSet::default());
                        }
                    }
                    if let Some(rules) = separators.layouts.get_mut(&layout) {
                        separator_set(ui, rules);
                    }
                });
            }
        });
    });
}

fn separator_set(ui: &mut egui::Ui, rules: &mut SectionSeparatorSet) {
    separator_type(ui, "Before", &mut rules.before);
    separator_type(ui, "Between", &mut rules.between);
    ui.checkbox(&mut rules.after_enabled, "Override separator after section");
    separator_type(ui, "After", &mut rules.after);
}

fn separator_type(ui: &mut egui::Ui, label: &str, separator: &mut SectionSeparator) {
    use SectionSeparator::{Custom, Double, PageBreak, Single};
    let mut choice = match separator {
        Single => 0,
        Double => 1,
        PageBreak => 2,
        Custom(_) => 3,
    };
    let initial = choice;
    let choices = ["Single", "Double", "Page Break", "Custom"];
    egui::ComboBox::from_label(label)
        .selected_text(choices[choice])
        .show_ui(ui, |ui| {
            for (index, name) in choices.into_iter().enumerate() {
                ui.selectable_value(&mut choice, index, name);
            }
        });
    if choice != initial {
        *separator = match choice {
            0 => Single,
            1 => Double,
            2 => PageBreak,
            _ => Custom(String::new()),
        };
    }
    if let Custom(text) = separator {
        ui.text_edit_singleline(text);
    }
}

fn legacy_flag(ui: &mut egui::Ui, label: &str, value: &mut Option<bool>, no: &str, yes: &str) {
    let current = match value {
        None => "Use project setting",
        Some(false) => no,
        Some(true) => yes,
    };
    egui::ComboBox::from_label(label)
        .selected_text(current)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "Use project setting");
            ui.selectable_value(value, Some(false), no);
            ui.selectable_value(value, Some(true), yes);
        });
}

#[derive(Clone, Copy, PartialEq)]
enum MarginUnits {
    Points,
    Inches,
    Centimeters,
}

impl MarginUnits {
    fn points_per_unit(self) -> f64 {
        match self {
            Self::Points => 1.0,
            Self::Inches => 72.0,
            Self::Centimeters => 72.0 / 2.54,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Points => "Points",
            Self::Inches => "Inches",
            Self::Centimeters => "Centimeters",
        }
    }
}

fn margin_options(ui: &mut egui::Ui, layout: &mut PageLayout, mut margins: PageMargins) {
    let id = ui.make_persistent_id("margin units");
    let mut units = ui
        .data(|data| data.get_temp::<MarginUnits>(id))
        .unwrap_or(MarginUnits::Points);
    egui::ComboBox::from_id_salt(id)
        .selected_text(units.label())
        .show_ui(ui, |ui| {
            for unit in [
                MarginUnits::Points,
                MarginUnits::Inches,
                MarginUnits::Centimeters,
            ] {
                ui.selectable_value(&mut units, unit, unit.label());
            }
        });
    ui.data_mut(|data| data.insert_temp(id, units));

    let previous = margins;
    let (width, height) = layout.dimensions();
    let mut edge = |label, points: &mut u16, opposite: u16, extent: f64| {
        let scale = units.points_per_unit();
        let maximum = (extent - PageLayout::MIN_TEXT_EXTENT - f64::from(opposite))
            .floor()
            .max(0.0);
        let mut value = f64::from(*points) / scale;
        ui.horizontal(|ui| {
            ui.label(label);
            let response = ui.add(
                egui::DragValue::new(&mut value)
                    .range(0.0..=maximum / scale)
                    .clamp_existing_to_range(false)
                    .update_while_editing(false)
                    .fixed_decimals(if units == MarginUnits::Points { 0 } else { 3 })
                    .speed(1.0 / scale),
            );
            if response.changed() && value.is_finite() {
                *points = (value * scale).round() as u16;
            }
        });
    };
    edge("Top", &mut margins.top, margins.bottom, height);
    edge("Right", &mut margins.right, margins.left, width);
    edge("Bottom", &mut margins.bottom, margins.top, height);
    edge("Left", &mut margins.left, margins.right, width);
    if margins != previous {
        layout.margins = Some(margins);
    }
}

fn compile_text_columns(ui: &mut egui::Ui, columns: &mut TextColumns) {
    const GAPS: [(u16, &str); 4] = [(180, "⅛ in"), (360, "¼ in"), (720, "½ in"), (1_080, "¾ in")];
    ui.collapsing("Text Columns", |ui| {
        ui.checkbox(&mut columns.enabled, "Use text columns");
        ui.add_enabled_ui(columns.enabled, |ui| {
            egui::ComboBox::from_label("Start columns")
                .selected_text(columns.start.label())
                .show_ui(ui, |ui| {
                    for start in [
                        ColumnStart::FirstPage,
                        ColumnStart::AfterFirstDocument,
                        ColumnStart::AfterFrontMatter,
                    ] {
                        ui.selectable_value(&mut columns.start, start, start.label());
                    }
                });
            egui::ComboBox::from_label("Number of columns")
                .selected_text(columns.count.to_string())
                .show_ui(ui, |ui| {
                    for count in 2..=4 {
                        ui.selectable_value(&mut columns.count, count, count.to_string());
                    }
                });
            let gap_label = GAPS
                .iter()
                .find(|(gap, _)| *gap == columns.gap_twips)
                .map_or_else(
                    || format!("{} pt", f64::from(columns.gap_twips) / 20.0),
                    |(_, label)| (*label).to_owned(),
                );
            egui::ComboBox::from_label("Gap between columns")
                .selected_text(gap_label)
                .show_ui(ui, |ui| {
                    for (gap, label) in GAPS {
                        ui.selectable_value(&mut columns.gap_twips, gap, label);
                    }
                });
        });
    });
}

fn compile_table_options(
    ui: &mut egui::Ui,
    output: CompileFormat,
    options: &mut scribbler::compile::TableOptions,
) {
    let stitch = output.supports_table_stitching();
    let rasterize = output.supports_table_rasterization();
    ui.collapsing("Tables", |ui| {
        ui.add_enabled(
            stitch,
            egui::Checkbox::new(&mut options.stitch, "Stitch adjacent tables"),
        );
        ui.add_enabled(
            stitch && options.stitch,
            egui::Checkbox::new(
                &mut options.restrict_to_page_width,
                "Restrict stitched tables to page width",
            ),
        );
        ui.add_enabled(
            stitch && options.stitch,
            egui::Checkbox::new(
                &mut options.blank_separator_row,
                "Insert a blank row between stitched tables",
            ),
        );
        ui.add_enabled(
            rasterize,
            egui::Checkbox::new(&mut options.rasterize, "Convert tables to images"),
        );
        ui.add_enabled_ui(rasterize && options.rasterize, |ui| {
            ui.horizontal(|ui| {
                ui.label("Maximum image width (pixels)");
                let mut width = options.effective_image_width();
                if ui
                    .add(egui::DragValue::new(&mut width).range(1..=i32::MAX as u32))
                    .changed()
                {
                    options.maximum_image_width = Some(width as i32);
                }
            });
        });
    });
}

pub(super) fn compile_page_options(ui: &mut egui::Ui, settings: &mut CompileSettings) {
    ui.collapsing("Page Settings", |ui| {
        ui.checkbox(
            &mut settings.use_project_page_setup,
            "Use Project Page Settings",
        );
        let use_format_margins = !settings.use_project_page_setup;
        ui.add_enabled(
            use_format_margins,
            egui::Checkbox::new(
                &mut settings.use_default_paper_size,
                "Use Default Paper Size",
            ),
        );
        let margins = settings.effective_page_layout().margins();
        page_fields(
            ui,
            &mut settings.page_layout,
            margins,
            use_format_margins && !settings.use_default_paper_size,
            use_format_margins,
        );
    });
}

pub(super) fn page_options(ui: &mut egui::Ui, layout: &mut PageLayout) {
    ui.collapsing("Page Layout", |ui| {
        let margins = layout.margins();
        page_fields(ui, layout, margins, true, true);
    });
}

fn page_fields(
    ui: &mut egui::Ui,
    layout: &mut PageLayout,
    margins: PageMargins,
    edit_paper: bool,
    edit_margins: bool,
) {
    ui.add_enabled_ui(edit_paper, |ui| {
        let paper_label = if layout.paper_size_millipoints.is_some() {
            let (width, height) = layout.dimensions();
            format!("{width} × {height} pt")
        } else {
            layout.paper.name().to_owned()
        };
        egui::ComboBox::from_label("Paper")
            .selected_text(paper_label)
            .show_ui(ui, |ui| {
                for paper in Paper::ALL {
                    let selected = layout.paper_size_millipoints.is_none() && layout.paper == paper;
                    if ui.selectable_label(selected, paper.name()).clicked() {
                        layout.paper = paper;
                        layout.paper_size_millipoints = None;
                    }
                }
            });
        ui.checkbox(&mut layout.landscape, "Landscape");
    });
    ui.add_enabled_ui(edit_margins, |ui| margin_options(ui, layout, margins));
    ui.checkbox(
        &mut layout.widow_orphan_protection,
        "Widow and orphan protection",
    );
    super::compile_text_field(ui, "Header", "", &mut layout.header);
    super::compile_text_field(
        ui,
        "Footer",
        "Page <$p> of <$pagecount>",
        &mut layout.footer,
    );
}

pub(crate) fn rtfd_endnotes(ui: &mut egui::Ui, options: &mut scribbler::compile::RtfdEndnotes) {
    use scribbler::compile::RtfdEndnotePlacement::*;
    let label = |placement| match placement {
        DocumentEnd => "Document end",
        BeforePageBreaks => "Before page breaks",
        BeforeLastPageBreak => "Before last page break",
    };
    egui::ComboBox::from_label("Place endnotes")
        .selected_text(label(options.placement))
        .show_ui(ui, |ui| {
            for placement in [DocumentEnd, BeforePageBreaks, BeforeLastPageBreak] {
                ui.selectable_value(&mut options.placement, placement, label(placement));
            }
        });
    ui.checkbox(&mut options.single_spacing, "Single-space endnotes");
    ui.checkbox(
        &mut options.section_headings,
        "Group under section subheadings",
    );
    ui.checkbox(&mut options.separator, "Add endnote separator");
}

#[cfg(test)]
mod tests {
    use super::{CustomFormat, CustomFormatScope};
    use crate::Workspace;
    use scribbler::{
        compile::{CompileFormat, CompilePreset, CompileSettings, Replacement, SectionLayout},
        metadata::Choice,
        project::{Item, Kind},
    };
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn compile_format_editor_a01_reopens_and_exports_distinct_section_layouts() {
        let mut workspace = Workspace::blank();
        let chapter_type = Choice::new("Chapter");
        let scene_type = Choice::new("Scene");
        let chapter_type_id = chapter_type.id;
        let scene_type_id = scene_type.id;
        workspace.project.metadata.sections = vec![chapter_type, scene_type];
        let draft = workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Draft)
            .unwrap();

        let mut chapter = Item::new("Chapter One", Kind::Text);
        chapter.metadata.section = Some(chapter_type_id);
        chapter.text = "old chapter body".into();
        let chapter_id = chapter.id;
        let mut scene = Item::new("Hidden Scene Title", Kind::Text);
        scene.metadata.section = Some(scene_type_id);
        scene.text = "old scene body".into();
        draft.children = vec![chapter, scene];
        workspace.open_compile();

        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::PlainText;
        settings.set_preset(CompilePreset::TitledText);
        settings.page_layout.paper = super::Paper::A4;
        settings
            .section_type_layouts
            .insert(chapter_type_id, SectionLayout::TitleAndText);
        settings
            .section_type_layouts
            .insert(scene_type_id, SectionLayout::Text);
        settings.replacements.push(Replacement {
            find: "old".into(),
            replace: "new".into(),
            ..Replacement::default()
        });
        settings.save_new_format(" Book ").unwrap();
        assert!(settings.save_new_format("book").is_err());
        assert_eq!(settings.saved_format_names().collect::<Vec<_>>(), ["Book"]);
        settings.section_type_layouts.clear();
        settings.replacements.clear();
        settings.page_layout = Default::default();
        workspace.save_compile_settings();

        let saved = serde_json::to_vec(&workspace.project).unwrap();
        workspace.project = serde_json::from_slice(&saved).unwrap();
        workspace.open_compile();
        workspace.compile_settings.format = CompileFormat::Pdf;
        assert!(workspace.compile_settings.apply_saved_format("Book"));
        assert_eq!(workspace.compile_settings.format, CompileFormat::PlainText);
        assert_eq!(
            workspace.compile_settings.page_layout.paper,
            super::Paper::A4
        );

        let file = std::env::temp_dir().join(format!("scribbler-layout-{}.txt", Uuid::new_v4()));
        workspace
            .compile_to(workspace.compile_selection.as_ref().unwrap(), &file)
            .unwrap();
        let text = fs::read_to_string(&file).unwrap();
        fs::remove_file(&file).unwrap();
        assert_eq!(text, "Chapter One\n\nnew chapter body\nnew scene body");
        assert_eq!(
            workspace.project.get(chapter_id).unwrap().text,
            "old chapter body"
        );

        let settings = &mut workspace.compile_settings;
        settings.section_type_layouts.clear();
        assert!(settings.update_saved_format("Book"));
        assert!(!settings.update_saved_format("Book"));
        assert!(!settings.update_saved_format("Missing"));
        settings
            .section_type_layouts
            .insert(scene_type_id, SectionLayout::TitleAndText);
        assert!(settings.apply_saved_format("Book"));
        assert!(settings.section_type_layouts.is_empty());
    }
    fn preset_fixture() -> (Workspace, [Uuid; 2]) {
        let mut workspace = Workspace::blank();
        let parent = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)
            .unwrap()
            .id;
        workspace.project.get_mut(parent).unwrap().children.clear();
        let ids = ["First Scene", "Second Scene"].map(|title| {
            let mut item = Item::new(title, Kind::Text);
            item.text = "A sentence.".into();
            let id = item.id;
            assert!(workspace.project.insert(item, parent, None));
            id
        });
        workspace.open_compile();
        (workspace, ids)
    }

    #[cfg(target_os = "macos")]
    #[path = "rtfd_tests.rs"]
    mod rtfd_tests;

    struct Artifacts(std::path::PathBuf);

    impl Artifacts {
        fn new() -> Self {
            let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!(".preset-test-{}", Uuid::new_v4()));
            fs::create_dir(&directory).unwrap();
            Self(directory)
        }

        fn file(&self, name: &str) -> std::path::PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Artifacts {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn compile_presets_a01_catalog_and_distinct_output() {
        let (mut workspace, ids) = preset_fixture();
        assert_eq!(workspace.compile_settings.format, CompileFormat::Print);
        assert_eq!(workspace.compile_settings.preset(), CompilePreset::Default);
        for scope in [CustomFormatScope::Project, CustomFormatScope::Shared] {
            for output in [CompileFormat::Print, CompileFormat::PlainText] {
                let mut format = CustomFormat::new(
                    output.name().into(),
                    CompilePreset::Default,
                    &CompileSettings::default(),
                );
                format.outputs = [output].into_iter().collect();
                workspace
                    .compile_settings
                    .store_custom_format(None, scope, format)
                    .unwrap();
            }
        }
        let files = Artifacts::new();
        let mut text = std::collections::BTreeSet::new();
        for (output, expected) in [
            (
                CompileFormat::Print,
                &[
                    "Default",
                    "Enumerated Outline",
                    "Full Indented Outline",
                    "Manuscript (Courier)",
                    "Manuscript (Times)",
                    "Modern",
                    "Outline Document",
                    "Paperback (5 × 8 in)",
                    "Paperback (6 × 9 in)",
                    "Proof Copy",
                    "Script or Screenplay",
                ][..],
            ),
            (
                CompileFormat::PlainText,
                &[
                    "Default",
                    "Enumerated Outline",
                    "Markdown Outline",
                    "Plain Text Manuscript",
                    "Plain Text Screenplay",
                ][..],
            ),
        ] {
            workspace.compile_settings.switch_output(output);
            assert_eq!(
                output
                    .presets()
                    .iter()
                    .map(|preset| preset.name())
                    .collect::<Vec<_>>(),
                expected
            );
            for scope in [CustomFormatScope::Project, CustomFormatScope::Shared] {
                let compatible = workspace
                    .compile_settings
                    .custom_formats(scope)
                    .filter(|format| format.supports_output(output))
                    .map(|format| format.name.as_str())
                    .collect::<Vec<_>>();
                assert_eq!(compatible, [output.name()]);
            }
            for &preset in output.presets() {
                workspace.compile_settings.set_preset(preset);
                if output == CompileFormat::Print {
                    let rendered = workspace.with_compile_sections(&ids, |sections, _| {
                        sections.join(
                            "
",
                        )
                    });
                    let layout = workspace.compile_settings.effective_page_layout();
                    assert!(
                        text.insert(format!(
                            "{rendered}
{layout:?}"
                        )),
                        "{preset:?}"
                    );
                } else {
                    let path = files.file("out.txt");
                    workspace.compile_to(&ids, &path).unwrap();
                    assert!(text.insert(fs::read_to_string(path).unwrap()), "{preset:?}");
                }
            }
        }
        workspace
            .compile_settings
            .switch_output(CompileFormat::Print);
        assert_eq!(
            workspace.compile_settings.preset(),
            CompilePreset::ScriptOrScreenplay
        );
    }

    #[test]
    fn compile_presets_a02_selection_assignments_and_cancel() {
        let (mut workspace, ids) = preset_fixture();
        let types = [Uuid::new_v4(), Uuid::new_v4()];
        let settings = &mut workspace.compile_settings;
        settings.set_preset(CompilePreset::ProofCopy);
        settings.switch_output(CompileFormat::PlainText);
        settings.set_preset(CompilePreset::EnumeratedOutline);
        settings.set_section_type_layout(types[0], Some(SectionLayout::Title));
        settings.set_section_type_layout(types[1], Some(SectionLayout::TitleAndText));
        settings.set_preset(CompilePreset::MarkdownOutline);
        settings.set_section_type_layout(types[0], Some(SectionLayout::TitleAndText));
        settings.set_section_type_layout(types[1], Some(SectionLayout::Text));
        settings.set_preset(CompilePreset::EnumeratedOutline);
        assert_eq!(
            settings.section_type_layout(types[0]),
            Some(SectionLayout::Title)
        );
        assert_eq!(
            settings.section_type_layout(types[1]),
            Some(SectionLayout::TitleAndText)
        );

        // The Option-click handler calls this without preparing an export.
        workspace.save_compile_settings();
        workspace
            .compile_settings
            .set_preset(CompilePreset::MarkdownOutline);
        // Ordinary cancel clears selection without committing draft settings.
        workspace.compile_selection = None;
        workspace.open_compile();
        assert_eq!(
            workspace.compile_settings.preset(),
            CompilePreset::EnumeratedOutline
        );
        workspace
            .compile_settings
            .set_preset(CompilePreset::MarkdownOutline);
        assert!(workspace.prepare_compile_export(&ids));
        workspace.finish_compile_export(
            &ids,
            None,
            |_| panic!("destination canceled"),
            |_, _| panic!("destination canceled"),
        );
        workspace.project =
            serde_json::from_slice(&serde_json::to_vec(&workspace.project).unwrap()).unwrap();
        workspace.open_compile();
        assert_eq!(
            workspace.compile_settings.preset(),
            CompilePreset::MarkdownOutline
        );
        assert_eq!(
            workspace.compile_settings.section_type_layout(types[0]),
            Some(SectionLayout::TitleAndText)
        );
        assert_eq!(
            workspace.compile_settings.section_type_layout(types[1]),
            Some(SectionLayout::Text)
        );
        workspace
            .compile_settings
            .switch_output(CompileFormat::Print);
        assert_eq!(
            workspace.compile_settings.preset(),
            CompilePreset::ProofCopy
        );

        let settings = &mut workspace.compile_settings;
        settings.switch_output(CompileFormat::PlainText);
        let portable = CustomFormat::new("Computer Only".into(), CompilePreset::Default, settings);
        let key = settings
            .store_custom_format(None, CustomFormatScope::Shared, portable)
            .unwrap();
        assert!(settings.select_custom_format(key));
        workspace.save_compile_settings();
        workspace.open_compile();
        assert_eq!(workspace.compile_settings.format, CompileFormat::PlainText);
        assert_eq!(workspace.compile_settings.preset(), CompilePreset::Default);
        assert_eq!(workspace.compile_settings.custom_format(), None);
    }

    #[test]
    fn withdrawn_doc_destination_migrates_to_docx_without_replacing_docx_settings() {
        let (mut workspace, ids, _) = rich_fixture();
        let mut saved = serde_json::to_value(&workspace.project).unwrap();
        saved["compile_settings"] = serde_json::json!({
            "format": "legacy_word",
            "presets": {"docx": "modern", "legacy_word": "outline_document"},
            "legacy_word_flatten_notes": true
        });
        workspace.project = serde_json::from_value(saved).unwrap();
        workspace.restore_compile_settings();

        assert_eq!(workspace.compile_settings.format, CompileFormat::Docx);
        assert_eq!(workspace.compile_settings.preset(), CompilePreset::Modern);
        assert!(
            CompileFormat::ALL
                .iter()
                .all(|format| format.extension() != "doc")
        );

        let path = std::env::temp_dir().join(format!("scribbler-migrated-{}.docx", Uuid::new_v4()));
        workspace.compile_to(&ids, &path).unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
    }

    #[test]
    fn compile_presets_a03_design_compatibility_and_scope_move() {
        let mut settings = CompileSettings::default();
        let mut format = CustomFormat::new("One".into(), CompilePreset::Default, &settings);
        assert_eq!(format.outputs.len(), CompileFormat::ALL.len() - 2);
        assert!(!format.outputs.contains(&CompileFormat::LegacyMobi));
        assert!(!format.outputs.contains(&CompileFormat::Epub2));
        for output in format.outputs.clone() {
            if output != CompileFormat::Print && output != CompileFormat::PlainText {
                assert!(format.set_output_supported(output, false));
            }
        }
        format.design.notes_after_text = true;
        format.design.page_layout.margin_points = 90;
        format.design.plain_text_notes.inline = true;
        let project = settings
            .store_custom_format(None, CustomFormatScope::Project, format.clone())
            .unwrap();
        assert!(settings.select_custom_format(project));
        let section_type = Uuid::new_v4();
        settings.set_section_type_layout(section_type, Some(SectionLayout::TitleAndText));
        settings.switch_output(CompileFormat::PlainText);
        assert!(settings.select_custom_format(project));
        assert!(settings.notes_after_text && settings.plain_text_notes.inline);
        settings.switch_output(CompileFormat::Print);
        assert_eq!(settings.page_layout.margin_points, 90);
        assert!(format.set_output_supported(CompileFormat::PlainText, false));
        assert!(!format.set_output_supported(CompileFormat::Print, false));

        let shared = settings
            .store_custom_format(Some(project), CustomFormatScope::Shared, format)
            .unwrap();
        assert_eq!(shared.id, project.id);
        assert_eq!(settings.custom_format(), Some(shared));
        assert_eq!(
            settings.section_type_layout(section_type),
            Some(SectionLayout::TitleAndText)
        );
        assert_eq!(
            settings.custom_formats(CustomFormatScope::Project).count(),
            0
        );

        settings.set_preset(CompilePreset::ManuscriptCourier);
        let built_in =
            CustomFormat::from_preset("Courier Copy".into(), settings.preset(), &settings);
        assert_eq!(
            built_in.design.page_layout.font,
            scribbler::print::PageFont::Courier
        );
        assert_eq!(
            built_in.outputs.iter().copied().collect::<Vec<_>>(),
            [
                CompileFormat::Print,
                CompileFormat::Pdf,
                CompileFormat::Rtf,
                CompileFormat::Rtfd,
                CompileFormat::Docx,
                CompileFormat::Odt,
                CompileFormat::WebPage,
            ]
        );
        assert_ne!(built_in.duplicate(false).id, built_in.id);
        assert_eq!(built_in.duplicate(true).id, built_in.id);
    }

    #[test]
    fn compile_presets_a04_portable_sharing_deletion_and_repair() {
        let files = Artifacts::new();
        let path = files.file("copy.scribbler-format");
        let invalid = files.file("invalid.scribbler-format");
        let shared_path = files.file("compile-formats.json");
        let mut settings = CompileSettings::default();
        let source = CustomFormat::new("Portable".into(), CompilePreset::Default, &settings);
        source.write(&path).unwrap();
        fs::write(&invalid, b"invalid JSON").unwrap();
        let keys = [CustomFormatScope::Project, CustomFormatScope::Shared].map(|scope| {
            settings
                .store_custom_format(None, scope, CustomFormat::read(&path).unwrap())
                .unwrap()
        });
        settings.write_shared_formats(&shared_path).unwrap();
        let mut another_project = CompileSettings::default();
        another_project.read_shared_formats(&shared_path).unwrap();
        assert_eq!(
            another_project
                .custom_formats(CustomFormatScope::Project)
                .count(),
            0
        );
        assert_eq!(
            another_project
                .custom_formats(CustomFormatScope::Shared)
                .count(),
            1
        );
        assert!(settings.has_identity_conflict(keys[0]));

        assert!(settings.select_custom_format(keys[0]));
        let section = Uuid::new_v4();
        settings.set_section_type_layout(section, Some(SectionLayout::Title));
        let replacement = settings.repair_custom_identity(keys[0]).unwrap();
        assert_eq!(settings.custom_format(), Some(replacement));
        assert_ne!(replacement.id, keys[0].id);
        assert_eq!(settings.section_type_layout(section), None);
        assert!(settings.select_custom_format(keys[1]));
        assert_eq!(
            settings.section_type_layout(section),
            Some(SectionLayout::Title)
        );
        settings.delete_custom_format(replacement);
        assert_eq!(
            settings.custom_formats(CustomFormatScope::Project).count(),
            0
        );
        assert_eq!(
            settings.custom_formats(CustomFormatScope::Shared).count(),
            1
        );

        let results = [path, invalid].map(|path| {
            CustomFormat::read(&path).and_then(|format| {
                settings.store_custom_format(None, CustomFormatScope::Project, format)
            })
        });
        assert!(results[0].is_ok());
        assert!(
            results[1]
                .as_ref()
                .unwrap_err()
                .to_string()
                .contains("expected value")
        );
        assert_eq!(
            settings.custom_formats(CustomFormatScope::Project).count(),
            1
        );
    }

    const RICH_OUTPUTS: [CompileFormat; 3] =
        [CompileFormat::Pdf, CompileFormat::Rtf, CompileFormat::Docx];

    fn rich_fixture() -> (Workspace, [Uuid; 3], [Uuid; 3]) {
        let mut workspace = Workspace::blank();
        let draft = workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Draft)
            .unwrap();
        let mut types = Vec::new();
        let ids = ["Alpha", "Bravo", "Charlie"].map(|marker| {
            let section = Choice::new(marker);
            let mut item = Item::new(format!("{marker}BinderTitle"), Kind::Text);
            item.metadata.section = Some(section.id);
            item.synopsis = Some(format!("{marker}Synopsis"));
            item.text = format!("{marker}Body");
            let id = item.id;
            types.push(section);
            draft.children.push(item);
            id
        });
        draft.children.retain(|item| ids.contains(&item.id));
        let section_ids = std::array::from_fn(|index| types[index].id);
        workspace.project.metadata.sections = types;
        (workspace, ids, section_ids)
    }

    #[test]
    fn crc_t01_catalog_scope_and_save_reopen() {
        use scribbler::compile::CustomFormatKey;
        use scribbler::project::Project;
        let (mut workspace, _, types) = rich_fixture();
        let artifacts = Artifacts::new();
        let project_path = artifacts.file("Catalog.scbr");
        let formats_path = artifacts.file("Shared.json");
        let settings = &mut workspace.compile_settings;
        settings.switch_output(CompileFormat::Pdf);
        settings.set_preset(CompilePreset::Manuscript);
        settings.set_section_type_layout(types[0], Some(SectionLayout::TitleAndText));
        for (scope, output) in [
            (CustomFormatScope::Project, CompileFormat::Pdf),
            (CustomFormatScope::Shared, CompileFormat::PandocWord),
        ] {
            let mut format = CustomFormat::new(
                output.name().into(),
                CompilePreset::Default,
                &CompileSettings::default(),
            );
            format.outputs = [output].into_iter().collect();
            settings.store_custom_format(None, scope, format).unwrap();
        }
        settings.write_shared_formats(&formats_path).unwrap();
        workspace.save_compile_settings();
        workspace.project.write(&project_path).unwrap();
        let mut settings = Project::read(&project_path)
            .unwrap()
            .compile_settings
            .unwrap();
        settings.read_shared_formats(&formats_path).unwrap();
        assert_eq!(settings.preset(), CompilePreset::Manuscript);
        assert_eq!(
            settings.section_type_layout(types[0]),
            Some(SectionLayout::TitleAndText)
        );
        let expected = [
            "Default",
            "Enumerated Outline",
            "Full Indented Outline",
            "Manuscript (Courier)",
            "Manuscript (Times)",
            "Modern",
            "Outline Document",
            "Paperback (5.06 × 7.81 in)",
            "Paperback (6 × 9 in)",
            "Proof Copy",
            "Script or Screenplay",
        ];
        for output in RICH_OUTPUTS {
            let names: Vec<_> = output
                .presets()
                .iter()
                .map(|preset| output.preset_name(*preset))
                .collect();
            assert_eq!(&names[..expected.len()], expected);
            assert_eq!(names.contains(&"Vellum"), output == CompileFormat::Docx);
        }
        assert_eq!(
            CompileFormat::PandocWord.presets(),
            &[
                CompilePreset::Default,
                CompilePreset::BasicPandoc,
                CompilePreset::MarkdownOutline,
                CompilePreset::PandocWordDocument,
            ]
        );
        for (scope, output) in [
            (CustomFormatScope::Project, CompileFormat::Pdf),
            (CustomFormatScope::Shared, CompileFormat::PandocWord),
        ] {
            let id = settings.custom_formats(scope).next().unwrap().id;
            settings.switch_output(output);
            assert!(settings.select_custom_format(CustomFormatKey { scope, id }));
            settings.switch_output(CompileFormat::Rtf);
            assert!(!settings.select_custom_format(CustomFormatKey { scope, id }));
        }
        let assignments = [SectionLayout::Synopsis, SectionLayout::TitleAndSynopsis];
        settings.switch_output(CompileFormat::Pdf);
        settings.set_preset(CompilePreset::OutlineDocument);
        for (section, layout) in types.into_iter().zip(assignments) {
            settings.set_section_type_layout(section, Some(layout));
        }
        settings.switch_output(CompileFormat::Rtf);
        settings.set_preset(CompilePreset::OutlineDocument);
        settings.switch_output(CompileFormat::Docx);
        settings.set_preset(CompilePreset::Modern);
        workspace.compile_settings = settings;
        workspace.save_compile_settings();
        workspace.project.write(&project_path).unwrap();
        let mut settings = Project::read(&project_path)
            .unwrap()
            .compile_settings
            .unwrap();
        assert_eq!(settings.preset(), CompilePreset::Modern);
        for output in [CompileFormat::Pdf, CompileFormat::Rtf] {
            settings.switch_output(output);
            assert_eq!(settings.preset(), CompilePreset::OutlineDocument);
            assert_eq!(
                [types[0], types[1]].map(|id| settings.section_type_layout(id)),
                assignments.map(Some)
            );
        }
    }

    #[cfg(target_os = "macos")]
    fn pdf_pages(path: &std::path::Path) -> Vec<(String, (f64, f64))> {
        use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
        use objc2_foundation::{NSRect, NSString};
        let bytes = fs::read(path).unwrap();
        // PDFKit retains the copied NSData and each page while it is read.
        unsafe {
            let data: Retained<AnyObject> = msg_send![class!(NSData),
                dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
            let document: Retained<AnyObject> =
                msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
            let count: usize = msg_send![&*document, pageCount];
            (0..count)
                .map(|number| {
                    let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: number];
                    let text: Option<Retained<NSString>> = msg_send![&*page, string];
                    let bounds: NSRect = msg_send![&*page, boundsForBox: 0_isize];
                    (
                        text.map_or_else(String::new, |value| value.to_string()),
                        (bounds.size.width, bounds.size.height),
                    )
                })
                .collect()
        }
    }

    #[cfg(target_os = "macos")]
    fn read_editable(path: &std::path::Path) -> String {
        let output = std::process::Command::new("/usr/bin/textutil")
            .args(["-convert", "txt", "-stdout"])
            .arg(path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    #[cfg(target_os = "macos")]
    fn docx_part(path: &std::path::Path, part: &str) -> String {
        let output = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(path)
            .arg(part)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn crc_t02_outline_content_and_numbered_synopsis() {
        let (mut workspace, ids, types) = rich_fixture();
        let artifacts = Artifacts::new();
        for output in RICH_OUTPUTS {
            let path = artifacts.file(&format!("outline.{}", output.extension()));
            let settings = &mut workspace.compile_settings;
            settings.switch_output(output);
            settings.set_preset(CompilePreset::OutlineDocument);
            let choices = crate::section_layout_choices(settings, None);
            for option in [
                SectionLayout::NumberedSynopsis,
                SectionLayout::RestartNumberedSynopsis,
            ] {
                assert!(choices.contains(&Some(option)));
            }
            assert_ne!(
                crate::section_layout_name(Some(SectionLayout::NumberedSynopsis)),
                crate::section_layout_name(Some(SectionLayout::RestartNumberedSynopsis))
            );
            for (id, layout) in types.into_iter().zip([
                SectionLayout::Synopsis,
                SectionLayout::TitleAndSynopsis,
                SectionLayout::Title,
            ]) {
                settings.set_section_type_layout(id, Some(layout));
            }
            workspace.compile_to(&ids, &path).unwrap();
            let read = |path: &std::path::Path| {
                if output == CompileFormat::Pdf {
                    pdf_pages(path)
                        .into_iter()
                        .map(|page| page.0)
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    read_editable(path)
                }
            };
            let text = read(&path);
            for present in [
                "AlphaSynopsis",
                "BravoBinderTitle",
                "BravoSynopsis",
                "CharlieBinderTitle",
            ] {
                assert!(text.contains(present), "{output:?} {text}");
            }
            for omitted in [
                "AlphaBinderTitle",
                "CharlieSynopsis",
                "AlphaBody",
                "BravoBody",
                "CharlieBody",
            ] {
                assert!(!text.contains(omitted), "{output:?} {text}");
            }
            for (id, layout) in types.into_iter().zip([
                SectionLayout::NumberedSynopsis,
                SectionLayout::RestartNumberedSynopsis,
                SectionLayout::NumberedSynopsis,
            ]) {
                workspace
                    .compile_settings
                    .set_section_type_layout(id, Some(layout));
            }
            workspace.compile_to(&ids, &path).unwrap();
            let text = read(&path);
            for expected in ["1. AlphaSynopsis", "1. BravoSynopsis", "2. CharlieSynopsis"] {
                assert!(text.contains(expected), "{output:?} {text}");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn crc_t03_script_page_boundaries() {
        let (mut workspace, ids, types) = rich_fixture();
        let artifacts = Artifacts::new();
        for output in RICH_OUTPUTS {
            let path = artifacts.file(&format!("script.{}", output.extension()));
            workspace.compile_settings.switch_output(output);
            workspace
                .compile_settings
                .set_preset(CompilePreset::ScriptOrScreenplay);
            for (middle, breaks) in [
                (SectionLayout::ScriptTitlePage, 2),
                (SectionLayout::TextOnNewPage, 1),
            ] {
                for (id, layout) in
                    types
                        .into_iter()
                        .zip([SectionLayout::Text, middle, SectionLayout::Text])
                {
                    workspace
                        .compile_settings
                        .set_section_type_layout(id, Some(layout));
                }
                workspace.compile_to(&ids, &path).unwrap();
                let text = match output {
                    CompileFormat::Pdf => {
                        let pages = pdf_pages(&path);
                        assert_eq!(pages.len(), breaks + 1);
                        assert!(pages[0].0.contains("AlphaBody"));
                        assert!(pages[1].0.contains("BravoBody"));
                        assert!(!pages[1].0.contains("AlphaBody"));
                        if breaks == 2 {
                            assert!(!pages[1].0.contains("CharlieBody"));
                        }
                        assert!(pages[breaks].0.contains("CharlieBody"));
                        pages
                            .into_iter()
                            .map(|page| page.0)
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                    CompileFormat::Rtf => {
                        let rtf = fs::read_to_string(&path).unwrap();
                        assert_eq!(rtf.matches(r"\page").count(), breaks);
                        read_editable(&path)
                    }
                    CompileFormat::Docx => {
                        assert_eq!(
                            docx_part(&path, "word/document.xml")
                                .matches(r#"<w:br w:type="page"/>"#)
                                .count(),
                            breaks
                        );
                        read_editable(&path)
                    }
                    _ => unreachable!(),
                };
                assert!(text.find("AlphaBody").unwrap() < text.find("BravoBody").unwrap());
                assert!(text.find("BravoBody").unwrap() < text.find("CharlieBody").unwrap());
                assert!(!text.contains("BinderTitle"), "{output:?} {text}");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn crc_t04_paperback_pdf_page_boxes() {
        let (mut workspace, ids, _) = rich_fixture();
        let artifacts = Artifacts::new();
        workspace.compile_settings.switch_output(CompileFormat::Pdf);
        for (preset, expected, filename) in [
            (
                CompilePreset::PaperbackFiveByEight,
                (364.32, 562.32),
                "small.pdf",
            ),
            (
                CompilePreset::PaperbackSixByNine,
                (432.0, 648.0),
                "large.pdf",
            ),
        ] {
            workspace.compile_settings.set_preset(preset);
            let path = artifacts.file(filename);
            workspace.compile_to(&ids[..1], &path).unwrap();
            let pages = pdf_pages(&path);
            let (width, height) = pages[0].1;
            println!("{filename} {width:.2} × {height:.2} pt");
            assert!((width - expected.0).abs() <= 1.0, "{width}");
            assert!((height - expected.1).abs() <= 1.0, "{height}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn crc_t05_vellum_docx_paragraph_roles_and_subtitle_toggle() {
        use scribbler::metadata::{FieldDefinition, FieldKind, FieldValue};
        let (mut workspace, ids, types) = rich_fixture();
        let artifacts = Artifacts::new();
        let subtitle = FieldDefinition::new("Subtitle", FieldKind::Text);
        for (id, value) in ids.into_iter().zip(["AlphaSubtitle", "BravoSubtitle"]) {
            workspace
                .project
                .get_mut(id)
                .unwrap()
                .metadata
                .custom
                .insert(subtitle.id, FieldValue::Text(value.into()));
        }
        workspace.project.metadata.fields.push(subtitle);
        workspace
            .compile_settings
            .switch_output(CompileFormat::Docx);
        workspace.compile_settings.set_preset(CompilePreset::Vellum);
        workspace
            .compile_settings
            .set_section_type_layout(types[0], Some(SectionLayout::PartTitleSubtitleAndText));
        workspace
            .compile_settings
            .set_section_type_layout(types[1], Some(SectionLayout::ChapterTitleSubtitleAndText));
        let path = artifacts.file("with-subtitles.docx");
        workspace.compile_to(&ids[..2], &path).unwrap();
        let text = read_editable(&path);
        for present in [
            "AlphaBinderTitle",
            "BravoBinderTitle",
            "AlphaSubtitle",
            "BravoSubtitle",
            "AlphaBody",
            "BravoBody",
        ] {
            assert!(text.contains(present), "{text}");
        }
        let document = docx_part(&path, "word/document.xml");
        let styles = docx_part(&path, "word/styles.xml");
        let relationships = docx_part(&path, "word/_rels/document.xml.rels");
        assert!(relationships.contains(r#"Target="styles.xml""#));
        for (style, marker) in [
            ("PartTitle", "AlphaBinderTitle"),
            ("ChapterTitle", "BravoBinderTitle"),
            ("Subtitle", "BravoSubtitle"),
        ] {
            let property = format!(r#"<w:pStyle w:val="{style}"/>"#);
            assert!(
                document
                    .split("</w:p>")
                    .any(|paragraph| paragraph.contains(&property) && paragraph.contains(marker))
            );
            assert!(styles.contains(&format!(r#"w:styleId="{style}""#)));
        }
        workspace
            .compile_settings
            .set_section_type_layout(types[1], Some(SectionLayout::ChapterTitleAndText));
        let path = artifacts.file("omit-chapter-subtitle.docx");
        workspace.compile_to(&ids[..2], &path).unwrap();
        let text = read_editable(&path);
        assert!(text.contains("AlphaSubtitle"));
        assert!(!text.contains("BravoSubtitle"));
        assert!(text.contains("BravoBinderTitle"));
        assert!(text.contains("BravoBody"));
    }

    #[test]
    fn mcp_t01_destination_catalog_and_persistence() {
        use CompileFormat::{Docx, Markdown, PandocWord};
        use CompilePreset::*;
        use scribbler::project::Project;

        let (mut workspace, ids, types) = rich_fixture();
        let artifacts = Artifacts::new();
        let project_path = artifacts.file("Catalog.scbr");
        let shared_path = artifacts.file("Shared.json");
        let settings = &mut workspace.compile_settings;
        settings.switch_output(Markdown);
        settings.set_preset(TitledText);
        settings.set_section_type_layout(types[0], Some(SectionLayout::Title));
        let mut custom_keys = Vec::new();
        for scope in [CustomFormatScope::Project, CustomFormatScope::Shared] {
            let mut format = CustomFormat::new("Existing format".into(), TitledText, settings);
            format.outputs = [Markdown, PandocWord].into_iter().collect();
            custom_keys.push(settings.store_custom_format(None, scope, format).unwrap());
        }
        settings.write_shared_formats(&shared_path).unwrap();
        settings.switch_output(Docx);
        workspace.save_compile_settings();
        workspace.project.write(&project_path).unwrap();
        let mut settings = Project::read(&project_path)
            .unwrap()
            .compile_settings
            .unwrap();
        settings.read_shared_formats(&shared_path).unwrap();
        settings.switch_output(Markdown);
        assert_eq!(settings.preset(), TitledText);
        assert_eq!(
            settings.section_type_layout(types[0]),
            Some(SectionLayout::Title)
        );
        assert_eq!(
            Markdown.presets(),
            &[Default, BasicMultiMarkdown, BasicPandoc, MarkdownOutline]
        );
        assert_eq!(
            PandocWord.presets(),
            &[Default, BasicPandoc, MarkdownOutline, PandocWordDocument]
        );
        assert_eq!(Docx.presets()[0], Default);
        assert!(
            !Docx
                .presets()
                .iter()
                .any(|preset| Markdown.presets()[1..].contains(preset))
        );
        for key in custom_keys {
            assert!(settings.select_custom_format(key));
            assert_eq!(settings.custom_format(), Some(key));
        }
        settings.set_preset(BasicPandoc);
        settings.set_section_type_layout(types[0], Some(SectionLayout::Title));
        settings.set_item_layout(ids[1], Some(SectionLayout::TitleAndText));
        settings.switch_output(PandocWord);
        settings.set_preset(BasicPandoc);
        assert_eq!(
            settings.section_type_layout(types[0]),
            Some(SectionLayout::Title)
        );
        assert_eq!(
            settings.item_layout(ids[1]),
            Some(SectionLayout::TitleAndText)
        );
        settings.set_section_type_layout(types[1], Some(SectionLayout::Text));
        settings.set_preset(PandocWordDocument);
        assert_eq!(settings.item_layout(ids[1]), None);
        workspace.compile_settings = settings;
        workspace.save_compile_settings();
        workspace.project.write(&project_path).unwrap();
        let mut settings = Project::read(project_path)
            .unwrap()
            .compile_settings
            .unwrap();
        assert_eq!(settings.preset(), PandocWordDocument);
        settings.switch_output(Markdown);
        assert_eq!(settings.preset(), BasicPandoc);
        assert_eq!(
            settings.section_type_layout(types[1]),
            Some(SectionLayout::Text)
        );
        assert_eq!(
            settings.item_layout(ids[1]),
            Some(SectionLayout::TitleAndText)
        );
    }

    #[test]
    fn mcp_t02_basic_markdown_syntax_and_content() {
        use scribbler::compile::{MarkdownMetadataRow, MarkdownSyntax};

        let (mut workspace, _, types) = rich_fixture();
        let draft = workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Draft)
            .unwrap();
        let mut excluded = Item::new("ExcludedTitle", Kind::Text);
        excluded.text = "ExcludedBody".into();
        excluded.included = false;
        draft.children.push(excluded);
        let settings = &mut workspace.compile_settings;
        settings.switch_output(CompileFormat::Markdown);
        settings.markdown_project_metadata.0 = vec![MarkdownMetadataRow {
            key: "Title".into(),
            value: "Catalog Title".into(),
        }];
        let artifacts = Artifacts::new();
        for (preset, syntax, header) in [
            (
                CompilePreset::BasicMultiMarkdown,
                MarkdownSyntax::Pandoc,
                "Title: Catalog Title",
            ),
            (
                CompilePreset::BasicPandoc,
                MarkdownSyntax::MultiMarkdown,
                "---\n\"title\": \"Catalog Title\"\n---",
            ),
        ] {
            let settings = &mut workspace.compile_settings;
            settings.set_preset(preset);
            settings.markdown.syntax = syntax;
            for (section, layout) in types.into_iter().zip([
                SectionLayout::Title,
                SectionLayout::TitleAndText,
                SectionLayout::Text,
            ]) {
                settings.set_section_type_layout(section, Some(layout));
            }
            let path = artifacts.file("basic.md");
            workspace
                .compile_to(&workspace.default_compile_selection(), &path)
                .unwrap();
            let markdown = fs::read_to_string(path).unwrap();
            assert_eq!(
                markdown.trim_end(),
                format!(
                    "{header}\n\n# AlphaBinderTitle\n\n# BravoBinderTitle\n\nBravoBody\n\nCharlieBody"
                )
            );
            assert_eq!(workspace.compile_settings.markdown.syntax, syntax);
        }
    }

    #[test]
    fn mcp_t03_ordinary_and_decimal_outlines() {
        let (mut workspace, ids, _) = rich_fixture();
        let draft = workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Draft)
            .unwrap();
        let mut nested = draft.children.remove(1);
        let mut child = Item::new("NestedTitle", Kind::Text);
        child.text = "NestedBody".into();
        let nested_child = child.id;
        nested.children.push(child);
        draft.children[0].children.push(nested);
        let mut excluded = Item::new("ExcludedTitle", Kind::Text);
        excluded.included = false;
        draft.children.push(excluded);
        let settings = &mut workspace.compile_settings;
        settings.switch_output(CompileFormat::Markdown);
        settings.set_preset(CompilePreset::MarkdownOutline);
        settings.markdown_project_metadata.0.clear();
        for (id, layout) in [ids[0], ids[1], nested_child, ids[2]].into_iter().zip([
            SectionLayout::Title,
            SectionLayout::DecimalTitleAndSynopsis,
            SectionLayout::TitleAndSynopsis,
            SectionLayout::DecimalTitle,
        ]) {
            settings.set_item_layout(id, Some(layout));
        }
        let artifacts = Artifacts::new();
        let path = artifacts.file("outline.md");
        let expected = "# AlphaBinderTitle\n\n## 1.1. BravoBinderTitle\n\nBravoSynopsis\n\n### NestedTitle\n\n# 2. CharlieBinderTitle";
        for convert_links in [false, true] {
            workspace.compile_settings.markdown.convert_links = convert_links;
            workspace
                .compile_to(&workspace.default_compile_selection(), &path)
                .unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap().trim_end(), expected);
        }
        println!("{expected}");
    }

    #[cfg(unix)]
    #[path = "pandoc_docbook_tests.rs"]
    mod pandoc_docbook_tests;

    #[cfg(unix)]
    #[path = "pandoc_epub_tests.rs"]
    mod pandoc_epub_tests;

    #[cfg(unix)]
    #[path = "multimarkdown_odt_tests.rs"]
    mod multimarkdown_odt_tests;

    #[cfg(unix)]
    #[path = "multimarkdown_latex_tests.rs"]
    mod multimarkdown_latex_tests;

    #[cfg(unix)]
    #[path = "rich_html_tests.rs"]
    mod rich_html_tests;

    #[cfg(unix)]
    #[path = "rich_odt_tests.rs"]
    mod rich_odt_tests;

    #[cfg(unix)]
    #[path = "multimarkdown_tests.rs"]
    mod multimarkdown_tests;

    #[cfg(unix)]
    #[test]
    fn mcp_t04_pandoc_word_workflow() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use scribbler::rich_text::{ImageSource, RichText};
        use std::{io::Cursor, os::unix::fs::PermissionsExt as _, path::PathBuf, process::Command};

        const FIXTURE: &str = "SCRIBBLER_MCP_T04_FIXTURE";
        let Some(root) = std::env::var_os(FIXTURE) else {
            let artifacts = Artifacts::new();
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "compile_format_view::tests::mcp_t04_pandoc_word_workflow",
                    "--nocapture",
                ])
                .env(FIXTURE, &artifacts.0)
                .env("PATH", &artifacts.0)
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        };
        let root = PathBuf::from(root);
        let (mut workspace, ids, types) = rich_fixture();
        let item = &mut workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Draft)
            .unwrap()
            .children[1];
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(2, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut rich = RichText::default();
        let offset = item.text.len();
        rich.insert_image(
            &mut item.text,
            offset,
            "Chart".into(),
            ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
        )
        .unwrap();
        item.rich_text = Some(rich);

        let converter = root.join("pandoc");
        let sentinel = root.join("sentinel.docx");
        fs::write(&sentinel, b"existing document").unwrap();
        workspace
            .compile_settings
            .switch_output(CompileFormat::PandocWord);
        assert!(!CompileSettings::pandoc_word_available());
        workspace.compile_selection = Some(ids[..2].to_vec());
        workspace.finish_compile_export(
            &ids[..2],
            None,
            |_| panic!("canceled export confirmed replacement"),
            |_, _| panic!("canceled export opened a file"),
        );
        workspace.finish_compile_export(
            &ids[..2],
            Some(sentinel.with_extension("temp")),
            |_| false,
            |_, _| panic!("unconfirmed export opened a file"),
        );
        assert_eq!(fs::read(&sentinel).unwrap(), b"existing document");
        assert!(workspace.compile_selection.is_some());
        assert!(
            workspace
                .compile_to(&ids[..2], &sentinel)
                .unwrap_err()
                .to_string()
                .contains("Install Pandoc")
        );
        assert_eq!(fs::read(&sentinel).unwrap(), b"existing document");

        workspace
            .compile_settings
            .switch_output(CompileFormat::Markdown);
        let standalone = root.join("standalone.md");
        workspace.compile_to(&ids[..2], &standalone).unwrap();
        assert!(
            fs::read_to_string(&standalone)
                .unwrap()
                .contains("BravoBody")
        );
        workspace
            .compile_settings
            .switch_output(CompileFormat::Docx);
        let native = root.join("native.docx");
        workspace.compile_to(&ids[..2], &native).unwrap();
        assert!(docx_part(&native, "word/document.xml").contains("BravoBody"));
        workspace
            .compile_settings
            .switch_output(CompileFormat::PandocWord);
        workspace
            .compile_settings
            .set_preset(CompilePreset::PandocWordDocument);
        workspace.compile_settings.pandoc_word_toc_depth = Some(2);
        workspace
            .compile_settings
            .set_section_type_layout(types[0], Some(SectionLayout::Title));
        workspace
            .compile_settings
            .set_section_type_layout(types[1], Some(SectionLayout::TitleAndText));
        fs::write(
            &converter,
            r#"#!/bin/sh
set -eu
test "$*" = '--sandbox --from=markdown --to=docx --output manuscript.docx --lua-filter staged-images.lua --toc --toc-depth 2 manuscript.md'
/usr/bin/grep -q 'AlphaBinderTitle' manuscript.md
/usr/bin/grep -q 'BravoBinderTitle' manuscript.md
! /usr/bin/grep -Eq 'AlphaBody|Charlie' manuscript.md
if test ! -f ../expect-outline; then
    /usr/bin/grep -q 'BravoBody' manuscript.md
    /usr/bin/grep -q 'Chart' manuscript.md
    test -s asset-0.png
    /usr/bin/grep -q 'asset-0.png' staged-images.lua
else
    ! /usr/bin/grep -q 'BravoBody' manuscript.md
    /usr/bin/grep -q 'BravoSynopsis' manuscript.md
    test ! -e asset-0.png
fi
printf 'converter output' > manuscript.docx
"#,
        ).unwrap();
        fs::set_permissions(&converter, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(CompileSettings::pandoc_word_available());
        for (preset, output) in [
            (CompilePreset::PandocWordDocument, "word.docx"),
            (CompilePreset::MarkdownOutline, "outline.docx"),
        ] {
            workspace.compile_settings.set_preset(preset);
            if preset == CompilePreset::MarkdownOutline {
                fs::write(root.join("expect-outline"), b"").unwrap();
                workspace
                    .compile_settings
                    .set_section_type_layout(types[1], Some(SectionLayout::TitleAndSynopsis));
            }
            let path = root.join(output);
            workspace.compile_to(&ids[..2], &path).unwrap();
            assert_eq!(fs::read(path).unwrap(), b"converter output");
        }
        assert!(fs::read_dir(&root).unwrap().all(|entry| {
            let name = entry.unwrap().file_name();
            let name = name.to_string_lossy();
            !name.starts_with(".scribbler-pandoc") && !name.ends_with(".png")
        }));

        let directory_destination = root.join("directory.docx");
        fs::create_dir(&directory_destination).unwrap();
        let nested_sentinel = directory_destination.join("existing");
        fs::write(&nested_sentinel, b"existing document").unwrap();
        workspace.finish_compile_export(
            &ids[..2],
            Some(directory_destination),
            |_| true,
            |_, _| Ok(()),
        );
        assert!(
            workspace
                .problem
                .as_deref()
                .unwrap()
                .contains("Could not publish")
        );
        assert_eq!(fs::read(nested_sentinel).unwrap(), b"existing document");
        assert!(workspace.compile_selection.is_some());
        fs::write(
            &converter,
            "#!/bin/sh\nprintf incomplete > manuscript.docx\nprintf 'converter failure' >&2\nexit 1\n",
        ).unwrap();
        workspace.finish_compile_export(&ids[..2], Some(sentinel.clone()), |_| true, |_, _| Ok(()));
        assert!(
            workspace
                .problem
                .as_deref()
                .unwrap()
                .contains("converter failure")
        );
        assert_eq!(fs::read(sentinel).unwrap(), b"existing document");
        assert!(workspace.compile_selection.is_some());
    }
}

#[cfg(test)]
#[path = "compile_format_view/tests/section_separators.rs"]
mod section_separator_tests;
