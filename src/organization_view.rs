use crate::ToolbarIcon;
use std::collections::{HashMap, HashSet};

use eframe::egui;
use scribbler::{
    organization::{CollectionKind, Organization, ReferenceTarget, local_bookmark_file},
    preferences::InspectorBookmarkSelections,
    project::Project,
    project_search,
    rich_text::{RevisionLevel, RevisionSettings, RichText},
};
use uuid::Uuid;

use super::{Workspace, copyholders::external::ExternalPreview, media_view::MediaViewer};

#[derive(Default, PartialEq)]
enum Tab {
    #[default]
    Collections,
    Keywords,
    Bookmarks,
}

#[derive(Clone, Copy, Default)]
enum KeywordSearch {
    #[default]
    Assigned,
    AllContent,
    Unassigned,
}

impl KeywordSearch {
    fn criteria(
        self,
        organization: &Organization,
        selection: &HashSet<Uuid>,
    ) -> Option<(String, project_search::SearchOptions)> {
        use project_search::{SearchField, SearchMatch, SearchOptions};

        let (query, field, invert_results) = match self {
            Self::Unassigned => ("*".into(), SearchField::Keywords, true),
            Self::Assigned | Self::AllContent => {
                let query = organization.keywords().iter()
                    .filter(|keyword| selection.contains(&keyword.id))
                    .map(|keyword| format!("\"{}\"", keyword.name.replace('"', " ")))
                    .collect::<Vec<_>>()
                    .join(" ");
                if query.is_empty() {
                    return None;
                }
                let field = match self {
                    Self::Assigned => SearchField::Keywords,
                    _ => SearchField::All,
                };
                (query, field, false)
            }
        };
        Some((query, SearchOptions {
            field,
            mode: SearchMatch::AllWords,
            invert_results,
            ..SearchOptions::factory()
        }))
    }
}

#[cfg(test)]
#[test]
fn keyword_panel_search_modes_match_assignments_and_content() {
    use scribbler::project::{Item, Kind};
    use project_search::SearchMatch;

    let mut project = Project::new("Keyword Search");
    let mut items = ["A", "B", "C", "D"].map(|name| Item::new(name, Kind::Text));
    items[2].text = "Amber".into();
    items[3].synopsis = Some("Amber".into());
    let [a, b, c, d] = items.each_ref().map(|item| item.id);
    project.items[0].children = items.into();
    let mut organization = Organization::default();
    let amber = organization.create_keyword("Amber");
    let birch = organization.create_keyword("Birch");
    let cedar = organization.create_keyword("Cedar");
    for (item, keyword) in [(a, amber), (a, birch), (b, amber), (d, cedar)] {
        organization.assign_keyword(item, keyword).unwrap();
    }
    project.organization_state = Some(organization);
    let organization = project.organization_state.as_ref().unwrap();
    for (mode, selected, expected) in [
        (KeywordSearch::Assigned, vec![amber], vec![a, b]),
        (KeywordSearch::AllContent, vec![amber], vec![a, b, c, d]),
        (KeywordSearch::Assigned, vec![amber, birch], vec![a]),
        (KeywordSearch::Unassigned, vec![cedar], vec![c]),
        (KeywordSearch::Unassigned, vec![], vec![c]),
    ] {
        let (query, mut options) = mode.criteria(organization, &selected.iter().copied().collect()).unwrap();
        let matches = |options| project_search::search(&project, &query, options).into_iter()
            .filter_map(|item| [a, b, c, d].contains(&item.id).then_some(item.id))
            .collect::<Vec<_>>();
        assert_eq!(matches(options.clone()), expected);
        if selected.len() == 2 {
            options.mode = SearchMatch::AnyWord;
            assert_eq!(matches(options), [a, b]);
        }
    }
}

#[derive(Default)]
pub(super) struct OrganizationView {
    pub open: bool,
    tab: Tab,
    collection: Option<Uuid>,
    name: String,
    query: String,
    keyword: String,
    keyword_selection: HashSet<Uuid>,
    keyword_search: KeywordSearch,
    pending_keyword_search: Option<(String, project_search::SearchOptions)>,
    link: String,
    inspector_links: std::collections::HashMap<Uuid, (String, RichText)>,
    item_bookmarks: bool,
    inspector_selection: HashMap<Option<Uuid>, HashSet<Uuid>>,
    inspector_saved: Option<InspectorBookmarkSelections>,
    inspector_preview: BookmarkPreview,
    inspector_copyholder: Option<(Vec<Uuid>, bool)>,
    error: Option<String>,
}

