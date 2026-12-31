use std::{fs, io};

use eframe::egui;
use scribbler::{
    external_sync::{
        DuplicateDecision, ExternalOverwriteSnapshot, ExternalSync, SyncConfig, SyncDocument,
        SyncFormat, SyncLocation, SyncReport, SyncScope,
    },
    organization::CollectionKind,
    project::{Item, Kind, Project},
};
use uuid::Uuid;

use super::{Workspace, walk};

#[derive(Default)]
pub(super) struct SyncView {
    setup: Option<SyncSetup>,
    scan_on_activation: bool,
    incoming: Option<ExternalSync>,
    awaiting: Option<(ExternalSync, usize)>,
    result: Option<Uuid>,
}

struct SyncSetup {
    config: SyncConfig,
    omit_style_identities: bool,
    plain_text_blank_lines: bool,
    clear: ClearDestination,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum ClearDestination {
    #[default]
    None,
    Confirm,
    ClearOnly,
    Disassociate,
}

const UPDATED_DOCUMENTS: &str = "Updated Documents";

impl Workspace {
    fn sync_results_collection(&self) -> Option<Uuid> {
        self.project
            .organization_state
            .as_ref()?
            .collections()
            .iter()
            .find(|collection| {
                collection.name.eq_ignore_ascii_case(UPDATED_DOCUMENTS)
                    && matches!(collection.kind, CollectionKind::Standard { .. })
            })
            .map(|collection| collection.id)
    }
}

impl SyncView {
    pub(super) fn modal(&self) -> bool {
        self.setup.is_some()
            || self.incoming.is_some()
            || self.awaiting.is_some()
            || self.result.is_some()
    }
}

fn format_menu(ui: &mut egui::Ui, label: &str, format: &mut SyncFormat, extension: &mut String) {
    egui::ComboBox::from_label(label)
        .selected_text(format.label())
        .show_ui(ui, |ui| {
            for choice in SyncFormat::ALL {
                ui.selectable_value(format, choice, choice.label());
            }
        });
    if format.custom_extension() {
        ui.horizontal(|ui| {
            ui.label("File extension");
            ui.add(
                egui::TextEdit::singleline(extension)
                    .id_salt(label)
                    .desired_width(100.0),
            );
        });
    }
}

fn is_sync_text(item: &Item) -> bool {
    item.kind == Kind::Text
        && item.external_media.is_none()
        && (item.attachments.is_empty() || !item.text.is_empty())
}

fn other_destinations(project: &Project) -> impl Iterator<Item = &Item> {
    project
        .items
        .iter()
        .filter(|root| !matches!(root.kind, Kind::Draft | Kind::Trash))
        .flat_map(|root| walk(std::slice::from_ref(root)))
        .filter(|item| item.kind == Kind::Folder || is_sync_text(item))
}

fn other_destination_menu(
    ui: &mut egui::Ui,
    project: &Project,
    config: &mut SyncConfig,
) -> (egui::Response, egui::Response) {
    let research = project
        .items
        .iter()
        .find(|root| root.kind == Kind::Research)
        .map_or("Research", |item| item.title.as_str());
    let selected = config
        .other_destination
        .and_then(|id| other_destinations(project).find(|item| item.id == id))
        .map_or(research, |item| item.title.as_str());
    ui.add_enabled_ui(config.scope == SyncScope::All, |ui| {
        let picker = egui::ComboBox::from_label("Import other text into")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut config.other_destination, None, research);
                for item in other_destinations(project) {
                    if !config.other_destination_containers_only
                        || item.kind == Kind::Folder
                        || !item.children.is_empty()
                    {
                        ui.push_id(item.id, |ui| {
                            ui.selectable_value(
                                &mut config.other_destination,
                                Some(item.id),
                                &item.title,
                            );
                        });
                    }
                }
            })
            .response;
        let filter = ui.checkbox(
            &mut config.other_destination_containers_only,
            "Only show containers in destination list",
        );
        (picker, filter)
    })
    .inner
}

fn collection_filter_menu(
    ui: &mut egui::Ui,
    project: &Project,
    config: &mut SyncConfig,
) -> (egui::Response, egui::Response) {
    let mut collections = SyncConfig::eligible_collections(project).peekable();
    let has_scope = config.draft_enabled || config.scope == SyncScope::All;
    let checkbox = ui.add_enabled(
        has_scope && collections.peek().is_some(),
        egui::Checkbox::new(
            &mut config.collection_filter,
            "Sync only documents in collection",
        ),
    );
    if checkbox.changed() && config.collection_filter && config.selected_collection.is_none() {
        config.selected_collection = collections.peek().map(|collection| collection.id);
    }
    let selected = SyncConfig::eligible_collections(project)
        .find(|collection| Some(collection.id) == config.selected_collection);
    let picker = ui.add_enabled_ui(
        has_scope && config.collection_filter && collections.peek().is_some(),
        |ui| {
            egui::ComboBox::from_id_salt("external-sync-collection")
                .selected_text(selected.map_or("Choose collection", |collection| &collection.name))
                .show_ui(ui, |ui| {
                    for collection in collections {
                        ui.selectable_value(
                            &mut config.selected_collection,
                            Some(collection.id),
                            &collection.name,
                        );
                    }
                })
                .response
        },
    );
    (checkbox, picker.inner)
}

impl Workspace {
    fn sync_setup(&self) -> SyncSetup {
        let saved = self.project.external_sync_config.as_ref();
        let mut config = saved
            .filter(|sync| !sync.config.destination.as_os_str().is_empty())
            .map(|sync| sync.config.clone())
            .or_else(|| self.project.external_sync_setup.clone())
            .or_else(|| saved.map(|sync| sync.config.clone()))
            .unwrap_or_else(|| SyncConfig {
                automatic: true,
                ..SyncConfig::default()
            });
        config.other_format = Some(config.format_for(SyncLocation::Research));
        SyncSetup {
            config,
            omit_style_identities: saved.is_some_and(|sync| sync.omit_style_identities),
            plain_text_blank_lines: self.preferences.external_sync_plain_text_blank_lines,
            clear: ClearDestination::None,
        }
    }

    pub(super) fn sync_commands(&mut self, ui: &mut egui::Ui) {
        if ui.button("Set Up External Sync…").clicked() {
            ui.close();
            self.external_sync.setup = Some(self.sync_setup());
        }
        let available = self
            .project
            .external_sync_config
            .as_ref()
            .is_some_and(ExternalSync::is_available);
        if ui
            .add_enabled(available, egui::Button::new("Sync Now"))
            .clicked()
        {
            ui.close();
            if let Some(sync) = self.project.external_sync_config.clone() {
                self.run_sync(sync, None, true);
            }
        }
    }

