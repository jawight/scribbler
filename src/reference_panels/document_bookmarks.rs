use std::path::Path;

use eframe::egui;
use scribbler::organization::{Bookmark, Organization, ReferenceTarget, local_bookmark_file};
use uuid::Uuid;

use super::{Workspace, panel_eligible};

#[derive(Default)]
pub(super) struct DocumentBookmarks {
    selected: Option<Uuid>,
    list_focused: bool,
    draft: Option<TitleDraft>,
    error: Option<OpenError>,
    pub(super) open_item: Option<Uuid>,
    pub(super) native_drop: Option<(egui::Pos2, BookmarkDrop)>,
    pub(super) native_drag: bool,
}

#[derive(Clone)]
pub(super) enum BookmarkDrop {
    Bookmark(std::sync::Arc<BookmarkDrag>),
    Items(std::sync::Arc<crate::BinderDrag>),
}

pub(crate) struct BookmarkDrag {
    pub(crate) project: Uuid,
    pub(crate) owner: egui::ViewportId,
    pub(crate) row: Bookmark,
}

impl BookmarkDrop {
    pub(super) fn current(ctx: &egui::Context) -> Option<Self> {
        egui::DragAndDrop::payload::<BookmarkDrag>(ctx)
            .map(Self::Bookmark)
            .or_else(|| egui::DragAndDrop::payload::<crate::BinderDrag>(ctx).map(Self::Items))
    }
}

struct TitleDraft {
    owner: Uuid,
    bookmark: Uuid,
    title: String,
    focus: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenError {
    pub(crate) title: &'static str,
    pub(crate) details: String,
}

impl DocumentBookmarks {
    pub(super) fn commit(&mut self, ctx: &egui::Context, workspace: &mut Workspace) {
        if let Some(draft) = self.draft.take()
            && let Some(organization) = &mut workspace.project.organization_state
            && organization.rename_bookmark(draft.bookmark, draft.title)
        {
            workspace.document_bookmarks_changed(ctx, draft.owner);
        }
    }

    pub(super) fn draw(&mut self, ui: &mut egui::Ui, workspace: &mut Workspace, owner: Uuid) {
        let rows = workspace
            .project
            .organization_state
            .iter()
            .flat_map(|organization| organization.bookmarks_for(Some(owner)))
            .cloned()
            .collect::<Vec<_>>();
        let selected = self
            .selected
            .and_then(|id| rows.iter().find(|bookmark| bookmark.id == id));
        let list_id = ui.id().with("document bookmark list");
        if ui.input(|input| input.key_pressed(egui::Key::Tab)) {
            self.list_focused = false;
        }
        let list_focused = self.list_focused && !rows.is_empty();
        if ui.is_enabled()
            && self.draft.is_none()
            && self.error.is_none()
            && let Some(row) = selected
            && list_focused
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Space))
        {
            self.quick_look(workspace, row);
        }

        let toolbar = ui.horizontal(|ui| {
            let menu = ui.menu_button("Bookmark Actions", |ui| {
                if ui
                    .add_enabled(selected.is_some(), egui::Button::new("Edit Title"))
                    .clicked()
                    && let Some(row) = selected
                {
                    self.start_edit(row);
                    ui.close();
                }
                if ui
                    .add_enabled(list_focused, egui::Button::new("Sort"))
                    .clicked()
                {
                    self.commit(ui.ctx(), workspace);
                    sort(ui, workspace, owner);
                    ui.close();
                }
            });
            if ui
                .add_enabled(selected.is_some(), egui::Button::new("−"))
                .on_hover_text("Remove Bookmark")
                .clicked()
                && let Some(row) = selected
                && let Some(organization) = &mut workspace.project.organization_state
                && organization.remove_bookmark(row.id)
            {
                self.selected = None;
                self.draft = None;
                workspace.document_bookmarks_changed(ui.ctx(), owner);
            }
            menu.inner.is_some()
        });

        let mut row_positions = Vec::new();
        let available = ui.available_rect_before_wrap();
        let scroll = egui::ScrollArea::vertical()
            .id_salt(list_id)
            .show(ui, |ui| {
                if rows.is_empty() {
                    ui.label("Drop documents or external files here to add bookmarks.");
                }
                for row in &rows {
                    let response = self.row(ui, workspace, list_id, row);
                    row_positions.push(response.rect.center().y);
                }
            });
        let target_rect = egui::Rect::from_min_max(
            egui::pos2(available.left(), scroll.inner_rect.top()),
            available.max,
        );
        if !toolbar.inner
            && ui.input(|input| {
                input.pointer.any_pressed()
                    && input.pointer.interact_pos().is_some_and(|pointer| {
                        !toolbar.response.rect.contains(pointer) && !target_rect.contains(pointer)
                    })
            })
        {
            self.list_focused = false;
        }
        if ui.is_enabled() {
            self.accept_drops(ui, workspace, owner, target_rect, &row_positions);
        }