#[derive(Default)]
struct BookmarkPreview {
    target: Option<ReferenceTarget>,
    web_requested: bool,
    external: ExternalPreview,
    media: MediaViewer,
    instance: Uuid,
}

impl BookmarkPreview {
    fn select(&mut self, target: Option<ReferenceTarget>) {
        if self.target != target {
            *self = Self {
                target,
                instance: Uuid::new_v4(),
                ..Self::default()
            };
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui, project: &Project, auto_load: bool, allow_links: bool) {
        let zoom = ui.id().with("bookmark preview zoom");
        match &self.target {
            None => {
                ui.label("No Bookmarks Selected");
            }
            Some(target @ ReferenceTarget::External(address)) => {
                let web = url::Url::parse(address)
                    .is_ok_and(|url| matches!(url.scheme(), "http" | "https"));
                if web {
                    if target.validate().is_err() {
                        ui.label("Unresolved Link");
                        return;
                    }
                    self.web_requested =
                        self.web_requested || auto_load || ui.button("Load Web Page").clicked();
                    if !self.web_requested {
                        return;
                    }
                }
                self.external.draw(
                    ui,
                    address,
                    &mut self.media,
                    self.instance,
                    zoom,
                    allow_links,
                );
            }
            Some(ReferenceTarget::Item(id)) => {
                if let Some(item) = project.get(*id) {
                    if !item.text.is_empty() || !self.media.draw_reference(ui, item, zoom) {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let text = super::rich_view::document_layout(
                                ui,
                                &item.text,
                                item.rich_text.as_ref(),
                                ui.available_width(),
                            );
                            ui.label(text);
                        });
                    }
                } else {
                    ui.label("Unresolved Link");
                }
            }
        }
    }
}

impl Workspace {
    pub(super) fn document_bookmarks_changed(&mut self, ctx: &egui::Context, owner: Uuid) {
        if let Some(item) = self.project.get_mut(owner) {
            item.mark_modified();
        }
        self.edited();
        ctx.request_repaint_of(ctx.parent_viewport_id());
    }

    pub(super) fn store_inspector_bookmark_session(&mut self) -> bool {
        let (Some(path), Some(selections)) = (&self.path, &self.organization_view.inspector_saved)
        else {
            return false;
        };
        let path = super::reference_project_path(path);
        let selections = InspectorBookmarkSelections {
            project_id: self.project.id,
            ..selections.clone()
        };
        let sessions = &mut self.preferences.inspector_bookmark_selections;
        if sessions.get(&path).map_or_else(
            || {
                !selections.project_scope
                    && selections.project.is_none()
                    && selections.documents.is_empty()
            },
            |previous| previous == &selections,
        ) {
            return false;
        }
        sessions.insert(path, selections);
        true
    }