    pub(super) fn sync_dialogs(&mut self, ctx: &egui::Context) {
        if self.external_sync.scan_on_activation && ctx.input(|input| input.focused) {
            self.external_sync.scan_on_activation = false;
            self.check_sync_on_open();
        }
        if let Some(sync) = self.external_sync.incoming.take() {
            let mut open = true;
            let mut start = false;
            let mut skip = false;
            egui::Window::new("External Changes Found")
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(sync.config.destination.display().to_string());
                    ui.horizontal(|ui| {
                        start = ui.button("Sync Now").clicked();
                        skip = ui.button("Later").clicked();
                    });
                });
            if start {
                self.run_sync(sync, None, true);
            } else if open && !skip {
                self.external_sync.incoming = Some(sync);
            }
        }

        if let Some(mut setup) = self.external_sync.setup.take() {
            let mut open = true;
            let mut start = false;
            let mut save = false;
            let mut cancel = false;
            let saved = self.project.external_sync_config.as_ref();
            egui::Window::new("External Folder Sync")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    match setup.clear {
                        ClearDestination::None => {}
                        ClearDestination::Confirm => {
                            ui.label("Clear the selected external sync folder?");
                            ui.label("Clear Only keeps the existing document associations for reconnection.");
                            ui.horizontal(|ui| {
                                if ui.button("Cancel").clicked() {
                                    setup.clear = ClearDestination::None;
                                }
                                if ui.button("Clear Only").clicked() {
                                    setup.clear = ClearDestination::ClearOnly;
                                }
                                if ui.button("Clear and Disassociate").clicked() {
                                    setup.clear = ClearDestination::Disassociate;
                                }
                            });
                            return;
                        }
                        ClearDestination::ClearOnly | ClearDestination::Disassociate => {
                            ui.label(if setup.clear == ClearDestination::ClearOnly {
                                "Save to clear the folder and keep the document associations."
                            } else {
                                "Save to clear the folder and discard the document associations."
                            });
                            ui.horizontal(|ui| {
                                cancel = ui.button("Cancel").clicked();
                                save = ui.button("Save").clicked()
                                    || ui.input_mut(|input| {
                                        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                    });
                            });
                            return;
                        }
                    }
                    let config = &mut setup.config;
                    ui.checkbox(
                        &mut config.enabled,
                        "Sync files in this project with external folder",
                    );
                    if config.destination.as_os_str().is_empty() {
                        ui.label("No destination folder selected.");
                    } else {
                        ui.label(config.destination.display().to_string());
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Choose Folder…").clicked()
                            && let Some(folder) = rfd::FileDialog::new().pick_folder()
                        {
                            config.destination = folder;
                        }
                        if ui
                            .add_enabled(
                                saved.is_some() || !config.destination.as_os_str().is_empty(),
                                egui::Button::new("Clear"),
                            )
                            .clicked()
                        {
                            setup.clear = ClearDestination::Confirm;
                        }
                    });
                    let existing =
                        saved.is_some_and(|sync| sync.matches_destination(&config.destination));
                    ui.checkbox(&mut config.draft_enabled, "Sync Draft");
                    ui.add_enabled_ui(config.draft_enabled, |ui| {
                        format_menu(
                            ui,
                            "Draft format",
                            &mut config.format,
                            &mut config.draft_extension,
                        );
                    });
                    ui.add_enabled_ui(!existing, |ui| {
                        ui.checkbox(&mut config.numbered, "Number writing files");
                    });
                    let mut other = config.scope == SyncScope::All;
                    ui.checkbox(&mut other, "Sync other text");
                    config.scope = if other {
                        SyncScope::All
                    } else {
                        SyncScope::Writing
                    };
                    ui.add_enabled_ui(other, |ui| {
                        format_menu(
                            ui,
                            "Other text format",
                            config.other_format.get_or_insert(config.format),
                            &mut config.other_extension,
                        );
                    });
                    other_destination_menu(ui, &self.project, config);
                    collection_filter_menu(ui, &self.project, config);
                    ui.checkbox(
                        &mut config.automatic,
                        "Sync when opening and closing this project",
                    );
                    if (config.draft_enabled && config.format == SyncFormat::RichText)
                        || (other && config.other_format == Some(SyncFormat::RichText))
                    {
                        ui.checkbox(&mut setup.omit_style_identities, "Omit style identities");
                    }
                    ui.checkbox(&mut config.snapshots, "Snapshot text before overwriting");
                    ui.checkbox(
                        &mut setup.plain_text_blank_lines,
                        "Use blank lines between paragraphs in plain-text sync files",
                    );
                    let validation = config.validate();
                    if let Err(error) = &validation {
                        ui.label(error.to_string());
                    }
                    let switching_folders = saved.is_some_and(|sync| {
                        !sync.config.destination.as_os_str().is_empty() && !existing
                    });
                    if switching_folders {
                        ui.label("Choose Sync to switch to the selected folder.");
                    }
                    ui.horizontal(|ui| {
                        cancel = ui.button("Cancel").clicked();
                        let destination_selected = !config.destination.as_os_str().is_empty();
                        if !destination_selected || !config.enabled || existing {
                            save = ui
                                .add_enabled(
                                    validation.is_ok() && !switching_folders,
                                    egui::Button::new("Save"),
                                )
                                .clicked();
                        }
                        if destination_selected && config.enabled {
                            start = ui
                                .add_enabled(
                                    config.destination.is_dir() && validation.is_ok(),
                                    egui::Button::new("Sync"),
                                )
                                .clicked();
                        }
                    });
                });
            if open && !cancel && (!(save || start) || !self.confirm_sync_setup(&setup, start)) {
                self.external_sync.setup = Some(setup);
            }
        }

        if let Some((sync, duplicates)) = self.external_sync.awaiting.take() {
            let mut decision = None;
            egui::Window::new("Duplicate external documents")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "{duplicates} document(s) have multiple external files."
                    ));
                    ui.label(format!(
                        "Extra copies were moved to {}. Continue to apply the surviving files.",
                        sync.archive_directory_name()
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            decision = Some(DuplicateDecision::Cancel);
                        }
                        if ui.button("Continue Sync").clicked() {
                            decision = Some(DuplicateDecision::Continue);
                        }
                    });
                });
            if let Some(decision) = decision {
                let blank_lines = sync.plain_text_blank_lines;
                self.run_sync_with_paragraph_conversion(sync, Some(decision), true, blank_lines);
            } else {
                self.external_sync.awaiting = Some((sync, duplicates));
            }
        }

        if let Some(collection) = self.external_sync.result.take() {
            let mut open = true;
            let mut chose = None;
            let mut dismissed = false;
            egui::Window::new("Sync Complete")
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    if let Some(collection) = self
                        .project
                        .organization_state
                        .as_ref()
                        .and_then(|organization| organization.collection(collection))
                    {
                        ui.heading(&collection.name);
                    }
                    let ids = self.collection_members(collection);
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .show(ui, |ui| {
                            for id in ids {
                                if let Some(item) = self.project.get(id)
                                    && ui.push_id(id, |ui| ui.link(&item.title)).inner.clicked()
                                {
                                    chose = Some(id);
                                }
                            }
                        });
                    dismissed = ui.button("Done").clicked();
                });
            if let Some(id) = chose {
                self.open_in_pane(Some(id), false);
            } else if open && !dismissed {
                self.external_sync.result = Some(collection);
            }
        }
    }

    fn confirm_sync_setup(&mut self, setup: &SyncSetup, start: bool) -> bool {
        let finished = if start {
            match self.prepare_sync(setup) {
                Ok(sync) => {
                    self.run_sync_with_paragraph_conversion(
                        sync,
                        None,
                        true,
                        setup.plain_text_blank_lines,
                    ) || self.external_sync.awaiting.is_some()
                }
                Err(err) => {
                    self.problem = Some(err.to_string());
                    false
                }
            }
        } else {
            self.save_sync_settings(setup)
        };
        if finished
            && self.preferences.external_sync_plain_text_blank_lines != setup.plain_text_blank_lines
        {
            self.preferences.external_sync_plain_text_blank_lines = setup.plain_text_blank_lines;
            self.persist_preferences();
        }
        finished
    }

    fn prepare_sync(&self, setup: &SyncSetup) -> io::Result<ExternalSync> {
        let config = &setup.config;
        config.validate()?;
        if let Some(mut existing) = self
            .project
            .external_sync_config
            .as_ref()
            .filter(|sync| sync.matches_destination(&config.destination))
            .cloned()
        {
            existing.apply_settings(config.clone(), setup.omit_style_identities);
            return Ok(existing);
        }
        for entry in fs::read_dir(&config.destination)? {
            if entry?.file_name() != ".DS_Store" {
                return Err(io::Error::other(
                    "Choose an empty folder for a new sync destination.",
                ));
            }
        }
        let mut sync = ExternalSync::new(config.clone());
        sync.omit_style_identities = setup.omit_style_identities;
        Ok(sync)
    }

    fn save_sync_settings(&mut self, setup: &SyncSetup) -> bool {
        let mut candidate = self.project.clone();
        match setup.clear {
            ClearDestination::Confirm => return false,
            ClearDestination::ClearOnly => {
                if let Some(sync) = &mut candidate.external_sync_config {
                    sync.clear_destination();
                    candidate.external_sync_setup = None;
                } else {
                    let mut config = setup.config.clone();
                    config.destination.clear();
                    candidate.external_sync_setup = Some(config);
                }
            }
            ClearDestination::Disassociate => {
                let mut config = candidate
                    .external_sync_config
                    .take()
                    .map_or_else(|| setup.config.clone(), |sync| sync.config);
                config.destination.clear();
                candidate.external_sync_setup = Some(config);
            }
            ClearDestination::None => {
                let config = setup.config.clone();
                if let Some(sync) = candidate.external_sync_config.as_mut().filter(|sync| {
                    sync.matches_destination(&config.destination)
                        || (sync.config.destination.as_os_str().is_empty()
                            && config.destination.as_os_str().is_empty())
                }) {
                    sync.apply_settings(config, setup.omit_style_identities);
                    candidate.external_sync_setup = None;
                } else {
                    candidate.external_sync_setup = Some(config);
                }
            }
        }
        let previous = std::mem::replace(&mut self.project, candidate);
        if !self.save(false) {
            self.project = previous;
            return false;
        }
        self.external_sync.scan_on_activation = false;
        self.external_sync.incoming = None;
        self.external_sync.awaiting = None;
        true
    }

    fn automatic_sync_config(&self) -> Option<ExternalSync> {
        self.project
            .external_sync_config
            .as_ref()
            .filter(|sync| sync.is_automatic())
            .cloned()
    }

    pub(super) fn schedule_sync_on_open(&mut self) {
        self.external_sync.scan_on_activation = self
            .project
            .external_sync_config
            .as_ref()
            .is_some_and(ExternalSync::is_automatic);
    }

    fn check_sync_on_open(&mut self) {
        let Some(sync) = self.automatic_sync_config() else {
            return;
        };
        match sync.has_external_changes() {
            Ok(true) => self.external_sync.incoming = Some(sync),
            Ok(false) => {}
            Err(err) => {
                self.problem = Some(format!("Could not check the external sync folder. {err}"))
            }
        }
    }

    pub(super) fn saves_for_automatic_sync_on_close(&self) -> bool {
        self.path.is_some()
            && self
                .project
                .external_sync_config
                .as_ref()
                .is_some_and(ExternalSync::is_automatic)
    }

    pub(super) fn sync_on_close(&mut self) -> bool {
        if self.external_sync.awaiting.is_some() {
            return false;
        }
        // A dirty project got here only after the user chose to discard edits.
        if self.dirty() {
            return true;
        }
        let Some(mut sync) = self.automatic_sync_config() else {
            return true;
        };
        sync.plain_text_blank_lines = self.preferences.external_sync_plain_text_blank_lines;
        match sync.needs_outbound_update(&self.sync_documents(), &self.project) {
            Ok(true) => self.run_sync(sync, None, true),
            Ok(false) => true,
            Err(err) => {
                self.problem = Some(format!("Could not check the external sync folder. {err}"));
                false
            }
        }
    }

    fn sync_documents(&self) -> Vec<SyncDocument> {
        self.project
            .items
            .iter()
            .flat_map(|root| {
                let location = match root.kind {
                    Kind::Draft => SyncLocation::Writing,
                    Kind::Trash => SyncLocation::Trash,
                    _ => SyncLocation::Research,
                };
                walk(&root.children)
                    .into_iter()
                    .chain(std::iter::once(root))
                    .filter(|item| is_sync_text(item))
                    .map(move |item| SyncDocument {
                        id: item.id,
                        title: item.title.clone(),
                        text: item.text.clone(),
                        location,
                    })
            })
            .collect()
    }

    fn run_sync(
        &mut self,
        sync: ExternalSync,
        decision: Option<DuplicateDecision>,
        show_result: bool,
    ) -> bool {
        self.run_sync_with_paragraph_conversion(
            sync,
            decision,
            show_result,
            self.preferences.external_sync_plain_text_blank_lines,
        )
    }

    fn run_sync_with_paragraph_conversion(
        &mut self,
        mut sync: ExternalSync,
        decision: Option<DuplicateDecision>,
        show_result: bool,
        blank_lines: bool,
    ) -> bool {
        if decision != Some(DuplicateDecision::Cancel) && !self.save(false) {
            return false;
        }
        let documents = self.sync_documents();
        sync.plain_text_blank_lines = blank_lines;
        let report = if show_result {
            let project = self.project.clone();
            sync.run_manual_for_project(&documents, decision, &project, |snapshots| {
                self.persist_external_snapshots(snapshots)
            })
        } else {
            sync.run_for_project(&documents, decision, Some(&self.project))
        };
        match report {
            Ok(SyncReport::NeedsDecision(warnings)) => {
                self.external_sync.awaiting = Some((sync, warnings.len()));
                false
            }
            Ok(SyncReport::Cancelled) => false,
            Ok(SyncReport::Completed(updates)) => {
                let mut candidate = self.project.clone();
                let notes_destination = sync
                    .config
                    .other_destination
                    .filter(|id| other_destinations(&candidate).any(|item| item.id == *id));
                let script_format = candidate.script_format.clone().unwrap_or_default();
                let mut ids = Vec::new();
                for update in updates {
                    let changed = if !update.is_new {
                        candidate
                            .get_mut(update.id)
                            .map(|item| {
                                let modified = item.title != update.title
                                    || item.text != update.text
                                    || (update.replace_rich_text
                                        && item.rich_text != update.rich_text)
                                    || update
                                        .script
                                        .as_ref()
                                        .is_some_and(|script| item.script.as_ref() != Some(script));
                                if update.snapshot.is_some() {
                                    item.text_snapshots
                                        .push(item.snapshot(update.snapshot_title));
                                }
                                item.title = update.title;
                                if update.replace_rich_text {
                                    item.rich_text = update.rich_text;
                                } else if let Some(rich) = &mut item.rich_text {
                                    rich.reconcile(&item.text, &update.text);
                                }
                                if let Some(script) = update.script {
                                    item.script = Some(script);
                                } else if let Some(script) = &mut item.script {
                                    script.reconcile(
                                        &item.text,
                                        &update.text,
                                        false,
                                        &script_format,
                                    );
                                }
                                item.text = update.text;
                                if modified {
                                    item.mark_body_modified();
                                }
                            })
                            .is_some()
                    } else {
                        let kind = match update.location {
                            SyncLocation::Writing => Kind::Draft,
                            SyncLocation::Research => Kind::Research,
                            SyncLocation::Trash => Kind::Trash,
                        };
                        let mut item = Item::new(update.title, Kind::Text);
                        item.id = update.id;
                        item.text = update.text;
                        item.rich_text = update.rich_text;
                        item.script = update.script;
                        let destination = if update.location == SyncLocation::Research {
                            notes_destination
                        } else {
                            None
                        };
                        destination
                            .or_else(|| {
                                candidate
                                    .items
                                    .iter()
                                    .find(|root| root.kind == kind)
                                    .map(|root| root.id)
                            })
                            .is_some_and(|parent| candidate.insert(item, parent, None))
                    };
                    if !changed {
                        self.problem = Some(
                            "An external document could not be applied to the project.".into(),
                        );
                        return false;
                    }
                    ids.push(update.id);
                }
                if let Some(organization) = candidate.organization_state.as_mut()
                    && let Some(collection_id) = sync
                        .config
                        .active_collection(&self.project)
                        .filter(|collection| {
                            matches!(collection.kind, CollectionKind::Standard { .. })
                        })
                        .map(|collection| collection.id)
                {
                    for &id in &ids {
                        organization
                            .add_collection_item(collection_id, id)
                            .expect("active standard sync collection");
                    }
                }
                let has_updates = !ids.is_empty();
                let mut collection = None;
                if show_result {
                    if let Some(id) = self.sync_results_collection() {
                        candidate
                            .organization_state
                            .get_or_insert_default()
                            .replace_standard_collection_items(id, ids)
                            .expect("sync results collection is a standard collection");
                        collection = Some(id);
                    } else if has_updates {
                        collection = Some(
                            candidate
                                .organization_state
                                .get_or_insert_default()
                                .create_collection(
                                    UPDATED_DOCUMENTS,
                                    CollectionKind::Standard { items: ids },
                                ),
                        );
                    }
                }
                sync.plain_text_blank_lines = false;
                candidate.external_sync_config = Some(sync);
                candidate.external_sync_setup = None;
                let previous = std::mem::replace(&mut self.project, candidate);
                if !self.save(false) {
                    self.project = previous;
                    return false;
                }
                self.rich_editor.invalidate_binder_image_documents();
                if let Some(id) = collection {
                    if has_updates || self.selected == Some(id) {
                        self.open_in_pane(Some(id), false);
                    }
                    if !has_updates && self.secondary == Some(id) {
                        self.open_in_pane(Some(id), true);
                    }
                }
                if show_result {
                    self.external_sync.result = collection.filter(|_| has_updates);
                }
                true
            }
            Err(err) => {
                self.problem = Some(format!("External sync stopped. {err}"));
                false
            }
        }
    }

    fn persist_external_snapshots(
        &mut self,
        snapshots: Vec<ExternalOverwriteSnapshot>,
    ) -> std::io::Result<()> {
        let mut candidate = self.project.clone();
        let mut changed = false;
        for ExternalOverwriteSnapshot { item_id, snapshot } in snapshots {
            let item = candidate
                .get_mut(item_id)
                .ok_or_else(|| std::io::Error::other("Missing item for external sync snapshot."))?;
            if !item
                .text_snapshots
                .iter()
                .any(|existing| existing.id == snapshot.id)
            {
                item.text_snapshots.push(snapshot);
                changed = true;
            }
        }
        if changed {
            let previous = std::mem::replace(&mut self.project, candidate);
            if !self.save(false) {
                self.project = previous;
                return Err(std::io::Error::other(self.problem.clone().unwrap_or_else(
                    || "Could not save the external sync snapshot.".into(),
                )));
            }
        }
        // The snapshot file contents are synced by Project::write. Flush the
        // directory entry before allowing sync to replace the external source.
        #[cfg(unix)]
        if let Some(parent) = self.path.as_deref().and_then(std::path::Path::parent) {
            let parent = if parent.as_os_str().is_empty() {
                std::path::Path::new(".")
            } else {
                parent
            };
            fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result_items(workspace: &Workspace) -> Option<Vec<Uuid>> {
        Some(workspace.collection_members(workspace.external_sync.result?))
    }

    struct CollectionFixture {
        directory: std::path::PathBuf,
        path: std::path::PathBuf,
        writing: std::path::PathBuf,
        workspace: Workspace,
        binder_item: Uuid,
    }

    impl CollectionFixture {
        fn new() -> Self {
            let directory = std::env::temp_dir().join(format!("scribbler-sync-{}", Uuid::new_v4()));
            let destination = directory.join("sync");
            fs::create_dir_all(&destination).unwrap();
            let path = directory.join("Book.scbr");
            let mut project = Project::new("Book");
            let binder_item = &mut project.items[0].children[0];
            binder_item.title = "Binder item".into();
            binder_item.text = "Original Binder text.".into();
            let binder_item = binder_item.id;
            project.external_sync_config = Some(ExternalSync::new(SyncConfig {
                destination: destination.clone(),
                scope: SyncScope::Writing,
                format: SyncFormat::PlainText,
                numbered: true,
                automatic: false,
                snapshots: false,
                ..Default::default()
            }));
            project.write(&path).unwrap();
            let mut workspace = Workspace::blank();
            assert!(workspace.open_saved(project, path.clone()));
            let mut fixture = Self {
                directory,
                path,
                writing: destination.join("Draft"),
                workspace,
                binder_item,
            };
            assert!(fixture.sync());
            assert!(fixture.workspace.sync_results_collection().is_none());
            fixture
        }

        fn sync(&mut self) -> bool {
            let sync = self.workspace.project.external_sync_config.clone().unwrap();
            self.workspace.run_sync(sync, None, true)
        }

        fn add_external(&self, title: &str, text: &str) {
            fs::write(self.writing.join(format!("{title}.txt")), text).unwrap();
        }

        fn populate(&mut self) -> (Uuid, Uuid) {
            self.add_external("Imported", "Distinctive incoming prose.");
            assert!(self.sync());
            let collection = self.workspace.sync_results_collection().unwrap();
            let results = self.workspace.collection_members(collection);
            assert_eq!(results.len(), 1);
            (collection, results[0])
        }

        fn enable_automatic(&mut self) {
            self.workspace
                .project
                .external_sync_config
                .as_mut()
                .unwrap()
                .config
                .automatic = true;
            self.workspace.open_in_pane(Some(self.binder_item), false);
            assert!(self.workspace.save(false));
        }

        fn reopen(&mut self) {
            let mut workspace = Workspace::blank();
            assert!(workspace.open_saved(Project::read(&self.path).unwrap(), self.path.clone()));
            let context = egui::Context::default();
            let inactive = egui::RawInput {
                focused: false,
                ..Default::default()
            };
            let _ = context.run_ui(inactive, |_| workspace.sync_dialogs(&context));
            assert!(workspace.external_sync.scan_on_activation);
            assert!(workspace.external_sync.incoming.is_none());
            let _ = context.run_ui(Default::default(), |_| workspace.sync_dialogs(&context));
            assert!(!workspace.external_sync.scan_on_activation);
            self.workspace = workspace;
        }

        fn binder_file(&self) -> std::path::PathBuf {
            self.writing.join("1 Binder item [0].txt")
        }

        fn saved_results(&self, collection: Uuid) -> Option<Vec<Uuid>> {
            let project = Project::read(&self.path).unwrap();
            let collection = project
                .organization_state
                .as_ref()?
                .collection(collection)?;
            let CollectionKind::Standard { items } = &collection.kind else {
                panic!("Expected a standard results collection");
            };
            Some(items.clone())
        }

        fn close(&mut self) {
            self.workspace.request(
                super::super::Action::CloseProject,
                &egui::Context::default(),
            );
            assert!(
                self.workspace.path.is_none(),
                "{:?}",
                self.workspace.problem
            );
        }

        fn click_result(&mut self, label: &str) {
            self.click_sync_dialog(label, &egui::Context::default());
        }

        fn click_sync_dialog(&mut self, label: &str, context: &egui::Context) {
            use egui::{Event, PointerButton, Pos2, epaint::Shape};

            fn label_center(shape: &Shape, label: &str) -> Option<Pos2> {
                match shape {
                    Shape::Text(text) if text.galley.text() == label => {
                        Some(text.pos + text.galley.rect.center().to_vec2())
                    }
                    Shape::Vec(children) => {
                        children.iter().find_map(|shape| label_center(shape, label))
                    }
                    _ => None,
                }
            }

            let mut frame = |events| {
                context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            egui::vec2(840.0, 500.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |_| self.workspace.sync_dialogs(context),
                )
            };
            frame(vec![]);
            let pos = frame(vec![])
                .shapes
                .iter()
                .find_map(|shape| label_center(&shape.shape, label))
                .unwrap_or_else(|| panic!("Missing sync dialog label: {label}"));
            frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
        }
    }

    impl Drop for CollectionFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn external_sync_a01_a02_first_use_defaults_and_cancel_are_isolated() {
        let mut fixture = CollectionFixture::new();
        let workspace = &mut fixture.workspace;
        workspace.project.external_sync_config = None;
        assert!(workspace.save(false));
        let before = fs::read(&fixture.path).unwrap();
        let mut setup = workspace.sync_setup();
        assert!(workspace.project.external_sync_config.is_none());
        assert!(setup.config.destination.as_os_str().is_empty());
        assert!(setup.config.enabled);
        assert!(setup.config.draft_enabled);
        assert!(setup.config.numbered);
        assert!(setup.config.snapshots);
        assert!(setup.config.automatic);
        assert!(setup.plain_text_blank_lines);
        assert!(!setup.config.collection_filter);
        assert_eq!(setup.config.scope, SyncScope::Writing);
        assert_eq!(setup.config.format, SyncFormat::RichText);
        setup.config.scope = SyncScope::All;
        assert_eq!(
            setup.config.format_for(SyncLocation::Research),
            SyncFormat::RichText
        );
        setup.config.automatic = false;
        setup.plain_text_blank_lines = false;
        workspace.external_sync.setup = Some(setup);

        fixture.click_result("Cancel");

        let workspace = &fixture.workspace;
        assert!(workspace.external_sync.setup.is_none());
        assert!(workspace.project.external_sync_config.is_none());
        assert!(workspace.project.external_sync_setup.is_none());
        assert_eq!(fs::read(&fixture.path).unwrap(), before);
        assert!(workspace.sync_setup().config.automatic);
        assert!(workspace.sync_setup().plain_text_blank_lines);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn external_sync_a03_first_rtf_sync_and_manual_import_after_reopen() {
        let mut fixture = CollectionFixture::new();
        let workspace = &mut fixture.workspace;
        workspace.project.external_sync_config = None;
        let mut second = Item::new("Second", Kind::Text);
        second.text = "Second Draft item.".into();
        workspace.project.items[0].children.push(second);
        assert!(workspace.save(false));

        let directory = fixture.directory.join("first-use");
        fs::create_dir(&directory).unwrap();
        let writing = directory.join("Draft");
        let mut setup = workspace.sync_setup();
        setup.config.automatic = false;
        setup.config.destination = directory.clone();
        setup.plain_text_blank_lines = false;
        let preferences = fixture.directory.join("preferences.json");
        workspace.preferences_path = Some(preferences.clone());
        let unrelated = directory.join("do-not-overwrite.txt");
        fs::write(&unrelated, "Existing content").unwrap();
        let before = fs::read(&fixture.path).unwrap();
        workspace.external_sync.setup = Some(setup);
        fixture.click_result("Sync");
        assert!(fixture.workspace.external_sync.setup.is_some());
        assert!(
            fixture
                .workspace
                .preferences
                .external_sync_plain_text_blank_lines
        );
        assert!(!preferences.exists());
        assert!(
            fixture
                .workspace
                .problem
                .take()
                .unwrap()
                .contains("Choose an empty folder")
        );
        assert_eq!(fs::read(&fixture.path).unwrap(), before);
        assert_eq!(fs::read_to_string(&unrelated).unwrap(), "Existing content");

        fs::rename(unrelated, fixture.directory.join("retained.txt")).unwrap();
        fixture.click_result("Sync");
        assert!(fixture.workspace.external_sync.setup.is_none());
        assert!(
            !fixture
                .workspace
                .preferences
                .external_sync_plain_text_blank_lines
        );
        assert!(
            !scribbler::preferences::Preferences::read(&preferences)
                .unwrap()
                .external_sync_plain_text_blank_lines
        );
        assert!(writing.join("1 Binder item [0].rtf").is_file());
        assert!(writing.join("2 Second [1].rtf").is_file());
        assert!(!directory.join("Notes").exists());

        let mut reopened = Workspace::blank();
        assert!(reopened.open_saved(Project::read(&fixture.path).unwrap(), fixture.path.clone()));
        assert!(!reopened.sync_setup().config.automatic);
        assert!(!reopened.external_sync.scan_on_activation);
        let sync = reopened.project.external_sync_config.clone().unwrap();
        assert!(sync.is_available());
        let incoming = writing.join("Incoming.rtf");
        fs::write(&incoming, br"{\rtf1\ansi Incoming manuscript.}").unwrap();
        assert!(reopened.run_sync(sync, None, true));
        let imported = reopened.project.items[0].children.last().unwrap();
        assert_eq!(imported.title, "Incoming");
        assert_eq!(imported.text, "Incoming manuscript.");
        assert_eq!(result_items(&reopened), Some(vec![imported.id]));
        assert!(!incoming.exists());
        assert!(writing.join("3 Incoming [2].rtf").is_file());
    }

    #[test]
    fn external_sync_paragraph_conversion_preserves_legacy_preference_states() {
        use scribbler::preferences::Preferences;

        assert!(Preferences::default().external_sync_plain_text_blank_lines);
        for json in [
            serde_json::json!({}),
            serde_json::json!({"external_sync_plain_text_blank_lines": false}),
        ] {
            let preferences: Preferences = serde_json::from_value(json).unwrap();
            assert!(!preferences.external_sync_plain_text_blank_lines);
        }
    }

    #[test]
    fn esd_01_suspend_preserves_association_and_restores_manual_sync() {
        let mut fixture = CollectionFixture::new();
        fixture.enable_automatic();
        let mut setup = fixture.workspace.sync_setup();
        setup.config.enabled = false;
        assert!(fixture.workspace.save_sync_settings(&setup));
        let edited = "External edit during suspension.";
        fs::write(fixture.binder_file(), edited).unwrap();
        fixture.close();

        let project = Project::read(&fixture.path).unwrap();
        let suspended = project.external_sync_config.as_ref().unwrap();
        assert!(!suspended.is_available());
        assert!(suspended.config.automatic);
        assert_eq!(project.get(fixture.binder_item).unwrap().text, "Original Binder text.");
        assert!(fixture.workspace.open_saved(project, fixture.path.clone()));
        assert!(!fixture.workspace.external_sync.scan_on_activation);
        assert!(fixture.workspace.automatic_sync_config().is_none());
        assert!(!fixture.workspace.saves_for_automatic_sync_on_close());
        assert_eq!(fs::read_to_string(fixture.binder_file()).unwrap(), edited);

        let mut setup = fixture.workspace.sync_setup();
        setup.config.enabled = true;
        assert!(fixture.workspace.save_sync_settings(&setup));
        let saved = fixture.workspace.project.external_sync_config.as_ref().unwrap();
        assert!(saved.is_available());
        assert!(saved.is_automatic());
        assert!(fixture.sync());
        let project = Project::read(&fixture.path).unwrap();
        assert_eq!(project.items[0].children.len(), 1);
        assert_eq!(project.get(fixture.binder_item).unwrap().text, edited);
    }

    #[test]
    fn esd_02_cancel_clear_leaves_the_saved_relationship_usable() {
        let mut fixture = CollectionFixture::new();
        let original = fixture.workspace.project.external_sync_config.clone();
        let context = egui::Context::default();
        let mut setup = fixture.workspace.sync_setup();
        setup.clear = ClearDestination::Confirm;
        fixture.workspace.external_sync.setup = Some(setup);
        fixture.click_sync_dialog("Cancel", &context);
        assert!(fixture.workspace.external_sync.setup.as_ref().is_some_and(|setup| {
            setup.clear == ClearDestination::None
        }));
        fixture.click_sync_dialog("Cancel", &context);
        assert!(fixture.workspace.external_sync.setup.is_none());
        assert_eq!(Project::read(&fixture.path).unwrap().external_sync_config, original);
        assert!(fixture.sync());
    }

    #[test]
    fn esd_03_clear_only_reconnects_the_original_association_after_reopen() {
        let mut fixture = CollectionFixture::new();
        fixture.enable_automatic();
        let mut setup = fixture.workspace.sync_setup();
        let directory = setup.config.destination.clone();
        setup.clear = ClearDestination::ClearOnly;
        let external_file = fixture.binder_file();
        let initial = fs::read(&external_file).unwrap();
        assert!(fixture.workspace.save_sync_settings(&setup));

        let project = Project::read(&fixture.path).unwrap();
        let disconnected = project.external_sync_config.as_ref().unwrap();
        assert!(disconnected.config.destination.as_os_str().is_empty());
        assert!(!disconnected.is_available());
        assert!(!disconnected.is_automatic());
        assert!(disconnected.matches_destination(&directory));
        assert_eq!(fs::read(&external_file).unwrap(), initial);
        assert!(fixture.workspace.open_saved(project, fixture.path.clone()));
        assert!(!fixture.workspace.external_sync.scan_on_activation);

        let edited = "External edit while disconnected.";
        fs::write(&external_file, edited).unwrap();
        let mut reconnect = fixture.workspace.sync_setup();
        assert!(reconnect.config.destination.as_os_str().is_empty());
        reconnect.config.destination = directory;
        let sync = fixture.workspace.prepare_sync(&reconnect).unwrap();
        assert!(fixture.workspace.run_sync(sync, None, true));
        let project = Project::read(&fixture.path).unwrap();
        assert_eq!(project.items[0].children.len(), 1);
        assert_eq!(project.get(fixture.binder_item).unwrap().text, edited);
        assert!(external_file.is_file());
    }

    #[test]
    fn esd_04_disassociate_requires_a_fresh_destination() {
        let mut fixture = CollectionFixture::new();
        let mut setup = fixture.workspace.sync_setup();
        let old_directory = setup.config.destination.clone();
        let old_file = fixture.binder_file();
        let original = fs::read(&old_file).unwrap();
        setup.clear = ClearDestination::Disassociate;
        assert!(fixture.workspace.save_sync_settings(&setup));

        let project = Project::read(&fixture.path).unwrap();
        assert!(project.external_sync_config.is_none());
        assert!(fixture.workspace.open_saved(project, fixture.path.clone()));
        let mut new_setup = fixture.workspace.sync_setup();
        assert!(new_setup.config.destination.as_os_str().is_empty());
        new_setup.config.destination = old_directory;
        assert!(fixture.workspace.prepare_sync(&new_setup).is_err());
        assert_eq!(fs::read(&old_file).unwrap(), original);

        let new_directory = fixture.directory.join("new-sync");
        fs::create_dir(&new_directory).unwrap();
        new_setup.config.destination = new_directory.clone();
        let sync = fixture.workspace.prepare_sync(&new_setup).unwrap();
        assert!(fixture.workspace.run_sync(sync, None, true));
        assert_eq!(fs::read(&old_file).unwrap(), original);
        assert_eq!(
            fs::read(new_directory.join("Draft/1 Binder item [0].txt")).unwrap(),
            original,
        );
    }

    #[test]
    fn esd_05_returning_the_same_folder_restores_sync() {
        let mut fixture = CollectionFixture::new();
        let setup = fixture.workspace.sync_setup();
        let moved = fixture.directory.join("temporarily-unavailable");
        fs::rename(&setup.config.destination, &moved).unwrap();
        let unchanged = Project::read(&fixture.path).unwrap().external_sync_config.unwrap();
        assert_eq!(unchanged.config.destination, setup.config.destination);
        assert!(!unchanged.is_available());

        fs::rename(&moved, &setup.config.destination).unwrap();
        assert!(unchanged.is_available());
        assert!(fixture.sync());
    }

    #[test]
    fn esar_t01_unchanged_open_preserves_results_and_editor() {
        let mut fixture = CollectionFixture::new();
        let (collection, prior) = fixture.populate();
        fixture.enable_automatic();
        fixture.reopen();

        let context = egui::Context::default();
        let _ = context.run_ui(Default::default(), |_| {
            fixture.workspace.sync_dialogs(&context)
        });
        assert!(fixture.workspace.external_sync.incoming.is_none());
        assert_eq!(
            fixture.workspace.sync_results_collection(),
            Some(collection)
        );
        assert_eq!(
            fixture.workspace.collection_members(collection),
            vec![prior]
        );
        assert_eq!(fixture.workspace.selected, Some(fixture.binder_item));
        println!(
            "Unchanged open focus: {:?}",
            context.memory(|memory| memory.focused())
        );
    }

    #[test]
    fn esar_t02_decline_or_accept_automatic_incoming_sync() {
        for accept in [false, true] {
            let mut fixture = CollectionFixture::new();
            let (collection, prior) = fixture.populate();
            fixture.enable_automatic();
            fs::write(fixture.binder_file(), "Incoming Binder text.").unwrap();
            fixture.reopen();
            assert!(fixture.workspace.external_sync.incoming.is_some());

            let context = egui::Context::default();
            fixture.click_sync_dialog(if accept { "Sync Now" } else { "Later" }, &context);
            assert!(fixture.workspace.external_sync.incoming.is_none());
            assert_eq!(
                fixture.workspace.sync_results_collection(),
                Some(collection)
            );
            let expected_text = if accept {
                "Incoming Binder text."
            } else {
                "Original Binder text."
            };
            let project = Project::read(&fixture.path).unwrap();
            assert_eq!(
                project.get(fixture.binder_item).unwrap().text,
                expected_text
            );
            assert_eq!(
                fixture
                    .workspace
                    .project
                    .get(fixture.binder_item)
                    .unwrap()
                    .text,
                expected_text
            );
            assert_eq!(
                fixture.saved_results(collection),
                Some(vec![if accept { fixture.binder_item } else { prior }])
            );
            assert_eq!(
                fixture.workspace.external_sync.result,
                accept.then_some(collection)
            );
            assert_eq!(
                fixture.workspace.selected,
                Some(if accept {
                    collection
                } else {
                    fixture.binder_item
                })
            );
            println!(
                "Incoming prompt accepted={accept}, focus={:?}, primary view={:?}",
                context.memory(|memory| memory.focused()),
                fixture.workspace.selected,
            );
        }
    }

    #[test]
    fn esar_t03_close_without_outbound_work_preserves_saved_results() {
        let mut fixture = CollectionFixture::new();
        let (collection, prior) = fixture.populate();
        fixture.enable_automatic();
        fixture.close();
        assert_eq!(fixture.saved_results(collection), Some(vec![prior]));
        fixture.reopen();
        assert!(fixture.workspace.external_sync.incoming.is_none());
        assert_eq!(fixture.workspace.selected, Some(fixture.binder_item));
        assert_eq!(
            fixture.workspace.collection_members(collection),
            vec![prior]
        );
    }

    #[test]
    fn esar_t04_close_saves_pending_edit_and_publishes_empty_results() {
        for prior_results in [true, false] {
            let mut fixture = CollectionFixture::new();
            let collection = prior_results.then(|| fixture.populate().0);
            fixture.enable_automatic();
            fixture
                .workspace
                .project
                .get_mut(fixture.binder_item)
                .unwrap()
                .text = "Saved and exported on close.".into();
            fixture.workspace.edited();

            fixture.close();
            let project = Project::read(&fixture.path).unwrap();
            assert_eq!(
                project.get(fixture.binder_item).unwrap().text,
                "Saved and exported on close."
            );
            assert_eq!(
                fs::read_to_string(fixture.binder_file()).unwrap(),
                "Saved and exported on close."
            );
            if let Some(collection) = collection {
                assert_eq!(fixture.saved_results(collection), Some(vec![]));
            } else {
                assert!(
                    project
                        .organization_state
                        .as_ref()
                        .is_none_or(|organization| organization.collections().iter().all(
                            |collection| !collection.name.eq_ignore_ascii_case(UPDATED_DOCUMENTS)
                        ))
                );
            }
        }
    }

    #[test]
    fn esar_t05_close_skips_inbound_only_and_applies_mixed_direction_sync() {
        for mixed in [false, true] {
            let mut fixture = CollectionFixture::new();
            let (collection, prior) = fixture.populate();
            fixture.enable_automatic();
            fs::write(fixture.binder_file(), "External edit during close.").unwrap();
            let other_file = fs::read_dir(&fixture.writing)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| {
                    path.file_name()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .starts_with("2 Imported")
                })
                .unwrap();
            if mixed {
                fixture.workspace.project.get_mut(prior).unwrap().text = "Outbound edit.".into();
                fixture.workspace.edited();
            }

            fixture.close();
            let project = Project::read(&fixture.path).unwrap();
            let expected_local = if mixed {
                "External edit during close."
            } else {
                "Original Binder text."
            };
            let expected_external = if mixed {
                "Outbound edit."
            } else {
                "Distinctive incoming prose."
            };
            assert_eq!(
                project.get(fixture.binder_item).unwrap().text,
                expected_local
            );
            assert_eq!(fs::read_to_string(&other_file).unwrap(), expected_external);
            assert_eq!(
                fs::read_to_string(fixture.binder_file()).unwrap(),
                "External edit during close."
            );
            let expected_member = if mixed { fixture.binder_item } else { prior };
            assert_eq!(
                fixture.saved_results(collection),
                Some(vec![expected_member])
            );

            fixture.reopen();
            assert_eq!(fixture.workspace.external_sync.incoming.is_none(), mixed);
            assert_eq!(fixture.workspace.selected, Some(fixture.binder_item));
            assert_eq!(
                fixture.workspace.collection_members(collection),
                vec![expected_member]
            );
        }
    }

    #[test]
    fn esuc_t01_import_result_opens_and_survives_reopen() {
        let mut fixture = CollectionFixture::new();
        let (collection, item) = fixture.populate();
        assert_eq!(result_items(&fixture.workspace), Some(vec![item]));
        println!("Rebuilt first-import result order: Imported (only member)");
        fixture.click_result("Imported");
        assert_eq!(fixture.workspace.selected, Some(item));
        assert_eq!(
            fixture.workspace.project.get(item).unwrap().text,
            "Distinctive incoming prose."
        );
        assert!(fixture.workspace.external_sync.result.is_none());
        fixture.workspace.open_in_pane(Some(collection), false);
        assert_eq!(
            fixture
                .workspace
                .collection_location(false)
                .unwrap()
                .primary,
            collection
        );
        assert!(fixture.workspace.save(false));

        let mut reopened = Workspace::blank();
        assert!(reopened.open_saved(Project::read(&fixture.path).unwrap(), fixture.path.clone()));
        assert_eq!(reopened.sync_results_collection(), Some(collection));
        reopened.open_in_pane(Some(collection), false);
        assert_eq!(reopened.collection_members(collection), vec![item]);
    }

    #[test]
    fn esuc_t02_replaces_membership_when_incoming_document_is_renamed() {
        let mut fixture = CollectionFixture::new();
        fixture.add_external("Alpha", "Old Alpha body.");
        fixture.add_external("Beta", "Untouched body.");
        assert!(fixture.sync());
        let collection = fixture.workspace.sync_results_collection().unwrap();
        let ids = fixture.workspace.collection_members(collection);
        assert_eq!(ids.len(), 2);
        let alpha = ids
            .iter()
            .copied()
            .find(|id| fixture.workspace.project.get(*id).unwrap().title == "Alpha")
            .unwrap();
        let alpha_path = fixture
            .writing
            .read_dir()
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .contains(" Alpha [")
            })
            .unwrap();
        let renamed = alpha_path.with_file_name(
            alpha_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .replace(" Alpha [", " Revised ["),
        );
        fs::rename(alpha_path, &renamed).unwrap();
        fs::write(renamed, "Latest Alpha body.").unwrap();

        assert!(fixture.sync());
        assert_eq!(
            fixture.workspace.sync_results_collection(),
            Some(collection)
        );
        assert_eq!(
            fixture.workspace.collection_members(collection),
            vec![alpha]
        );
        fixture.click_result("Revised");
        assert_eq!(fixture.workspace.selected, Some(alpha));
        let revised = fixture.workspace.project.get(alpha).unwrap();
        assert_eq!(revised.title, "Revised");
        assert_eq!(revised.text, "Latest Alpha body.");
    }

    #[test]
    fn esuc_t03_regeneration_clears_existing_membership() {
        let mut fixture = CollectionFixture::new();
        let (collection, _) = fixture.populate();
        let external = fixture.writing.join("2 Imported [1].txt");
        let held = fixture.writing.parent().unwrap().join("Held copy.txt");
        fs::rename(&external, &held).unwrap();

        assert!(fixture.sync());
        assert_eq!(
            fs::read_to_string(external).unwrap(),
            "Distinctive incoming prose."
        );
        assert_eq!(
            fs::read_to_string(held).unwrap(),
            "Distinctive incoming prose."
        );
        assert_eq!(
            fixture.workspace.sync_results_collection(),
            Some(collection)
        );
        assert!(fixture.workspace.external_sync.result.is_none());
        fixture.workspace.open_in_pane(Some(collection), false);
        assert_eq!(
            fixture
                .workspace
                .collection_location(false)
                .unwrap()
                .primary,
            collection
        );
        assert!(fixture.workspace.collection_members(collection).is_empty());
    }

    #[test]
    fn esuc_t04_renamed_collection_and_copied_references_survive_next_sync() {
        let mut fixture = CollectionFixture::new();
        let (prior, item) = fixture.populate();
        fixture.click_result("Done");
        assert_eq!(
            fixture
                .workspace
                .collection_location(false)
                .unwrap()
                .primary,
            prior
        );
        let organization = fixture
            .workspace
            .project
            .organization_state
            .as_mut()
            .unwrap();
        organization
            .rename_collection(prior, "Review later")
            .unwrap();
        let copied =
            organization.create_collection("Copied", CollectionKind::Standard { items: vec![] });
        fixture
            .workspace
            .copy_collection_references(copied, &[item]);
        fixture.add_external("New result", "Another incoming document.");
        assert!(fixture.sync());
        fixture.click_result("Done");

        let current = fixture.workspace.sync_results_collection().unwrap();
        assert_ne!(current, prior);
        assert_eq!(fixture.workspace.collection_members(prior), vec![item]);
        assert_eq!(fixture.workspace.collection_members(copied), vec![item]);
        let organization = fixture
            .workspace
            .project
            .organization_state
            .as_ref()
            .unwrap();
        assert_eq!(organization.collection(prior).unwrap().name, "Review later");
        let ids = fixture.workspace.collection_members(current);
        assert_eq!(ids.len(), 1);
        assert_eq!(
            fixture.workspace.project.get(ids[0]).unwrap().title,
            "New result"
        );
    }

    #[test]
    fn esuc_t05_duplicate_cancel_keeps_prior_results_and_body() {
        use std::{
            fs::FileTimes,
            time::{Duration, SystemTime},
        };

        let mut fixture = CollectionFixture::new();
        let (collection, item) = fixture.populate();
        fixture.click_result("Done");
        let incumbent = fixture.writing.join("1 Binder item [0].txt");
        let duplicate = fixture.writing.join("9 Binder item [0].txt");
        fs::write(&duplicate, "Proposed replacement body.").unwrap();
        fs::File::open(incumbent)
            .unwrap()
            .set_times(FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(60)))
            .unwrap();

        assert!(!fixture.sync());
        assert!(fixture.workspace.external_sync.awaiting.is_some());
        let archive = fixture.writing.parent().unwrap().join(
            fixture
                .workspace
                .project
                .external_sync_config
                .as_ref()
                .unwrap()
                .archive_directory_name(),
        );
        assert!(archive.read_dir().unwrap().any(|entry| {
            fs::read_to_string(entry.unwrap().path())
                .is_ok_and(|body| body == "Original Binder text.")
        }));
        fixture.click_result("Cancel");
        assert!(fixture.workspace.external_sync.awaiting.is_none());
        assert!(fixture.workspace.external_sync.result.is_none());
        assert!(fixture.workspace.problem.is_none());
        assert_eq!(fixture.workspace.collection_members(collection), vec![item]);
        assert_eq!(
            fixture
                .workspace
                .project
                .get(fixture.binder_item)
                .unwrap()
                .text,
            "Original Binder text."
        );
        let mut reopened = Workspace::blank();
        assert!(reopened.open_saved(Project::read(&fixture.path).unwrap(), fixture.path.clone()));
        assert_eq!(
            reopened.project.get(fixture.binder_item).unwrap().text,
            "Original Binder text."
        );
        assert_eq!(reopened.sync_results_collection(), Some(collection));
        assert_eq!(reopened.collection_members(collection), vec![item]);
        assert!(archive.read_dir().unwrap().any(|entry| {
            fs::read_to_string(entry.unwrap().path())
                .is_ok_and(|body| body == "Original Binder text.")
        }));
        println!(
            "Rebuilt cancellation kept prior members and the pre-alert archive; no success view or error appeared."
        );
    }

    #[test]
    fn esuc_t06_no_op_clears_existing_results_and_preserves_selected_view() {
        for selected in [true, false] {
            let mut fixture = CollectionFixture::new();
            let (collection, _) = fixture.populate();
            fixture.click_result("Done");
            let view = if selected {
                collection
            } else {
                fixture.binder_item
            };
            fixture.workspace.open_in_pane(Some(view), false);
            assert!(fixture.sync());
            assert_eq!(
                fixture.workspace.sync_results_collection(),
                Some(collection)
            );
            assert!(fixture.workspace.collection_members(collection).is_empty());
            assert_eq!(fixture.workspace.selected, Some(view));
            assert!(fixture.workspace.external_sync.result.is_none());
        }
        let mut without = CollectionFixture::new();
        without
            .workspace
            .open_in_pane(Some(without.binder_item), false);
        assert!(without.sync());
        assert!(without.workspace.sync_results_collection().is_none());
        assert_eq!(without.workspace.selected, Some(without.binder_item));
    }

    #[test]
    fn esuc_t07_outbound_only_sync_keeps_or_clears_existing_collection() {
        for populated in [true, false] {
            let mut fixture = CollectionFixture::new();
            let collection = populated.then(|| fixture.populate().0);
            if populated {
                fixture.click_result("Done");
            }
            fixture
                .workspace
                .open_in_pane(Some(fixture.binder_item), false);
            fixture
                .workspace
                .project
                .get_mut(fixture.binder_item)
                .unwrap()
                .text = "Outbound edit.".into();
            fixture.workspace.edited();
            assert!(fixture.sync());
            assert_eq!(fixture.workspace.sync_results_collection(), collection);
            if let Some(collection) = collection {
                assert!(fixture.workspace.collection_members(collection).is_empty());
            }
            assert_eq!(fixture.workspace.selected, Some(fixture.binder_item));
            assert_eq!(
                fs::read_to_string(fixture.writing.join("1 Binder item [0].txt")).unwrap(),
                "Outbound edit."
            );
        }
    }

    #[test]
    fn esuc_t08_reuses_case_insensitive_ordinary_collection() {
        let mut fixture = CollectionFixture::new();
        let organization = fixture
            .workspace
            .project
            .organization_state
            .get_or_insert_default();
        let search = organization.create_collection(
            UPDATED_DOCUMENTS,
            CollectionKind::Search {
                query: "Binder".into(),
                options: Default::default(),
            },
        );
        let ordinary = organization.create_collection(
            "updated documents",
            CollectionKind::Standard {
                items: vec![fixture.binder_item],
            },
        );
        fixture.workspace.edited();
        fixture.add_external("Imported", "New membership.");
        assert!(fixture.sync());
        assert_eq!(fixture.workspace.selected, Some(ordinary));
        assert_eq!(fixture.workspace.external_sync.result, Some(ordinary));
        let members = fixture.workspace.collection_members(ordinary);
        assert_eq!(members.len(), 1);
        assert_eq!(
            fixture.workspace.project.get(members[0]).unwrap().text,
            "New membership."
        );
        let organization = fixture
            .workspace
            .project
            .organization_state
            .as_ref()
            .unwrap();
        assert_eq!(organization.collections().len(), 2);
        assert!(matches!(
            organization.collection(search).unwrap().kind,
            CollectionKind::Search { .. }
        ));
        assert_eq!(
            organization.collection(ordinary).unwrap().name,
            "updated documents"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn manual_rtf_sync_snapshots_prior_formatting_and_preserves_document_notes() {
        use scribbler::rich_text::{FormatChange, RichText};

        let directory = std::env::temp_dir().join(format!("scribbler-rich-sync-{}", Uuid::new_v4()));
        let destination = directory.join("sync");
        fs::create_dir_all(&destination).unwrap();
        let path = directory.join("Book.scbr");
        let sync = ExternalSync::new(SyncConfig {
            destination: destination.clone(),
            scope: SyncScope::Writing,
            format: SyncFormat::RichText,
            numbered: true,
            automatic: false,
            snapshots: true,
            ..SyncConfig::default()
        });
        let mut project = Project::new("Book");
        let item = &mut project.items[0].children[0];
        let id = item.id;
        item.title = "Before".into();
        item.text = "Before".into();
        let mut rich = RichText::default();
        rich.apply(&item.text, 0..6, FormatChange::Bold(true));
        item.rich_text = Some(rich);
        item.notes = Some("Separate notes".into());
        item.synopsis = Some("Separate synopsis".into());
        project.write(&path).unwrap();
        let mut workspace = Workspace::blank();
        assert!(workspace.open_saved(project, path.clone()));
        assert!(workspace.run_sync(sync, None, false));

        let writing = destination.join("Draft");
        let original = writing.join("1 Before [0].rtf");
        let initial = fs::read_to_string(&original).unwrap();
        assert!(initial.contains(r"\b Before"));
        assert!(!initial.contains("Separate"));
        let renamed = writing.join("1 After [0].rtf");
        fs::rename(original, &renamed).unwrap();
        fs::write(&renamed, br"{\rtf1\ansi {\i After}}").unwrap();
        let sync = workspace.project.external_sync_config.clone().unwrap();
        assert!(workspace.run_sync(sync, None, true));
        assert_eq!(result_items(&workspace), Some(vec![id]));
        let saved = Project::read(&path).unwrap();
        let item = saved.get(id).unwrap();
        assert_eq!(item.title, "After");
        assert_eq!(item.text, "After");
        assert_eq!(item.notes.as_deref(), Some("Separate notes"));
        assert_eq!(item.synopsis.as_deref(), Some("Separate synopsis"));
        assert!(item.rich_text.as_ref().unwrap().format_at(0).italic);
        assert_eq!(item.text_snapshots.len(), 1);
        let snapshot = &item.text_snapshots[0];
        assert_eq!(snapshot.text, "Before");
        assert!(snapshot.rich_text.as_ref().unwrap().format_at(0).bold);
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn manual_rtf_sync_resolves_competing_bodies_and_keeps_exact_ties_pending() {
        competing_rtf_bodies(false);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn manual_rtf_sync_uses_fractional_modification_times_and_preserves_export_dates() {
        competing_rtf_bodies(true);
    }

    #[cfg(target_os = "macos")]
    fn competing_rtf_bodies(fractional: bool) {
        use scribbler::{
            project::ItemTimestamp,
            rich_text::{FormatChange, RichText},
        };
        use std::{
            fs::FileTimes,
            time::{Duration, SystemTime},
        };

        let directory =
            std::env::temp_dir().join(format!("scribbler-competing-sync-{}", Uuid::new_v4()));
        let destination = directory.join("sync");
        fs::create_dir_all(&destination).unwrap();
        let path = directory.join("Book.scbr");
        let sync = ExternalSync::new(SyncConfig {
            destination: destination.clone(),
            scope: SyncScope::Writing,
            format: SyncFormat::RichText,
            numbered: true,
            automatic: false,
            snapshots: true,
            ..SyncConfig::default()
        });
        let mut project = Project::new("Book");
        let draft = &mut project.items[0];
        draft.children.clear();
        let titles = ["Inbound", "Outbound", "Tie"];
        for title in titles {
            let mut item = Item::new(title, Kind::Text);
            item.text = "Initial".into();
            draft.children.push(item);
        }
        let ids: Vec<_> = draft.children.iter().map(|item| item.id).collect();
        project.write(&path).unwrap();
        let mut workspace = Workspace::blank();
        assert!(workspace.open_saved(project, path.clone()));
        assert!(workspace.run_sync(sync, None, false));

        let writing = destination.join("Draft");
        let paths: Vec<_> = titles
            .iter()
            .enumerate()
            .map(|(number, title)| writing.join(format!("{} {title} [{number}].rtf", number + 1)))
            .collect();
        let epoch = SystemTime::UNIX_EPOCH;
        let second = 1_700_000_003;
        let earlier = Duration::new(second, 100_000_000);
        let later = Duration::new(second, 900_000_000);
        let following = Duration::new(second + 1, 100_000_000);
        let (local_times, external_times) = if fractional {
            ([earlier, later, following], [later, earlier, later])
        } else {
            (
                [Duration::from_secs(second); 3],
                [
                    Duration::from_secs(second + 1),
                    Duration::from_secs(second - 1),
                    Duration::from_secs(second),
                ],
            )
        };
        let set_modified = |path: &std::path::Path, time: Duration| {
            fs::File::open(path)
                .unwrap()
                .set_times(FileTimes::new().set_modified(epoch + time))
                .unwrap();
            assert_eq!(
                fs::metadata(path).unwrap().modified().unwrap(),
                epoch + time
            );
        };
        let winning_external = br"{\rtf1\ansi {\i External}}";
        for (i, id) in ids.iter().enumerate() {
            let item = workspace.project.get_mut(*id).unwrap();
            item.text = "Binder".into();
            let mut rich = RichText::default();
            rich.apply(&item.text, 0..6, FormatChange::Bold(true));
            item.rich_text = Some(rich);
            let time = local_times[i];
            item.modified_at = Some(if fractional {
                ItemTimestamp::UnixTime {
                    seconds: time.as_secs(),
                    nanoseconds: time.subsec_nanos(),
                }
            } else {
                ItemTimestamp::UnixSeconds(time.as_secs())
            });
            fs::write(&paths[i], winning_external).unwrap();
            set_modified(&paths[i], external_times[i]);
        }
        workspace.edited();
        assert!(workspace.save(false));
        let mut workspace = Workspace::blank();
        assert!(workspace.open_saved(Project::read(&path).unwrap(), path.clone()));
        let sync = workspace.project.external_sync_config.clone().unwrap();
        assert!(workspace.run_sync(sync, None, true));
        assert_eq!(result_items(&workspace), Some(vec![ids[0]]));
        assert!(workspace.external_sync.awaiting.is_none());
        assert!(workspace.problem.is_none());
        assert!(!destination.join("Trashed Files").exists());
        let saved = Project::read(&path).unwrap();
        let item = saved.get(ids[0]).unwrap();
        assert_eq!(item.text, "External");
        assert!(item.rich_text.as_ref().unwrap().format_at(0).italic);
        assert_eq!(item.text_snapshots.len(), 1);
        let snapshot = &item.text_snapshots[0];
        assert_eq!(snapshot.title, "Pre-External File Sync Overwrite");
        assert_eq!(snapshot.text, "Binder");
        assert!(snapshot.rich_text.as_ref().unwrap().format_at(0).bold);

        assert_eq!(fs::read(&paths[0]).unwrap(), winning_external);
        let outbound = if fractional { 1..3 } else { 1..2 };
        for i in outbound {
            let item = saved.get(ids[i]).unwrap();
            assert_eq!(item.text, "Binder");
            assert!(item.rich_text.as_ref().unwrap().format_at(0).bold);
            assert_eq!(item.text_snapshots.len(), 1);
            let snapshot = &item.text_snapshots[0];
            assert_eq!(snapshot.title, "Pre-Sync External File Version");
            assert_eq!(snapshot.text, "External");
            assert!(snapshot.rich_text.as_ref().unwrap().format_at(0).italic);
            let output = fs::read_to_string(&paths[i]).unwrap();
            assert!(output.contains(r"\b Binder"));
            assert_eq!(
                fs::metadata(&paths[i]).unwrap().modified().unwrap(),
                epoch + local_times[i],
            );
        }
        if !fractional {
            assert_eq!(fs::read(&paths[2]).unwrap(), winning_external);
            let tied = saved.get(ids[2]).unwrap();
            assert_eq!(tied.text, "Binder");
            assert!(tied.text_snapshots.is_empty());

            let sync = saved.external_sync_config.unwrap();
            assert!(workspace.run_sync(sync, None, true));
            assert_eq!(result_items(&workspace), None);
            assert_eq!(fs::read(&paths[2]).unwrap(), winning_external);
            set_modified(&paths[2], Duration::from_secs(second + 1));
            let sync = workspace.project.external_sync_config.clone().unwrap();
            assert!(workspace.run_sync(sync, None, true));
            assert_eq!(result_items(&workspace), Some(vec![ids[2]]));
            assert_eq!(workspace.project.get(ids[2]).unwrap().text, "External");
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn manual_rtf_sync_saves_visible_editor_body_before_resolving_conflict() {
        use std::{
            fs::FileTimes,
            time::{Duration, SystemTime},
        };

        let directory =
            std::env::temp_dir().join(format!("scribbler-pending-sync-{}", Uuid::new_v4()));
        let destination = directory.join("sync");
        fs::create_dir_all(&destination).unwrap();
        let path = directory.join("Book.scbr");
        let sync = ExternalSync::new(SyncConfig {
            destination: destination.clone(),
            scope: SyncScope::Writing,
            format: SyncFormat::RichText,
            numbered: true,
            automatic: false,
            snapshots: true,
            ..SyncConfig::default()
        });
        let mut project = Project::new("Book");
        let item = &mut project.items[0].children[0];
        item.title = "Chapter".into();
        item.text = "Initially saved".into();
        let id = item.id;
        project.write(&path).unwrap();
        let mut workspace = Workspace::blank();
        assert!(workspace.open_saved(project, path.clone()));
        assert!(workspace.run_sync(sync, None, false));

        let external = destination.join("Draft/1 Chapter [0].rtf");
        fs::write(&external, br"{\rtf1\ansi {\i External edit}}").unwrap();
        fs::File::open(&external)
            .unwrap()
            .set_times(FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(2)))
            .unwrap();

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            workspace.edit_text_item(ui, id, false)
        });
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("body", id, false))));
        let input = egui::RawInput {
            events: vec![egui::Event::Text("Visible edit".into())],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| workspace.edit_text_item(ui, id, false));
        assert!(workspace.dirty());
        let visible = workspace.project.get(id).unwrap().text.clone();
        assert!(visible.contains("Visible edit"));
        assert_eq!(
            Project::read(&path).unwrap().get(id).unwrap().text,
            "Initially saved"
        );

        // This is the same manual entry point called by Sync Now.
        let sync = workspace.project.external_sync_config.clone().unwrap();
        assert!(workspace.run_sync(sync, None, true));
        assert_eq!(result_items(&workspace), None);
        assert!(!workspace.dirty());
        let saved = Project::read(&path).unwrap();
        let item = saved.get(id).unwrap();
        assert_eq!(item.text, visible);
        let (exported, _) =
            scribbler::interchange::decode_rtf_text(&fs::read(&external).unwrap()).unwrap();
        assert_eq!(exported, visible);
        assert_eq!(item.text_snapshots.len(), 1);
        let snapshot = &item.text_snapshots[0];
        assert_eq!(snapshot.title, "Pre-Sync External File Version");
        assert_eq!(snapshot.text, "External edit");
        assert!(snapshot.rich_text.as_ref().unwrap().format_at(0).italic);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn automatic_sync_imports_on_open_and_exports_saved_edits_on_close() {
        let directory = std::env::temp_dir().join(format!("scribbler-lifecycle-{}", Uuid::new_v4()));
        let destination = directory.join("sync");
        fs::create_dir_all(&destination).unwrap();
        let path = directory.join("Book.scbr");
        let mut project = Project::new("Book");
        project.external_sync_config = Some(ExternalSync::new(SyncConfig {
            destination: destination.clone(),
            scope: SyncScope::Writing,
            format: SyncFormat::PlainText,
            numbered: true,
            automatic: true,
            snapshots: true,
            ..SyncConfig::default()
        }));
        project.write(&path).unwrap();

        let mut workspace = Workspace::blank();
        assert!(workspace.open_saved(project, path.clone()));
        let writing = destination.join("Draft");
        fs::create_dir_all(&writing).unwrap();
        assert!(workspace.external_sync.incoming.is_none());
        fs::write(writing.join("New Page.txt"), "External content").unwrap();
        let mut reopened = Workspace::blank();
        assert!(reopened.open_saved(Project::read(&path).unwrap(), path.clone()));
        let context = egui::Context::default();
        let _ = context.run_ui(Default::default(), |_| reopened.sync_dialogs(&context));
        let incoming = reopened.external_sync.incoming.take().unwrap();
        assert!(
            walk(&reopened.project.items)
                .iter()
                .all(|item| item.title != "New Page")
        );
        assert!(reopened.run_sync(incoming, None, true));
        let id = walk(&reopened.project.items)
            .into_iter()
            .find(|item| item.title == "New Page")
            .unwrap()
            .id;
        assert_eq!(
            Project::read(&path).unwrap().get(id).unwrap().text,
            "External content"
        );

        reopened.project.get_mut(id).unwrap().text = "Discard me".into();
        reopened.edited();
        assert!(reopened.prepare_project_close());
        let synced = writing.join("2 New Page [1].txt");
        assert_eq!(fs::read_to_string(&synced).unwrap(), "External content");

        reopened.project.get_mut(id).unwrap().text = "Saved edit".into();
        assert!(reopened.save(false));
        assert!(reopened.prepare_project_close());
        assert_eq!(fs::read_to_string(synced).unwrap(), "Saved edit");
        fs::remove_dir_all(directory).unwrap();
    }
}

#[cfg(test)]
mod collection_filter_tests;
#[cfg(test)]
mod notes_destination_tests;