        if let Some(error) = &self.error {
            let close =
                egui::Modal::new(ui.id().with("bookmark opening error")).show(ui.ctx(), |ui| {
                    ui.heading(error.title);
                    ui.label(&error.details);
                    ui.button("OK").clicked()
                });
            if close.inner || close.should_close() {
                self.error = None;
            }
        }
    }

    fn row(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        list_id: egui::Id,
        row: &Bookmark,
    ) -> egui::Response {
        let id = list_id.with(row.id);
        if let Some(draft) = self.draft.as_mut().filter(|draft| draft.bookmark == row.id) {
            let enter = ui.memory(|memory| memory.has_focus(id))
                && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let escape = ui.memory(|memory| memory.has_focus(id))
                && ui
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            let response = ui.add(
                egui::TextEdit::singleline(&mut draft.title)
                    .id(id)
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut draft.focus) {
                response.request_focus();
            } else if escape {
                response.surrender_focus();
                self.draft = None;
            } else if enter || response.lost_focus() || response.clicked_elsewhere() {
                self.commit(ui.ctx(), workspace);
            }
            return response;
        }

        let title = match &row.target {
            ReferenceTarget::Item(_) if row.title.is_empty() => "Untitled",
            ReferenceTarget::External(address) if row.title.is_empty() => address,
            _ => &row.title,
        };
        let response = ui
            .push_id(id, |ui| {
                ui.add_sized(
                    [ui.available_width(), ui.spacing().interact_size.y],
                    egui::Button::new(title)
                        .truncate()
                        .selected(self.selected == Some(row.id))
                        .sense(egui::Sense::click_and_drag()),
                )
            })
            .inner;
        if response.clicked() {
            self.commit(ui.ctx(), workspace);
            if response.double_clicked() && self.selected == Some(row.id) {
                match &row.target {
                    ReferenceTarget::Item(id) if panel_eligible(&workspace.project, *id) => {
                        self.open_item = Some(*id);
                    }
                    ReferenceTarget::Item(id) => {
                        self.error = Some(missing_item(row, *id));
                    }
                    ReferenceTarget::External(address) => {
                        self.error = open_external(address);
                    }
                }
            }
            self.selected = Some(row.id);
            self.list_focused = true;
            response.request_focus();
        }
        self.list_focused |= response.has_focus();
        response.dnd_set_drag_payload(BookmarkDrag {
            project: workspace.project.id,
            owner: ui.ctx().parent_viewport_id(),
            row: row.clone(),
        });
        response.context_menu(|ui| {
            self.selected = Some(row.id);
            if ui.button("Quick Look").clicked() {
                self.quick_look(workspace, row);
                ui.close();
            }
            if ui.button("Edit Title").clicked() {
                self.commit(ui.ctx(), workspace);
                self.start_edit(row);
                ui.close();
            }
        });
        response
    }

    fn quick_look(&mut self, workspace: &Workspace, row: &Bookmark) {
        match quick_look_target(&workspace.project, &row.target) {
            Some(QuickLookTarget::Item(id)) => self.open_item = Some(id),
            #[cfg(target_os = "macos")]
            Some(QuickLookTarget::File(path)) => {
                if crate::copyholders::external::macos::quick_look(&path).is_err() {
                    crate::beep();
                }
            }
            None => crate::beep(),
        }
    }

    fn start_edit(&mut self, row: &Bookmark) {
        if let Some(owner) = row.owner {
            self.draft = Some(TitleDraft {
                owner,
                bookmark: row.id,
                title: row.title.clone(),
                focus: true,
            });
        }
    }

    fn accept_drops(
        &mut self,
        ui: &egui::Ui,
        workspace: &mut Workspace,
        owner: Uuid,
        rect: egui::Rect,
        row_positions: &[f32],
    ) {
        let drop = ui.interact(
            rect,
            ui.id().with("bookmark drop zone"),
            egui::Sense::hover(),
        );
        let mut additions = Vec::new();
        let dropped = self.native_drop.take().or_else(|| {
            if self.native_drag || !drop.contains_pointer() {
                return None;
            }
            let point = ui.input(|input| {
                input
                    .pointer
                    .any_released()
                    .then(|| input.pointer.interact_pos())
                    .flatten()
            })?;
            let payload = BookmarkDrop::current(ui.ctx())?;
            egui::DragAndDrop::clear_payload(ui.ctx());
            Some((point, payload))
        });
        match dropped.filter(|(point, _)| rect.contains(*point)) {
            Some((point, BookmarkDrop::Bookmark(payload)))
                if payload.project == workspace.project.id && payload.row.owner == Some(owner) =>
            {
                let row = &payload.row;
                let mut position = row_positions.partition_point(|row_y| *row_y < point.y);
                if let Some(organization) = workspace.project.organization_state.as_mut() {
                    let old_position = organization
                        .bookmarks_for(Some(owner))
                        .position(|bookmark| bookmark.id == row.id);
                    if let Some(old_position) = old_position {
                        position -= usize::from(old_position < position);
                        if old_position != position
                            && organization.move_bookmark(row.id, position).is_ok()
                        {
                            workspace.document_bookmarks_changed(ui.ctx(), owner);
                        }
                    }
                }
            }
            Some((_, BookmarkDrop::Bookmark(payload)))
                if payload.project == workspace.project.id =>
            {
                let row = &payload.row;
                additions.push((
                    row.title.clone(),
                    row.target.clone(),
                    row.title_formatting.clone(),
                ));
            }
            Some((_, BookmarkDrop::Items(payload)))
                if payload.source == ui.ctx().parent_viewport_id() =>
            {
                for id in &payload.ids {
                    if let Some(item) = workspace.project.get(*id)
                        && panel_eligible(&workspace.project, *id)
                    {
                        additions.push((
                            item.title.clone(),
                            ReferenceTarget::Item(*id),
                            Vec::new(),
                        ));
                    }
                }
            }
            _ => {}
        }
        let files = ui.input(|input| input.raw.dropped_files.clone());
        if !files.is_empty()
            && (drop.contains_pointer()
                || crate::project_windows::NativePointer::read()
                    .and_then(|pointer| pointer.position_in_owner(ui.ctx()))
                    .is_some_and(|point| rect.contains(point)))
        {
            for file in files {
                if let Some(path) = file.path
                    && let Ok(url) = url::Url::from_file_path(&path)
                {
                    let title = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy();
                    additions.push((
                        title.into_owned(),
                        ReferenceTarget::External(url.into()),
                        Vec::new(),
                    ));
                }
            }
        }
        for (title, target, formatting) in additions {
            let organization = workspace
                .project
                .organization_state
                .get_or_insert_with(Organization::default);
            if let Ok(id) = organization.add_bookmark(Some(owner), title, target) {
                organization.set_bookmark_title_formatting(id, formatting);
                workspace.document_bookmarks_changed(ui.ctx(), owner);
            }
        }
    }
}

