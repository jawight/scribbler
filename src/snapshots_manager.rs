use crate::ui_language::tr;
use std::{io, path::PathBuf};

use eframe::egui::{self, Key, Modifiers, Ui};
use scribbler::{
    interchange::{self, SnapshotExportFormat},
    project::{Item, Project, Snapshot},
    regex_search::{Bounds, Pattern},
    rich_text::AnnotationKind,
};
use uuid::Uuid;

use super::{
    Workspace,
    snapshot_comparison::{self, InspectorSnapshots, Rollback},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Row {
    document: Uuid,
    snapshot: Option<Uuid>,
}

impl Row {
    fn saved(self, project: &Project) -> Option<&Snapshot> {
        let id = self.snapshot?;
        project
            .get(self.document)?
            .text_snapshots
            .iter()
            .find(|saved| saved.id == id)
    }
}

struct Group<'a> {
    item: &'a Item,
    snapshots: Vec<&'a Snapshot>,
}

fn collect_groups<'a>(items: &'a [Item], groups: &mut Vec<Group<'a>>) {
    for item in items {
        if !item.text_snapshots.is_empty() {
            let mut snapshots: Vec<_> = item.text_snapshots.iter().rev().collect();
            snapshots.sort_by_key(|saved| std::cmp::Reverse(saved.captured_at_unix));
            groups.push(Group { item, snapshots });
        }
        collect_groups(&item.children, groups);
    }
}

fn date(saved: &Snapshot) -> String {
    saved.captured_at_unix.map_or_else(String::new, |epoch| {
        #[cfg(target_os = "macos")]
        {
            scribbler::project::ItemTimestamp::UnixSeconds(epoch).to_string()
        }
        #[cfg(not(target_os = "macos"))]
        {
            i64::try_from(epoch)
                .ok()
                .and_then(|epoch| time::OffsetDateTime::from_unix_timestamp(epoch).ok())
                .map_or_else(String::new, |timestamp| timestamp.date().to_string())
        }
    })
}

fn matching_rows(project: &Project, query: &str) -> Vec<Row> {
    let mut groups = Vec::new();
    collect_groups(&project.items, &mut groups);
    let query = query.trim();
    let phrase = query.to_lowercase();
    let mut rows = filter_rows(&groups, |item, saved| {
        query.is_empty()
            || searchable_fields(item, saved).any(|field| field.to_lowercase().contains(&phrase))
            || date(saved).to_lowercase().contains(&phrase)
    });
    if rows.is_empty()
        && let Some(pattern) = Pattern::new(query, false)
    {
        rows = filter_rows(&groups, |item, saved| {
            searchable_fields(item, saved).any(|field| {
                !pattern
                    .matches(field, 0..field.len(), Bounds::Context, "")
                    .is_empty()
            })
        });
    }
    rows
}

fn searchable_fields<'a>(item: &'a Item, saved: &'a Snapshot) -> impl Iterator<Item = &'a str> {
    [
        item.title.as_str(),
        saved.title.as_str(),
        saved.text.as_str(),
    ]
    .into_iter()
    .chain(
        saved
            .rich_text
            .iter()
            .flat_map(|rich| rich.annotations())
            .filter(|note| note.kind == AnnotationKind::Comment)
            .map(|note| note.body.as_str()),
    )
}

