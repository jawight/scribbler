use crate::ToolbarIcon;
use std::path::Path;

use eframe::egui::{self, Key, Modifiers};
use scribbler::{
    organization::{Bookmark, ReferenceTarget, local_bookmark_file},
    project::{Item, Kind, Project},
};
use uuid::Uuid;

use super::{
    Workspace,
    document_bookmarks::{BookmarkDrag, BookmarkDrop},
    external_title, panel_eligible,
};

pub(super) const NEW_TITLE: &str = "Untitled Text";

#[derive(Default)]
pub(super) struct Sidebar {
    selected: Option<Vec<Uuid>>,
    rename: Option<(Uuid, String, bool)>,
    add: Option<Add>,
    scroll_to: Option<Uuid>,
    focused: bool,
}

enum Add {
    Document { folder: Uuid, skip_prompt: bool },
    Internal(Option<Uuid>),
    External { address: String, title: String },
}

pub(super) enum Change {
    Show(Bookmark, bool),
    Clear,
}

#[derive(Clone, Copy)]
enum Action {
    Create,
    Rename,
    Delete,
    AddInternal,
    AddExternal,
    AddFile,
    AskEveryTime,
}

pub(super) fn rows(project: &Project) -> impl Iterator<Item = &Bookmark> {
    project
        .organization_state
        .iter()
        .flat_map(|organization| organization.bookmarks_for(None))
}

fn title(project: &Project, row: &Bookmark) -> String {
    match &row.target {
        ReferenceTarget::Item(id) if row.title.is_empty() => project
            .get(*id)
            .map_or_else(|| "Unresolved Link".to_owned(), |item| item.title.clone()),
        ReferenceTarget::Item(_) => row.title.clone(),
        ReferenceTarget::External(address) => external_title(&row.title, address),
    }
}

pub(super) fn resolved(project: &Project, row: &Bookmark) -> bool {
    match &row.target {
        ReferenceTarget::Item(id) => panel_eligible(project, *id),
        ReferenceTarget::External(address) => {
            local_bookmark_file(address).is_some() || row.target.validate().is_ok()
        }
    }
}

fn folders(project: &Project) -> impl Iterator<Item = &Item> {
    crate::walk(&project.items)
        .into_iter()
        .filter(|item| matches!(item.kind, Kind::Draft | Kind::Research | Kind::Folder))
}

fn destination(project: &Project, folder: Option<Uuid>) -> Option<Uuid> {
    folder
        .filter(|id| folders(project).any(|item| item.id == *id))
        .or_else(|| {
            project
                .items
                .iter()
                .find(|item| item.kind == Kind::Research)
                .map(|item| item.id)
        })
}

fn create(
    project: &mut Project,
    folder: Uuid,
    after: Option<&Bookmark>,
    preference: Option<(Uuid, bool)>,
) -> Option<Bookmark> {
    let item = Item::new(NEW_TITLE, Kind::Text);
    let id = item.id;
    let folder_item = project.get(folder)?;
    let sibling = after.and_then(|row| match row.target {
        ReferenceTarget::Item(id)
            if crate::walk(&folder_item.children)
                .iter()
                .any(|item| item.id == id) =>
        {
            Some(id)
        }
        _ => None,
    });
    if let Some(sibling) = sibling {
        project.add_after(item, sibling)?;
    } else if !project.insert(item, folder, None) {
        return None;
    }
    let position = after
        .and_then(|row| rows(project).position(|entry| entry.id == row.id))
        .map(|index| index + 1);
    let row = insert(
        project,
        String::new(),
        ReferenceTarget::Item(id),
        position,
        Vec::new(),
    )?;
    if let Some((folder, skip_prompt)) = preference {
        let organization = project.organization_state.as_mut().expect("new bookmark");
        organization.project_bookmark_folder = Some(folder);
        organization.skip_project_bookmark_folder_prompt = skip_prompt;
    }
    Some(row)
}