fn sort(ui: &egui::Ui, workspace: &mut Workspace, owner: Uuid) {
    let Some(organization) = &mut workspace.project.organization_state else {
        return;
    };
    let mut order = organization
        .bookmarks_for(Some(owner))
        .map(|row| (row.title.to_lowercase(), row.id))
        .collect::<Vec<_>>();
    if !order.is_sorted_by(|a, b| a.0 <= b.0) {
        order.sort_by(|a, b| a.0.cmp(&b.0));
        for (position, (_, id)) in order.into_iter().enumerate() {
            let _ = organization.move_bookmark(id, position);
        }
        workspace.document_bookmarks_changed(ui.ctx(), owner);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum QuickLookTarget {
    Item(Uuid),
    #[cfg(target_os = "macos")]
    File(std::path::PathBuf),
}

fn quick_look_target(
    project: &scribbler::project::Project,
    target: &ReferenceTarget,
) -> Option<QuickLookTarget> {
    match target {
        ReferenceTarget::Item(id) if panel_eligible(project, *id) => {
            Some(QuickLookTarget::Item(*id))
        }
        #[cfg(target_os = "macos")]
        ReferenceTarget::External(address) => local_bookmark_file(address)
            .filter(|path| path.is_file())
            .map(QuickLookTarget::File),
        _ => None,
    }
}

fn missing_item(row: &Bookmark, id: Uuid) -> OpenError {
    OpenError {
        title: "Bookmark not found.",
        details: format!(
            "“{}” points to a project item that is unavailable ({id}).",
            row.title
        ),
    }
}

pub(crate) fn open_external(address: &str) -> Option<OpenError> {
    open_external_with(address, system_open)
}

fn open_external_with(
    address: &str,
    opener: impl FnOnce(&Path) -> Result<(), String>,
) -> Option<OpenError> {
    if let Some(path) = local_bookmark_file(address) {
        let access = std::fs::metadata(&path).and_then(|metadata| {
            if metadata.is_file() {
                std::fs::File::open(&path).map(drop)
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Expected a regular file",
                ))
            }
        });
        if let Err(error) = access {
            return Some(OpenError {
                title: "Bookmark not found.",
                details: format!("{}: {error}", path.display()),
            });
        }
        return opener(&path).err().map(|details| OpenError {
            title: "Could not open bookmark file.",
            details,
        });
    }
    if ReferenceTarget::External(address.into())
        .validate()
        .is_err()
    {
        crate::beep();
        return None;
    }
    opener(Path::new(address)).err().map(|details| OpenError {
        title: "Could not open bookmark URL.",
        details: format!("{address}: {details}"),
    })
}

fn system_open(target: &Path) -> Result<(), String> {
    let command = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let result = std::process::Command::new(command)
        .arg(target)
        .output()
        .map_err(|error| error.to_string())?;
    if result.status.success() {
        Ok(())
    } else {
        let details = String::from_utf8_lossy(&result.stderr);
        Err(format!("{} {details}", result.status))
    }
}

#[cfg(test)]
mod tests;