fn filter_rows(groups: &[Group<'_>], matches: impl Fn(&Item, &Snapshot) -> bool) -> Vec<Row> {
    let mut rows = Vec::new();
    for group in groups {
        let document = group.item.id;
        let start = rows.len();
        for saved in &group.snapshots {
            if matches(group.item, saved) {
                if rows.len() == start {
                    rows.push(Row {
                        document,
                        snapshot: None,
                    });
                }
                rows.push(Row {
                    document,
                    snapshot: Some(saved.id),
                });
            }
        }
    }
    rows
}

#[derive(Default)]
pub(super) struct Manager {
    open: bool,
    focus_requested: bool,
    focused: bool,
    query: String,
    rows: Vec<Row>,
    selected: Vec<Row>,
    anchor: Option<Row>,
    comparison: InspectorSnapshots,
    rename: Option<(Row, String, bool)>,
    prompt: Option<Prompt>,
}

enum Prompt {
    Delete(Vec<Row>),
    Rollback(Row),
    Export(Export),
    Error(String),
}

enum Action {
    Reveal(Uuid),
    Rename(Row, String),
    Delete(Vec<Row>),
    Rollback(Row, Rollback),
    Export(Export),
}

impl Manager {
    pub(super) fn open(&mut self) {
        self.open = true;
        self.focus_requested = true;
    }

    pub(super) fn refresh_open(&mut self, project: &Project) {
        if self.open {
            self.refresh(project);
        }
    }

    fn refresh(&mut self, project: &Project) {
        self.rows = matching_rows(project, &self.query);
        let mut selection = std::mem::take(&mut self.selected);
        selection.retain(|row| self.rows.contains(row));
        self.update_selection(selection);
    }

    fn update_selection(&mut self, selection: Vec<Row>) {
        let target = compare_document(&selection);
        self.comparison.target(target);
        self.comparison.select(if target.is_some() {
            selection.iter().filter_map(|row| row.snapshot).collect()
        } else {
            Vec::new()
        });
        self.selected = selection;
    }

    fn click(&mut self, row: Row, modifiers: Modifiers) {
        let selection = if modifiers.shift
            && let Some(anchor) = self.anchor
            && let Some(start) = self.rows.iter().position(|candidate| *candidate == anchor)
            && let Some(end) = self.rows.iter().position(|candidate| *candidate == row)
        {
            self.rows[start.min(end)..=start.max(end)].to_vec()
        } else {
            self.anchor = Some(row);
            if modifiers.command {
                let mut selection = self.selected.clone();
                if selection.contains(&row) {
                    selection.retain(|candidate| *candidate != row);
                } else {
                    selection.push(row);
                }
                selection
            } else {
                vec![row]
            }
        };
        self.update_selection(selection);
    }

    fn begin_rename(&mut self, row: Row, project: &Project) {
        if let Some(saved) = row.saved(project) {
            self.rename = Some((row, saved.title.clone(), true));
        }
    }

    fn refresh_on_focus(&mut self, focused: bool, project: &Project) {
        if std::mem::take(&mut self.focus_requested) || (focused && !self.focused) {
            self.refresh(project);
        }
        self.focused = focused;
    }
}

fn compare_document(selection: &[Row]) -> Option<Uuid> {
    let first = selection.first()?;
    (matches!(selection.len(), 1 | 2)
        && selection
            .iter()
            .all(|row| row.snapshot.is_some() && row.document == first.document))
    .then_some(first.document)
}

struct Export {
    rows: Vec<Row>,
    name: String,
    format: SnapshotExportFormat,
}

impl Export {
    fn prompt(&mut self, ctx: &egui::Context) -> Option<bool> {
        let modal = egui::Modal::new(egui::Id::new("export snapshots")).show(ctx, |ui| {
            ui.heading(tr("Export Snapshots"));
            let label = ui.label(if self.rows.len() == 1 {
                tr("Filename")
            } else {
                tr("Folder name")
            });
            ui.text_edit_singleline(&mut self.name)
                .labelled_by(label.id);
            ui.label(tr("Format"));
            for format in SnapshotExportFormat::ALL {
                ui.radio_value(&mut self.format, format, tr(format.label()));
            }
            ui.horizontal(|ui| {
                if ui.button(tr("Cancel")).clicked() {
                    Some(false)
                } else if ui
                    .add_enabled(
                        !self.name.trim().is_empty(),
                        egui::Button::new(tr("Choose Destination…")),
                    )
                    .clicked()
                {
                    Some(true)
                } else {
                    None
                }
            })
            .inner
        });
        modal
            .inner
            .or_else(|| modal.should_close().then_some(false))
    }

    fn destination(&self) -> Option<PathBuf> {
        let dialog = rfd::FileDialog::new();
        if self.rows.len() == 1 {
            dialog
                .set_title(tr("Save Snapshot"))
                .add_filter(self.format.label(), &[self.format.extension()])
                .set_file_name(self.format.filename(&self.name))
                .save_file()
        } else {
            dialog
                .set_title(tr("Save Snapshots in a New Folder"))
                .set_file_name(&self.name)
                .save_file()
        }
    }
}

impl Manager {
    fn draw_prompt(&mut self, ctx: &egui::Context) -> Option<Action> {
        let mut prompt = self.prompt.take()?;
        let (action, finished) = match &mut prompt {
            Prompt::Delete(rows) => {
                let modal = egui::Modal::new(egui::Id::new("delete snapshots")).show(ctx, |ui| {
                    ui.heading(tr("Delete Snapshots?"));
                    ui.label(tr("Delete {count} selected snapshot(s)?").replace("{count}", &rows.len().to_string()));
                    ui.horizontal(|ui| {
                        (ui.button(tr("Cancel")).clicked(), ui.button(tr("Delete")).clicked())
                    })
                    .inner
                });
                let (cancel, delete) = modal.inner;
                (
                    delete.then(|| Action::Delete(std::mem::take(rows))),
                    cancel || delete || modal.should_close(),
                )
            }
            Prompt::Rollback(row) => {
                let action = snapshot_comparison::rollback_prompt(ctx)
                    .map(|decision| Action::Rollback(*row, decision));
                let finished = action.is_some();
                (action, finished)
            }
            Prompt::Export(export) => match export.prompt(ctx) {
                Some(true) => {
                    let Prompt::Export(export) = prompt else {
                        unreachable!()
                    };
                    return Some(Action::Export(export));
                }
                Some(false) => (None, true),
                None => (None, false),
            },
            Prompt::Error(error) => {
                let modal =
                    egui::Modal::new(egui::Id::new("snapshots manager error")).show(ctx, |ui| {
                        ui.heading(tr("Snapshots Manager"));
                        ui.label(error.as_str());
                        ui.button(tr("OK")).clicked()
                    });
                (None, modal.inner || modal.should_close())
            }
        };
        if !finished {
            self.prompt = Some(prompt);
        }
        action
    }

    fn snapshots(&self) -> Vec<Row> {
        self.selected
            .iter()
            .copied()
            .filter(|row| row.snapshot.is_some())
            .collect()
    }

    fn panel(&mut self, ui: &mut Ui, project: &Project) -> Vec<Action> {
        let mut actions = Vec::new();
        ui.add_enabled_ui(self.prompt.is_none(), |ui| {
            let search_focused = ui
                .horizontal(|ui| {
                    let search = ui.add(
                        egui::TextEdit::singleline(&mut self.query).hint_text(tr("Search snapshots")),
                    );
                    let refresh = ui.button(tr("Refresh")).clicked();
                    if search.changed() || refresh {
                        self.refresh(project);
                    }
                    search.has_focus()
                })
                .inner;
            ui.separator();
            if self.rename.is_none() && !search_focused {
                self.list_shortcuts(ui, project);
            }

            let content_height = (ui.available_height() - 44.0).max(110.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), content_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_max_height(content_height);
                    let list_width = (ui.available_width() * 0.41).min(330.0);
                    egui::Panel::left("snapshot list")
                        .default_size(list_width)
                        .min_size(155.0)
                        .resizable(true)
                        .show_inside(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if self.rows.is_empty() {
                                        ui.label(if self.query.trim().is_empty() {
                                            tr("No snapshots.")
                                        } else {
                                            tr("No matching snapshots.")
                                        });
                                    }
                                    for index in 0..self.rows.len() {
                                        let row = self.rows[index];
                                        if let Some(action) =
                                            ui.push_id(row, |ui| self.row(ui, row, project)).inner
                                        {
                                            actions.push(action);
                                        }
                                    }
                                });
                        });
                    egui::CentralPanel::default().show_inside(ui, |ui| {
                        self.comparison.original_button(ui);
                        if !self.comparison.comparison_preview(ui) {
                            if let Some(snapshot) = self
                                .selected
                                .iter()
                                .rev()
                                .find_map(|row| row.saved(project))
                            {
                                ui.strong(snapshot_label(snapshot));
                                ui.separator();
                                snapshot_comparison::original_preview(ui, snapshot);
                            } else {
                                ui.label(tr("Select a snapshot to preview."));
                            }
                        }
                    });
                },
            );
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let document = compare_document(&self.selected).and_then(|id| project.get(id));
                if ui
                    .add_enabled(document.is_some(), egui::Button::new(tr("Compare")))
                    .clicked()
                    && let Some(item) = document
                {
                    self.comparison.compare(item);
                    if let Some(error) = self.comparison.take_error() {
                        self.prompt = Some(Prompt::Error(error));
                    }
                }
                if ui
                    .add_enabled(
                        document.is_some() && self.selected.len() == 1,
                        egui::Button::new(tr("Roll Back…")),
                    )
                    .clicked()
                    && let Some(&row) = self.selected.first()
                {
                    self.prompt = Some(Prompt::Rollback(row));
                }
                if ui
                    .add_enabled(
                        !self.selected.is_empty(),
                        egui::Button::new(tr("Reveal in Binder")),
                    )
                    .clicked()
                    && let Some(row) = self.selected.last()
                {
                    actions.push(Action::Reveal(row.document));
                }
                let saves = self.snapshots();
                if ui
                    .add_enabled(!saves.is_empty(), egui::Button::new(tr("Export…")))
                    .clicked()
                {
                    self.prompt = Some(Prompt::Export(Export {
                        name: if let [row] = saves.as_slice() {
                            row.saved(project).map_or("Snapshot", snapshot_label).into()
                        } else {
                            "Snapshots".into()
                        },
                        rows: saves.clone(),
                        format: SnapshotExportFormat::default(),
                    }));
                }
                if ui
                    .add_enabled(!saves.is_empty(), egui::Button::new(tr("Delete…")))
                    .clicked()
                {
                    self.prompt = Some(Prompt::Delete(saves));
                }
            });
        });
        if let Some(action) = self.draw_prompt(ui.ctx()) {
            actions.push(action);
        }
        actions
    }

    fn list_shortcuts(&mut self, ui: &Ui, project: &Project) {
        let consume = |modifiers, key| super::script_view::consume_exact(ui, modifiers, key);
        if consume(Modifiers::COMMAND, Key::A) {
            self.update_selection(self.rows.clone());
        }
        if (consume(Modifiers::COMMAND, Key::Backspace) || consume(Modifiers::COMMAND, Key::Delete))
            && !self.snapshots().is_empty()
        {
            self.prompt = Some(Prompt::Delete(self.snapshots()));
        }
        if consume(Modifiers::NONE, Key::Escape)
            && let [row] = self.selected.as_slice()
        {
            self.begin_rename(*row, project);
        }
    }

    fn row(&mut self, ui: &mut Ui, row: Row, project: &Project) -> Option<Action> {
        let item = project.get(row.document)?;
        let saved = row.saved(project);
        if let Some((id, name, initial_focus)) = self.rename.as_mut()
            && *id == row
        {
            let response = ui.text_edit_singleline(name);
            if std::mem::take(initial_focus) {
                response.request_focus();
            } else if response.lost_focus() || response.clicked_elsewhere() {
                return self
                    .rename
                    .take()
                    .map(|(row, name, _)| Action::Rename(row, name));
            }
            return None;
        }
        if row.snapshot.is_some() && saved.is_none() {
            return None;
        }
        let label = if let Some(snapshot) = saved {
            egui::RichText::new(format!(
                "    {}    {}",
                snapshot_label(snapshot),
                date(snapshot)
            ))
        } else {
            egui::RichText::new(&item.title).strong()
        };
        let response = ui.selectable_label(self.selected.contains(&row), label);
        if response.clicked() {
            let modifiers = ui.input(|input| input.modifiers);
            self.click(row, modifiers);
            if response.double_clicked() && !modifiers.any() {
                self.begin_rename(row, project);
            }
        }
        if response.secondary_clicked() && !self.selected.contains(&row) {
            self.click(row, Modifiers::NONE);
        }
        let mut action = None;
        response.context_menu(|ui| {
            if ui.button(tr("Reveal in Binder")).clicked() {
                action = Some(Action::Reveal(row.document));
                ui.close();
            }
            let saves = self.snapshots();
            if ui
                .add_enabled(!saves.is_empty(), egui::Button::new(tr("Delete…")))
                .clicked()
            {
                self.prompt = Some(Prompt::Delete(saves));
                ui.close();
            }
        });
        action
    }
}