fn insert(
    project: &mut Project,
    title: String,
    target: ReferenceTarget,
    position: Option<usize>,
    formatting: Vec<scribbler::rich_text::FormatSpan>,
) -> Option<Bookmark> {
    if rows(project).any(|row| row.target == target)
        || (target.validate().is_err()
            && !matches!(&target, ReferenceTarget::External(address) if local_bookmark_file(address).is_some()))
    {
        return None;
    }
    let organization = project
        .organization_state
        .get_or_insert_with(Default::default);
    let id = organization.add_bookmark(None, title, target).ok()?;
    organization.set_bookmark_title_formatting(id, formatting);
    if let Some(position) = position {
        let _ = organization.move_bookmark(id, position);
    }
    organization
        .bookmarks_for(None)
        .find(|row| row.id == id)
        .cloned()
}

fn file_bookmark(path: &Path) -> Option<(String, ReferenceTarget)> {
    let url = url::Url::from_file_path(path).ok()?;
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    Some((name.into_owned(), ReferenceTarget::External(url.into())))
}

fn link_bookmark(address: String, title: String) -> (String, ReferenceTarget) {
    let title = if title.trim().is_empty() {
        "Link".to_owned()
    } else {
        title
    };
    (title, ReferenceTarget::External(address))
}

fn changed(ui: &egui::Ui, workspace: &mut Workspace) {
    workspace.edited();
    ui.ctx().request_repaint();
    ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
}

impl Sidebar {
    pub(super) fn select(&mut self, id: Uuid) {
        self.selected = Some(vec![id]);
    }

    fn selected_row(&self, project: &Project) -> Option<Bookmark> {
        let [id] = self.selected.as_deref()? else {
            return None;
        };
        rows(project).find(|row| row.id == *id).cloned()
    }

    fn reveal(&mut self, row: Bookmark, title_focus: bool) -> Change {
        self.select(row.id);
        self.scroll_to = Some(row.id);
        Change::Show(row, title_focus)
    }

    fn remove(&mut self, project: &mut Project) -> Option<Change> {
        let selected = self.selected.as_mut()?;
        let organization = project.organization_state.as_mut()?;
        let first = organization
            .bookmarks_for(None)
            .position(|row| selected.contains(&row.id))?;
        for id in selected.drain(..) {
            organization.remove_bookmark(id);
        }
        let mut remaining = rows(project);
        let next = remaining.nth(first).or_else(|| rows(project).last());
        self.rename = None;
        match next {
            Some(row) => {
                selected.push(row.id);
                resolved(project, row).then(|| Change::Show(row.clone(), false))
            }
            None => Some(Change::Clear),
        }
    }

    fn start_rename(&mut self, project: &Project) {
        if let Some(row) = self.selected_row(project) {
            self.rename = Some((row.id, title(project, &row), true));
        } else {
            crate::beep();
        }
    }

    fn submit_rename(&mut self, ui: &egui::Ui, workspace: &mut Workspace) {
        let Some((id, name, _)) = self.rename.take() else {
            return;
        };
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let target = rows(&workspace.project)
            .find(|row| row.id == id)
            .map(|row| row.target.clone());
        match target {
            Some(ReferenceTarget::Item(item)) if workspace.project.get(item).is_some() => {
                workspace.commit_reference_title(item, name.to_owned());
                if let Some(organization) = workspace.project.organization_state.as_mut()
                    && organization.rename_bookmark(id, String::new())
                {
                    changed(ui, workspace);
                }
                ui.ctx().request_repaint();
                ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
            }
            Some(ReferenceTarget::External(_))
                if workspace
                    .project
                    .organization_state
                    .as_mut()
                    .is_some_and(|organization| {
                        organization.rename_bookmark(id, name.to_owned())
                    }) =>
            {
                changed(ui, workspace);
            }
            _ => {}
        }
    }