    pub(super) fn inspector_bookmarks(&mut self, ui: &mut egui::Ui, document: Option<Uuid>) {
        let selections = self
            .organization_view
            .inspector_saved
            .get_or_insert_with(|| {
                self.path
                    .as_ref()
                    .map(|path| super::reference_project_path(path))
                    .and_then(|path| self.preferences.inspector_bookmark_selections.get(&path))
                    .filter(|selections| selections.project_id == self.project.id)
                    .cloned()
                    .unwrap_or_default()
            });
        let previous_scope = selections.project_scope;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut selections.project_scope, false, "Document Bookmarks");
            ui.selectable_value(&mut selections.project_scope, true, "Project Bookmarks");
        });
        let scope_changed = previous_scope != selections.project_scope;
        if !selections.project_scope && document.is_none() {
            self.organization_view.clear_inspector_preview();
            ui.label("No Bookmarks Selected");
            if scope_changed && self.store_inspector_bookmark_session() {
                self.persist_preferences();
            }
            return;
        }
        let owner = if selections.project_scope {
            None
        } else {
            document
        };
        let saved = match owner {
            Some(owner) => selections.documents.get(&owner).copied(),
            None => selections.project,
        };
        let mut organization = self.project.organization_state.take().unwrap_or_default();
        let previous = organization.clone();
        let selection = self
            .organization_view
            .inspector_selection
            .entry(owner)
            .or_insert_with(|| {
                let rows = || organization.bookmarks_for(owner);
                let restored = saved.filter(|id| rows().any(|row| row.id == *id));
                restored
                    .or_else(|| rows().next().map(|row| row.id))
                    .into_iter()
                    .collect()
            });
        let before_selection = selection.clone();
        let mut revision = self.project.revision_level;
        let chosen = self.organization_view.bookmarks_for(
            ui,
            &mut organization,
            &self.project,
            owner,
            Some((
                &mut revision,
                self.preferences.revisions,
                self.secondary.is_some(),
            )),
            document,
        );
        let revision_changed = self.project.revision_level != revision;
        self.project.revision_level = revision;
        if let Some(error) = &self.organization_view.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let selection = self
            .organization_view
            .inspector_selection
            .entry(owner)
            .or_default();
        let rows = || organization.bookmarks_for(owner);
        let was_selected = !selection.is_empty();
        selection.retain(|id| rows().any(|row| row.id == *id));
        if was_selected && selection.is_empty() || previous.bookmarks_for(owner).next().is_none() {
            selection.extend(rows().next().map(|row| row.id));
        }
        let selected = rows().find(|row| selection.contains(&row.id));
        let selection_changed = before_selection != *selection;
        if selection_changed {
            let selections = self.organization_view.inspector_saved.as_mut().unwrap();
            let id = selected.map(|row| row.id);
            match (owner, id) {
                (Some(owner), Some(id)) => {
                    selections.documents.insert(owner, id);
                }
                (Some(owner), None) => {
                    selections.documents.remove(&owner);
                }
                (None, id) => selections.project = id,
            }
        }
        let preview = &mut self.organization_view.inspector_preview;
        preview.select(selected.map(|row| row.target.clone()));
        ui.separator();
        ui.push_id("inspector bookmark preview", |ui| {
            preview.draw(
                ui,
                &self.project,
                self.preferences.automatically_load_bookmark_web_pages,
                self.preferences.allow_limited_copyholder_web_navigation,
            );
        });
        let changed = previous != organization;
        if changed
            && previous
                .bookmarks_for(owner)
                .ne(organization.bookmarks_for(owner))
            && let Some(item) = owner.and_then(|id| self.project.get_mut(id))
        {
            item.mark_modified();
        }
        if changed || previous != Organization::default() {
            self.project.organization_state = Some(organization);
        }
        if changed || revision_changed {
            self.edited();
        }
        if (selection_changed || scope_changed) && self.store_inspector_bookmark_session() {
            self.persist_preferences();
        }
        if let Some((rows, other)) = self.organization_view.inspector_copyholder.take() {
            let secondary = self.secondary.is_some() && (self.active_secondary ^ other);
            self.open_copyholder_bookmark(&rows, secondary);
        }
        if let Some(id) = chosen {
            self.open_manual_bookmark(id, self.inspector_pane.unwrap_or(false));
        }
    }

    pub(super) fn organization_dialog(&mut self, ctx: &egui::Context) {
        if !self.organization_view.open {
            return;
        }
        let mut ui = std::mem::take(&mut self.organization_view);
        let mut organization = self.project.organization_state.take().unwrap_or_default();
        let previous = organization.clone();
        let chosen = ui.draw(ctx, &mut organization, &self.project, self.selected);
        let changed = organization != previous;
        if changed
            && let Some(owner) = self.selected
            && (previous
                .bookmarks_for(Some(owner))
                .ne(organization.bookmarks_for(Some(owner)))
                || (previous.keywords() == organization.keywords()
                    && previous
                        .item_keywords(owner)
                        .ne(organization.item_keywords(owner))))
            && let Some(item) = self.project.get_mut(owner)
        {
            item.mark_modified();
        }
        if changed || previous != Organization::default() {
            self.project.organization_state = Some(organization);
        }
        if changed {
            for collection in previous.collections() {
                if !self.is_collection(collection.id) {
                    self.close_deleted_collection(collection.id);
                }
            }
            self.edited();
        }
        if let Some((query, options)) = ui.pending_keyword_search.take() {
            self.start_project_search(query, options);
            self.binder_visible = true;
            self.binder_search_visible = true;
            self.open_sidebar_search_group();
        }
        if let Some(id) = chosen
            && self.open_manual_bookmark(id, false)
        {
            self.dismiss_project_search();
            self.find.clear_match();
            ui.open = false;
        }
        self.organization_view = ui;
    }
}