fn snapshot_label(saved: &Snapshot) -> &str {
    if saved.title.is_empty() {
        "Untitled Snapshot"
    } else {
        &saved.title
    }
}

impl Workspace {
    pub(super) fn draw_snapshots_manager(&mut self, ctx: &egui::Context) {
        if !self.snapshots_manager.open {
            return;
        }
        let viewport = egui::ViewportId::from_hash_of(("snapshots manager", ctx.viewport_id()));
        let builder = egui::ViewportBuilder::default()
            .with_title("Snapshots Manager")
            .with_inner_size([850.0, 550.0])
            .with_min_inner_size([570.0, 300.0]);
        let manager = &mut self.snapshots_manager;
        let project = &self.project;
        manager
            .comparison
            .sync_levels(project.snapshot_comparison_levels);
        let mut actions = Vec::new();
        ctx.show_viewport_immediate(viewport, builder, |ui, class| {
            let focused = ui.input(|input| input.viewport().focused.unwrap_or(input.focused));
            if class == egui::ViewportClass::EmbeddedWindow {
                manager.refresh_on_focus(focused, project);
                let mut open = manager.open;
                egui::Window::new(tr("Snapshots Manager")).id(egui::Id::new("Snapshots Manager"))
                    .default_size([700.0, 475.0])
                    .open(&mut open)
                    .show(ui.ctx(), |ui| actions = manager.panel(ui, project));
                manager.open = open;
            } else {
                if ui.input(|input| input.viewport().close_requested()) {
                    manager.open = false;
                    return;
                }
                if manager.focus_requested {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                manager.refresh_on_focus(focused, project);
                egui::CentralPanel::default()
                    .show_inside(ui, |ui| actions = manager.panel(ui, project));
            }
        });
        let levels = manager.comparison.levels();
        if !manager.open {
            *manager = Manager::default();
        }
        if self.project.snapshot_comparison_levels != levels {
            self.project.snapshot_comparison_levels = levels;
            self.edited();
        }
        if !actions.is_empty() {
            ctx.request_repaint();
        }
        for action in actions {
            match action {
                Action::Reveal(document) => self.reveal_in_binder(document),
                Action::Rename(row, name) => {
                    if rename_snapshot(&mut self.project, row, name) {
                        self.edited();
                        self.snapshots_manager.refresh(&self.project);
                    }
                }
                Action::Delete(rows) => {
                    if delete_snapshots(&mut self.project, &rows) {
                        self.edited();
                        self.snapshots_manager.refresh(&self.project);
                    }
                }
                Action::Rollback(row, decision) => {
                    if !matches!(decision, Rollback::Cancel) {
                        if let Some(snapshot) = row.saved(&self.project) {
                            self.rollback_snapshot(ctx, row.document, snapshot.id, decision);
                            self.snapshots_manager.comparison.target(None);
                        } else {
                            self.snapshots_manager.prompt = Some(Prompt::Error(
                                "The selected snapshot is unavailable.".into(),
                            ));
                        }
                        self.snapshots_manager.refresh(&self.project);
                    }
                }
                Action::Export(export) => {
                    if let Some(destination) = export.destination()
                        && let Err(error) = self.write_snapshot_export(&export, destination)
                    {
                        self.snapshots_manager.prompt = Some(Prompt::Error(format!(
                            "Could not export snapshots. {error}"
                        )));
                    }
                }
            }
        }
    }

    fn write_snapshot_export(&self, export: &Export, destination: PathBuf) -> io::Result<()> {
        let snapshots: Vec<_> = export
            .rows
            .iter()
            .map(|row| {
                row.saved(&self.project).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        "A selected snapshot is unavailable.",
                    )
                })
            })
            .collect::<io::Result<_>>()?;
        interchange::export_snapshots(
            &self.project,
            &snapshots,
            export.format,
            self.preferences.revisions,
            &destination,
        )
    }
}

fn rename_snapshot(project: &mut Project, row: Row, name: String) -> bool {
    if let Some(item) = project.get_mut(row.document)
        && let Some(snapshot) = item
            .text_snapshots
            .iter_mut()
            .find(|saved| Some(saved.id) == row.snapshot)
        && snapshot.title != name
    {
        snapshot.title = name;
        return true;
    }
    false
}

fn delete_snapshots(project: &mut Project, rows: &[Row]) -> bool {
    let mut changed = false;
    for row in rows {
        if let Some(id) = row.snapshot
            && let Some(item) = project.get_mut(row.document)
        {
            let original_count = item.text_snapshots.len();
            item.text_snapshots.retain(|saved| saved.id != id);
            changed |= item.text_snapshots.len() != original_count;
        }
    }
    changed
}

#[cfg(test)]
mod tests;