    fn menu(&self, ui: &mut egui::Ui, project: &Project) -> Option<Action> {
        let count = self.selected.as_ref().map_or(0, Vec::len);
        let rename = match self.selected_row(project).map(|row| row.target) {
            Some(ReferenceTarget::External(_)) => "Edit Bookmark",
            _ => "Rename Document",
        };
        let delete = if count > 1 {
            "Delete Selected Bookmarks"
        } else {
            "Delete Selected Bookmark"
        };
        let skip = project
            .organization_state
            .as_ref()
            .is_some_and(|organization| organization.skip_project_bookmark_folder_prompt);
        let actions = [
            (rename, true, Action::Rename),
            (delete, count > 0, Action::Delete),
            (
                "Add Internal Bookmark",
                crate::walk(&project.items)
                    .iter()
                    .any(|item| panel_eligible(project, item.id)),
                Action::AddInternal,
            ),
            ("Add External Bookmark", true, Action::AddExternal),
            ("Add External File Bookmark…", true, Action::AddFile),
            ("Ask Every Time", skip, Action::AskEveryTime),
        ];
        for (label, enabled, action) in actions {
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                ui.close();
                return Some(action);
            }
        }
        None
    }

    fn action(
        &mut self,
        ui: &egui::Ui,
        workspace: &mut Workspace,
        action: Action,
    ) -> Option<Change> {
        let project = &mut workspace.project;
        let after = self.selected_row(project);
        match action {
            Action::Create => {
                let preferences = project.organization_state.as_ref();
                let folder = destination(
                    project,
                    preferences.and_then(|org| org.project_bookmark_folder),
                )?;
                if preferences.is_some_and(|org| org.skip_project_bookmark_folder_prompt) {
                    let row = create(project, folder, after.as_ref(), None)?;
                    changed(ui, workspace);
                    return Some(self.reveal(row, true));
                }
                self.add = Some(Add::Document {
                    folder,
                    skip_prompt: false,
                });
            }
            Action::Rename => self.start_rename(project),
            Action::Delete => {
                if self
                    .selected
                    .as_ref()
                    .is_some_and(|selection| !selection.is_empty())
                {
                    let change = self.remove(project);
                    changed(ui, workspace);
                    return change;
                }
            }
            Action::AddInternal => self.add = Some(Add::Internal(None)),
            Action::AddExternal => {
                self.add = Some(Add::External {
                    address: String::new(),
                    title: String::new(),
                })
            }
            Action::AddFile => {
                let (title, target) = file_bookmark(&rfd::FileDialog::new().pick_file()?)?;
                return self.add_entries(ui, workspace, None, [(title, target, Vec::new())]);
            }
            Action::AskEveryTime => {
                if let Some(org) = &mut project.organization_state {
                    org.skip_project_bookmark_folder_prompt = false;
                    changed(ui, workspace);
                }
            }
        }
        None
    }

    fn dialog(&mut self, ui: &egui::Ui, workspace: &mut Workspace) -> Option<Change> {
        let add = self.add.as_mut()?;
        let modal =
            egui::Modal::new(ui.id().with("project bookmark action")).show(ui.ctx(), |ui| {
                let enabled = match add {
                    Add::Document {
                        folder,
                        skip_prompt,
                    } => {
                        ui.heading("Choose a Destination Folder");
                        egui::ComboBox::from_id_salt("bookmark folder")
                            .selected_text(
                                workspace
                                    .project
                                    .get(*folder)
                                    .map_or("Research", |item| &item.title),
                            )
                            .show_ui(ui, |ui| {
                                for item in folders(&workspace.project) {
                                    ui.selectable_value(folder, item.id, &item.title);
                                }
                            });
                        ui.checkbox(skip_prompt, "Do not ask again");
                        true
                    }
                    Add::Internal(id) => {
                        ui.heading("Add Internal Bookmark");
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                for item in crate::walk(&workspace.project.items)
                                    .into_iter()
                                    .filter(|item| panel_eligible(&workspace.project, item.id))
                                {
                                    ui.selectable_value(id, Some(item.id), &item.title);
                                }
                            });
                        id.is_some()
                    }
                    Add::External { address, title } => {
                        ui.heading("Add External Bookmark");
                        ui.label("Address");
                        ui.text_edit_singleline(address);
                        ui.label("Title");
                        ui.text_edit_singleline(title);
                        ReferenceTarget::External(address.trim().to_owned())
                            .validate()
                            .is_ok()
                    }
                };
                ui.horizontal(|ui| {
                    (
                        ui.button("Cancel").clicked(),
                        ui.add_enabled(enabled, egui::Button::new("Add")).clicked(),
                    )
                })
                .inner
            });
        if modal.inner.0 || modal.should_close() {
            self.add = None;
        } else if modal.inner.1 {
            return match self.add.take()? {
                Add::Document {
                    folder,
                    skip_prompt,
                } => {
                    let project = &mut workspace.project;
                    let folder = destination(project, Some(folder))?;
                    let after = self.selected_row(project);
                    let row = create(project, folder, after.as_ref(), Some((folder, skip_prompt)))?;
                    changed(ui, workspace);
                    Some(self.reveal(row, true))
                }
                Add::Internal(Some(id)) => {
                    workspace.project.get(id)?;
                    self.add_entries(
                        ui,
                        workspace,
                        None,
                        [(String::new(), ReferenceTarget::Item(id), Vec::new())],
                    )
                }
                Add::External { address, title } => {
                    let (title, target) = link_bookmark(address.trim().to_owned(), title);
                    self.add_entries(ui, workspace, None, [(title, target, Vec::new())])
                }
                Add::Internal(None) => None,
            };
        }
        None
    }

    fn add_entries(
        &mut self,
        ui: &egui::Ui,
        workspace: &mut Workspace,
        position: Option<usize>,
        entries: impl IntoIterator<
            Item = (
                String,
                ReferenceTarget,
                Vec<scribbler::rich_text::FormatSpan>,
            ),
        >,
    ) -> Option<Change> {
        let mut ids = Vec::new();
        let mut first = None;
        for (title, target, formatting) in entries {
            if let Some(row) = insert(
                &mut workspace.project,
                title,
                target,
                position.map(|index| index + ids.len()),
                formatting,
            ) {
                ids.push(row.id);
                if first.is_none() {
                    first = Some(row);
                }
            }
        }
        let row = first?;
        changed(ui, workspace);
        self.selected = Some(ids);
        self.scroll_to = Some(row.id);
        resolved(&workspace.project, &row).then_some(Change::Show(row, false))
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        initial: Option<Uuid>,
        native_drop: Option<&(egui::Pos2, BookmarkDrop)>,
        native_drag: bool,
    ) -> Option<Change> {
        let rows: Vec<_> = rows(&workspace.project).cloned().collect();
        self.selected
            .get_or_insert_with(|| initial.into_iter().collect())
            .retain(|id| rows.iter().any(|row| row.id == *id));
        if self
            .rename
            .as_ref()
            .is_some_and(|(id, _, _)| !rows.iter().any(|row| row.id == *id))
        {
            self.rename = None;
        }
        if ui.input(|input| {
            input.key_pressed(Key::Tab)
                || input.pointer.any_pressed()
                    && input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| !ui.max_rect().contains(pos))
        }) {
            self.focused = false;
        }
        let mut action = if ui.is_enabled()
            && self.focused
            && self.rename.is_none()
            && self.add.is_none()
            && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Delete))
        {
            Some(Action::Delete)
        } else {
            None
        };
        let mut change = None;
        ui.strong("Project Bookmarks");
        let mut positions = Vec::new();
        let scroll = egui::ScrollArea::vertical()
            .id_salt("reference bookmarks")
            .auto_shrink([false, false])
            .max_height(
                (ui.available_height()
                    - ui.spacing().interact_size.y
                    - 2.0 * ui.spacing().item_spacing.y)
                    .max(0.0),
            )
            .show(ui, |ui| {
                for row in &rows {
                    let id = row.id;
                    let response = ui
                        .push_id(id, |ui| {
                            if let Some((_, name, focus)) =
                                self.rename.as_mut().filter(|draft| draft.0 == id)
                            {
                                let edit_id = ui.id().with("rename project bookmark");
                                let enter = ui.memory(|memory| memory.has_focus(edit_id))
                                    && ui.input(|input| input.key_pressed(Key::Enter));
                                let escape = ui.input_mut(|input| {
                                    input.consume_key(Modifiers::NONE, Key::Escape)
                                });
                                let response = ui.add(egui::TextEdit::singleline(name).id(edit_id));
                                if std::mem::take(focus) {
                                    response.request_focus();
                                }
                                if escape {
                                    response.surrender_focus();
                                    self.rename = None;
                                } else if enter || response.lost_focus() {
                                    response.surrender_focus();
                                    self.submit_rename(ui, workspace);
                                }
                                return response;
                            }

                            let title = title(&workspace.project, row);
                            let selected = self.selected.as_mut().expect("initialized selection");
                            let is_selected = selected.contains(&id);
                            let button = egui::Button::selectable(is_selected, &title)
                                .truncate()
                                .sense(egui::Sense::click_and_drag());
                            let response = ui.add_sized(
                                [ui.available_width(), ui.spacing().interact_size.y],
                                button,
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    ui.is_enabled(),
                                    is_selected,
                                    &title,
                                )
                            });
                            if response.clicked() {
                                self.focused = true;
                                if ui
                                    .input(|input| input.modifiers.command || input.modifiers.shift)
                                {
                                    if is_selected {
                                        selected.retain(|&entry| entry != id);
                                    } else {
                                        selected.push(id);
                                    }
                                } else {
                                    selected.clear();
                                    selected.push(id);
                                    if resolved(&workspace.project, row) {
                                        change = Some(Change::Show(row.clone(), false));
                                    }
                                }
                                if response.double_clicked() {
                                    self.start_rename(&workspace.project);
                                }
                            }
                            if response.secondary_clicked() {
                                self.focused = true;
                                if !is_selected {
                                    self.select(id);
                                    if resolved(&workspace.project, row) {
                                        change = Some(Change::Show(row.clone(), false));
                                    }
                                }
                            }
                            response.dnd_set_drag_payload(BookmarkDrag {
                                project: workspace.project.id,
                                owner: ui.ctx().parent_viewport_id(),
                                row: row.clone(),
                            });
                            response.context_menu(|ui| {
                                action = self.menu(ui, &workspace.project).or(action)
                            });
                            response
                        })
                        .inner;
                    positions.push(response.rect.center().y);
                    if self.scroll_to == Some(id) {
                        response.scroll_to_me(None);
                        self.scroll_to = None;
                    }
                }
            });
        ui.horizontal(|ui| {
            if ToolbarIcon::Plus.action(ui, "Create Bookmarked Document", true)
                .clicked()
            {
                action = Some(Action::Create);
            }
            let selected = self.selected.as_ref().is_some_and(|ids| !ids.is_empty());
            if ui
                .add_enabled(selected, egui::Button::new("−"))
                .on_hover_text("Remove Bookmark")
                .clicked()
            {
                action = Some(Action::Delete);
            }
            let menu = ui.button("⋯").on_hover_text("Bookmark Actions");
            menu.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    "Bookmark Actions",
                )
            });
            if let Some(result) =
                egui::Popup::menu(&menu).show(|ui| self.menu(ui, &workspace.project))
            {
                action = result.inner.or(action);
            }
        });
        if ui.is_enabled() {
            change = action
                .and_then(|action| self.action(ui, workspace, action))
                .or(change);
            change = self.dialog(ui, workspace).or(change);
            change = self
                .accept_drops(
                    ui,
                    workspace,
                    scroll.inner_rect,
                    &positions,
                    native_drop,
                    native_drag,
                )
                .or(change);
        }
        change
    }

    fn accept_drops(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        rect: egui::Rect,
        positions: &[f32],
        native_drop: Option<&(egui::Pos2, BookmarkDrop)>,
        native_drag: bool,
    ) -> Option<Change> {
        let position = |point: egui::Pos2| positions.partition_point(|y| *y < point.y);
        let pointer = ui.input(|input| input.pointer.interact_pos());
        let local_drop = (!native_drag && ui.input(|input| input.pointer.any_released()))
            .then(|| pointer.filter(|point| rect.contains(*point)))
            .flatten()
            .and_then(|point| {
                let payload = BookmarkDrop::current(ui.ctx())?;
                egui::DragAndDrop::clear_payload(ui.ctx());
                Some((point, payload))
            });
        if let Some((point, payload)) = native_drop
            .or(local_drop.as_ref())
            .filter(|(point, _)| rect.contains(*point))
        {
            let index = position(*point);
            match payload {
                BookmarkDrop::Bookmark(payload)
                    if payload.project == workspace.project.id
                        && payload.owner == ui.ctx().parent_viewport_id() =>
                {
                    let row = &payload.row;
                    let old = rows(&workspace.project).position(|entry| entry.id == row.id);
                    if let Some(old) = old {
                        let index = index - usize::from(old < index);
                        if old != index
                            && workspace.project.organization_state.as_mut().is_some_and(
                                |organization| organization.move_bookmark(row.id, index).is_ok(),
                            )
                        {
                            changed(ui, workspace);
                        }
                        return None;
                    }
                    return self.add_entries(
                        ui,
                        workspace,
                        Some(index),
                        [(
                            row.title.clone(),
                            row.target.clone(),
                            row.title_formatting.clone(),
                        )],
                    );
                }
                BookmarkDrop::Items(payload) if payload.source == ui.ctx().parent_viewport_id() => {
                    let entries: Vec<_> = payload
                        .ids
                        .iter()
                        .filter(|id| panel_eligible(&workspace.project, **id))
                        .filter_map(|id| workspace.project.get(*id))
                        .map(|item| (String::new(), ReferenceTarget::Item(item.id), Vec::new()))
                        .collect();
                    return self.add_entries(ui, workspace, Some(index), entries);
                }
                _ => {}
            }
        }
        #[cfg(target_os = "macos")]
        if let Some((point, address, title)) =
            crate::copyholders::external::macos::take_bookmark_url(ui.ctx(), rect)
        {
            let (title, target) = link_bookmark(address, title);
            return self.add_entries(
                ui,
                workspace,
                Some(position(point)),
                [(title, target, Vec::new())],
            );
        }
        let files = ui.input(|input| input.raw.dropped_files.clone());
        if files.is_empty() {
            return None;
        }
        let pointer = pointer.filter(|point| rect.contains(*point)).or_else(|| {
            crate::project_windows::NativePointer::read()
                .and_then(|pointer| pointer.position_in_owner(ui.ctx()))
                .filter(|point| rect.contains(*point))
        })?;
        let entries = files
            .iter()
            .filter_map(|file| {
                if let Some(path) = file.path.as_deref() {
                    return file_bookmark(path);
                }
                if file.mime != "text/uri-list" {
                    return None;
                }
                let data = std::str::from_utf8(file.bytes.as_deref()?).ok()?;
                let address = data
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty() && !line.starts_with('#'))?;
                Some(link_bookmark(address.to_owned(), file.name.clone()))
            })
            .map(|(title, target)| (title, target, Vec::new()));
        self.add_entries(ui, workspace, Some(position(pointer)), entries)
    }
}

#[cfg(test)]
mod tests;