impl OrganizationView {
    pub(super) fn clear_inspector_preview(&mut self) {
        self.inspector_preview.select(None);
    }

    #[cfg(test)]
    pub(super) fn inspector_link_draft(&self, owner: Uuid) -> Option<&(String, RichText)> {
        self.inspector_links.get(&owner)
    }

    fn draw(
        &mut self,
        ctx: &egui::Context,
        organization: &mut Organization,
        project: &Project,
        selected: Option<Uuid>,
    ) -> Option<Uuid> {
        let mut chosen = None;
        let mut open = self.open;
        egui::Window::new("Organize")
            .open(&mut open)
            .default_width(490.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Collections, "Collections");
                    ui.selectable_value(&mut self.tab, Tab::Keywords, "Keywords");
                    ui.selectable_value(&mut self.tab, Tab::Bookmarks, "Bookmarks");
                });
                ui.separator();
                match self.tab {
                    Tab::Collections => {
                        chosen = self.collections(ui, organization, project, selected)
                    }
                    Tab::Keywords => self.keywords(ui, organization, selected),
                    Tab::Bookmarks => chosen = self.bookmarks(ui, organization, project, selected),
                }
                if let Some(error) = &self.error {
                    ui.colored_label(egui::Color32::DARK_RED, error);
                }
            });
        self.open = open;
        chosen
    }

    fn collections(
        &mut self,
        ui: &mut egui::Ui,
        organization: &mut Organization,
        project: &Project,
        selected: Option<Uuid>,
    ) -> Option<Uuid> {
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut self.name)
                .on_hover_text("Collection name");
            if ui
                .add_enabled(
                    !self.name.trim().is_empty(),
                    egui::Button::new("New Collection"),
                )
                .clicked()
            {
                self.collection =
                    Some(organization.create_collection(
                        std::mem::take(&mut self.name),
                        CollectionKind::standard(),
                    ));
            }
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Query"));
            if ui
                .add_enabled(
                    !self.query.trim().is_empty(),
                    egui::Button::new("Save Search"),
                )
                .clicked()
            {
                let query = std::mem::take(&mut self.query);
                let name = if self.name.is_empty() {
                    query.clone()
                } else {
                    std::mem::take(&mut self.name)
                };
                self.collection =
                    Some(organization.create_collection(name, CollectionKind::search(query)));
            }
        });
        let mut chosen = None;
        let current = self
            .collection
            .and_then(|id| organization.collection(id))
            .map(|collection| collection.name.as_str());
        egui::ComboBox::from_label("Collection")
            .selected_text(current.unwrap_or("Choose…"))
            .show_ui(ui, |ui| {
                for collection in organization.collections() {
                    ui.selectable_value(
                        &mut self.collection,
                        Some(collection.id),
                        &collection.name,
                    );
                }
            });
        let collection = self
            .collection
            .and_then(|id| organization.collection(id))
            .cloned()?;
        if ui.button("Remove Collection").clicked() {
            organization.remove_collection(collection.id);
            self.collection = None;
            return None;
        }
        egui::ScrollArea::vertical()
            .max_height(280.0)
            .show(ui, |ui| match collection.kind {
                CollectionKind::Standard { items } => {
                    if let Some(id) = selected
                        && ui.button("Add Selected Item").clicked()
                    {
                        self.error = organization
                            .add_collection_item(collection.id, id)
                            .err()
                            .map(|err| err.to_string());
                    }
                    for (index, id) in items.iter().enumerate() {
                        ui.push_id(id, |ui| {
                            ui.horizontal(|ui| {
                                if let Some(item) = project.get(*id) {
                                    if ui.link(&item.title).clicked() {
                                        chosen = Some(*id);
                                    }
                                } else {
                                    ui.label("Missing item");
                                }
                                if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                                    self.error = organization
                                        .remove_collection_item(collection.id, *id)
                                        .err()
                                        .map(|err| err.to_string());
                                }
                                if index > 0 && ToolbarIcon::MoveUp.action(ui, "Move Up", true).clicked() {
                                    self.error = organization
                                        .move_collection_item(collection.id, *id, index - 1)
                                        .err()
                                        .map(|err| err.to_string());
                                }
                            });
                        });
                    }
                }
                CollectionKind::Search { query, options } => {
                    ui.label(&query);
                    for item in project_search::search(project, &query, options) {
                        if ui.link(&item.title).clicked() {
                            chosen = Some(item.id);
                        }
                    }
                }
            });
        chosen
    }

    fn keywords(
        &mut self,
        ui: &mut egui::Ui,
        organization: &mut Organization,
        selected: Option<Uuid>,
    ) {
        self.keyword_selection.retain(|id| organization.keywords().iter().any(|keyword| keyword.id == *id));
        ui.horizontal(|ui| {
            let search = ui.button("Search");
            if search.clicked() {
                self.pending_keyword_search = self.keyword_search.criteria(organization, &self.keyword_selection);
                if self.pending_keyword_search.is_none() {
                    super::beep();
                }
            }
            search.context_menu(|ui| self.keyword_search_menu(ui, organization));
            ui.menu_button("Search Mode", |ui| self.keyword_search_menu(ui, organization));
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.keyword).hint_text("Keyword name"));
            if ui
                .add_enabled(
                    !self.keyword.trim().is_empty(),
                    egui::Button::new("Add Keyword"),
                )
                .clicked()
            {
                organization.create_keyword(std::mem::take(&mut self.keyword));
            }
        });
        for keyword in organization.keywords().to_vec() {
            ui.push_id(keyword.id, |ui| {
                ui.horizontal(|ui| {
                    if ui.selectable_label(self.keyword_selection.contains(&keyword.id), &keyword.name).clicked() {
                        let extend = ui.input(|input| input.modifiers.command || input.modifiers.shift);
                        if !extend {
                            self.keyword_selection.clear();
                        }
                        if !self.keyword_selection.remove(&keyword.id) {
                            self.keyword_selection.insert(keyword.id);
                        }
                    }
                    let mut color = keyword.display_color();
                    if ui
                        .color_edit_button_srgb(&mut color)
                        .on_hover_text("Keyword color")
                        .changed()
                    {
                        self.error = organization
                            .set_keyword_color(keyword.id, color)
                            .err()
                            .map(|err| err.to_string());
                    }
                    if ui
                        .add_enabled(!self.keyword.trim().is_empty(), egui::Button::new("Rename"))
                        .clicked()
                    {
                        self.error = organization
                            .rename_keyword(keyword.id, std::mem::take(&mut self.keyword))
                            .err()
                            .map(|err| err.to_string());
                    }
                    if let Some(item) = selected {
                        let mut assigned = organization
                            .item_keywords(item)
                            .any(|entry| entry.id == keyword.id);
                        if ui
                            .checkbox(&mut assigned, "Assign to selected item")
                            .changed()
                        {
                            if assigned {
                                self.error = organization
                                    .assign_keyword(item, keyword.id)
                                    .err()
                                    .map(|err| err.to_string());
                            } else {
                                organization.unassign_keyword(item, keyword.id);
                            }
                        }
                    }
                    if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                        organization.remove_keyword(keyword.id);
                    }
                });
            });
        }
    }

    fn keyword_search_menu(&mut self, ui: &mut egui::Ui, organization: &Organization) {
        for (label, mode) in [
            ("Search Keywords", KeywordSearch::Assigned),
            ("Search All Content", KeywordSearch::AllContent),
            ("Find Documents Without Keywords", KeywordSearch::Unassigned),
        ] {
            let criteria = mode.criteria(organization, &self.keyword_selection);
            if ui.add_enabled(criteria.is_some(), egui::Button::new(label)).clicked() {
                self.keyword_search = mode;
                self.pending_keyword_search = criteria;
                ui.close();
            }
        }
    }

    fn bookmarks(
        &mut self,
        ui: &mut egui::Ui,
        organization: &mut Organization,
        project: &Project,
        selected: Option<Uuid>,
    ) -> Option<Uuid> {
        ui.add_enabled_ui(selected.is_some(), |ui| {
            ui.checkbox(&mut self.item_bookmarks, "Bookmarks of selected item")
        });
        let owner = if self.item_bookmarks { selected } else { None };
        if let Some(item) = selected.and_then(|id| project.get(id))
            && !self.item_bookmarks
            && ui.button("Bookmark Selected Item").clicked()
        {
            self.error = organization
                .add_bookmark(None, &item.title, ReferenceTarget::Item(item.id))
                .err()
                .map(|err| err.to_string());
        }
        self.bookmarks_for(ui, organization, project, owner, None, None)
    }

    fn bookmarks_for(
        &mut self,
        ui: &mut egui::Ui,
        organization: &mut Organization,
        project: &Project,
        owner: Option<Uuid>,
        revision: Option<(&mut Option<RevisionLevel>, RevisionSettings, bool)>,
        inspector_document: Option<Uuid>,
    ) -> Option<Uuid> {
        let inspector_split = revision.as_ref().map(|(_, _, split)| *split);
        let mut title_formatting = None;
        let draft = if let (Some(owner), Some((level, settings, _))) = (owner, revision) {
            let (draft, rich) = self.inspector_links.entry(owner).or_default();
            let id = ui.make_persistent_id(("bookmark link", owner));
            let cursor = super::rich_view::cursor_bytes(ui.ctx(), id, draft);
            let selection = cursor.as_ref().filter(|range| !range.is_empty());
            let current_color = settings.can_remove_current(*level, selection, rich.spans());
            if let Some(change) = super::rich_view::revision_menu(
                ui,
                id,
                level,
                settings,
                selection.is_some(),
                current_color,
            ) {
                rich.apply(draft, selection.cloned().unwrap_or(0..draft.len()), change);
            }
            let before = draft.clone();
            let display = |text: &str| {
                let mut display = rich.clone();
                display.reconcile_typing(&before, text, *level, settings, cursor.clone());
                display
            };
            let mut layout = |ui: &egui::Ui, text: &dyn egui::TextBuffer, width| {
                let rich = display(text.as_str());
                let job = super::rich_view::document_layout(ui, text.as_str(), Some(&rich), width);
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            };
            super::rich_view::with_revision_caret(
                ui,
                level.map(|level| settings.color(level)),
                |ui| {
                    ui.add(
                        egui::TextEdit::singleline(draft)
                            .id(id)
                            .hint_text("https://")
                            .layouter(&mut layout),
                    )
                },
            );
            *rich = display(draft);
            title_formatting = Some(rich);
            draft
        } else {
            ui.add(egui::TextEdit::singleline(&mut self.link).hint_text("https://"));
            &mut self.link
        };
        if ui
            .add_enabled(!draft.trim().is_empty(), egui::Button::new("Add Link"))
            .clicked()
        {
            match organization.add_bookmark(
                owner,
                draft.as_str(),
                ReferenceTarget::External(draft.clone()),
            ) {
                Ok(id) => {
                    if let Some(rich) = title_formatting {
                        organization.set_bookmark_title_formatting(id, rich.spans().to_vec());
                        *rich = RichText::default();
                    }
                    self.error = None;
                    draft.clear();
                }
                Err(err) => self.error = Some(err.to_string()),
            }
        }
        let mut chosen = None;
        let mut draw_rows =
            |ui: &mut egui::Ui| {
                let mut focus_rows = crate::inspector_keyboard::Rows::default();
                for bookmark in organization
                    .bookmarks_for(owner)
                    .cloned()
                    .collect::<Vec<_>>()
                {
                    ui.push_id(bookmark.id, |ui| {
                        ui.horizontal(|ui| {
                    let title = match (&bookmark.target, owner) {
                        (ReferenceTarget::Item(id), None) if bookmark.title.is_empty() => {
                            project.get(*id).map_or("Unresolved Link", |item| item.title.as_str())
                        }
                        _ => &bookmark.title,
                    };
                    let mut rich = RichText::default();
                    for span in &bookmark.title_formatting {
                        rich.apply(
                            &bookmark.title,
                            span.range.clone(),
                            scribbler::rich_text::FormatChange::Set(span.format),
                        );
                    }
                    let text: egui::WidgetText = if rich.spans().is_empty() {
                        egui::RichText::new(title)
                            .color(ui.visuals().hyperlink_color)
                            .into()
                    } else {
                        super::rich_view::document_layout(ui, title, Some(&rich), f32::INFINITY)
                            .into()
                    };
                    let response = if inspector_split.is_some() {
                        ui.add(
                            egui::Label::new(text)
                                .selectable(false)
                                .sense(egui::Sense::click_and_drag()),
                        )
                    } else {
                        ui.add(egui::Link::new(text))
                    };
                    let mut activate = response.clicked();
                    if let Some(split) = inspector_split {
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Link,
                                ui.is_enabled(),
                                title,
                            )
                        });
                        if response.hovered() {
                            ui.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let rows = self.inspector_selection.entry(owner).or_default();
                        focus_rows.push(&response, rows.contains(&bookmark.id));
                        activate = response.double_clicked()
                            || (response.has_focus()
                                && ui.input_mut(|input| {
                                    input.modifiers.is_none()
                                        && input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                }));
                        let modifiers = ui.input(|input| input.modifiers);
                        if response.clicked() && (modifiers.command || modifiers.shift) {
                            if !rows.remove(&bookmark.id) {
                                rows.insert(bookmark.id);
                            }
                            activate = false;
                        } else if response.clicked()
                            || (response.secondary_clicked() && !rows.contains(&bookmark.id))
                        {
                            rows.clear();
                            rows.insert(bookmark.id);
                        }
                        if rows.contains(&bookmark.id) {
                            ui.painter().line_segment(
                                [response.rect.left_bottom(), response.rect.right_bottom()],
                                ui.visuals().selection.stroke,
                            );
                        }
                        let eligible_id = response.id.with("copyholder eligibility");
                        if response.secondary_clicked() {
                            let eligible = rows.len() == 1
                                && matches!(&bookmark.target, ReferenceTarget::External(address)
                                    if super::copyholders::bookmark_url(address).is_some());
                            ui.ctx()
                                .data_mut(|data| data.insert_temp(eligible_id, eligible));
                        }
                        response.dnd_set_drag_payload(super::copyholders::BookmarkDrag {
                            project: project.id,
                            owner: ui.ctx().viewport_id(),
                            row: bookmark.clone(),
                        });
                        response.context_menu(|ui| {
                            let eligible = ui.ctx().data(|data| data.get_temp::<bool>(eligible_id))
                                == Some(true);
                            if eligible {
                                for (other, label) in super::copyholders::bookmark_commands(split) {
                                    if ui.button(*label).clicked() {
                                        self.inspector_copyholder =
                                            Some((rows.iter().copied().collect(), *other));
                                        ui.close();
                                    }
                                }
                            }
                            if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                                organization.remove_bookmark(bookmark.id);
                                ui.close();
                            }
                        });
                    }
                    if activate {
                        match organization.bookmark_target(bookmark.id) {
                            Ok(ReferenceTarget::Item(id)) if project.get(*id).is_some() => {
                                chosen = Some(*id)
                            }
                            Ok(ReferenceTarget::Item(_)) => {
                                self.error = Some("The linked item has been removed.".into())
                            }
                            Ok(ReferenceTarget::External(address)) => {
                                if local_bookmark_file(address).is_some() {
                                    self.error =
                                        super::reference_panels::document_bookmarks::open_external(
                                            address,
                                        )
                                        .map(|error| format!("{} {}", error.title, error.details));
                                } else {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(address));
                                }
                            }
                            Err(err) => self.error = Some(err.to_string()),
                        }
                    }
                    if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                        organization.remove_bookmark(bookmark.id);
                    }
                });
                    });
                }
                if let Some(document) = inspector_document {
                    focus_rows.finish(
                        ui, crate::inspector_keyboard::Section::Bookmarks, document, "No bookmarks.",
                    );
                }
            };
        if inspector_split.is_some() {
            let height = (ui.available_height() * 0.4).max(55.0);
            egui::ScrollArea::vertical()
                .id_salt(("inspector bookmark list", owner))
                .max_height(height)
                .show(ui, draw_rows);
        } else {
            draw_rows(ui);
        }
        chosen
    }
}

#[cfg(test)]
mod bookmark_preview_tests;
