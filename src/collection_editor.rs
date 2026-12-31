use crate::{
    ToolbarIcon, Workspace, board_view::CollectionBoard, document_duplicate::Origin, pane_view::Location, walk,
    scrivenings, text_group_navigation::View, writing_utilities,
};
use eframe::egui::{self, Key, Modifiers};
use scribbler::{
    organization::{CardArrangement, CollectionKind, CollectionView},
    project::{Item, Kind, Project},
    project_search::{SearchOptions, ancestor_path, search},
    templates::NewDocument,
};
use uuid::Uuid;

pub(super) const SEARCH_RESULTS: Uuid = Uuid::from_u128(0x32ac_8bbd_547e_445a_903d_c9ba_3ef2_6919);

pub(super) use scribbler::preferences::SidebarRouting;

pub(super) fn binder_routing_menu(
    ui: &mut egui::Ui,
    routing: SidebarRouting,
    stacked: bool,
) -> Option<SidebarRouting> {
    let mut changed = None;
    ui.menu_button("Binder Selection Opens In", |ui| {
        for (choice, label) in [
            (SidebarRouting::Active, "Current Editor"),
            (SidebarRouting::Opposite, "Other Editor"),
            (
                SidebarRouting::Primary,
                if stacked { "Top Editor" } else { "Left Editor" },
            ),
            (
                SidebarRouting::Other,
                if stacked {
                    "Bottom Editor"
                } else {
                    "Right Editor"
                },
            ),
            (SidebarRouting::Both, "Both Editors"),
            (SidebarRouting::Neither, "None"),
        ] {
            if ui.selectable_label(routing == choice, label).clicked() {
                changed = Some(choice);
                ui.close();
            }
        }
    });
    changed
}

#[derive(Default)]
pub(super) struct CollectionEditor {
    pub panes: [Option<CollectionPane>; 2],
    sidebar: Option<Uuid>,
    sidebar_selection: Vec<Uuid>,
    sidebar_anchor: Option<Uuid>,
    sidebar_rows: std::collections::HashMap<Uuid, (Vec<Uuid>, Option<Uuid>)>,
    sidebar_reveal: bool,
    pub routing: SidebarRouting,
    rename: Option<(Uuid, String)>,
    storage_notice: Option<String>,
    search_view: CollectionView,
}

pub(super) struct CollectionPane {
    id: Uuid,
    subset: Vec<Uuid>,
    saved_results: Option<Vec<Uuid>>,
    view: CollectionView,
    selection: Vec<Uuid>,
    anchor: Option<Uuid>,
}

pub(super) struct CollectionPrintScope {
    pub title: String,
    pub ids: Vec<Uuid>,
    pub cards: bool,
}

impl CollectionPane {
    pub(super) fn outline_picker_scope(&self, project: &Project) -> Option<(Uuid, Option<Uuid>)> {
        (self.effective_mode(project) == View::Outline && is_collection(project, self.id)).then(|| {
            let selected = self
                .anchor
                .filter(|id| self.selection.contains(id))
                .or_else(|| self.selection.first().copied());
            (self.id, selected)
        })
    }

    fn locked_mode(&self, project: &Project) -> Option<View> {
        if !self.subset.is_empty() {
            return None;
        }
        project.organization_state.as_ref()?.collection(self.id)?.locked_group_view
            .filter(|mode| *mode != View::Document)
    }

    fn effective_mode(&self, project: &Project) -> View {
        self.locked_mode(project).unwrap_or_else(|| self.view.mode())
    }

    pub(super) fn member_ids(&self, workspace: &Workspace) -> Vec<Uuid> {
        if !self.subset.is_empty() {
            return self.subset.clone();
        }
        self.saved_results
            .clone()
            .unwrap_or_else(|| workspace.collection_members(self.id))
    }
}

pub(super) fn is_collection(project: &Project, id: Uuid) -> bool {
    id == SEARCH_RESULTS
        || project
            .organization_state
            .as_ref()
            .and_then(|org| org.collection(id))
            .is_some()
}

fn sidebar_binder_location(project: &Project, id: Uuid) -> (String, bool) {
    let ancestors: Vec<_> = ancestor_path(project, id)
        .into_iter()
        .flatten()
        .filter_map(|id| project.get(id))
        .collect();
    let location = ancestors
        .iter()
        .map(|item| item.title.as_str())
        .collect::<Vec<_>>()
        .join(" / ");
    let trashed = ancestors.iter().any(|item| item.kind == Kind::Trash);
    (location, trashed)
}

fn members(project: &Project, kind: &CollectionKind) -> Vec<Uuid> {
    match kind {
        CollectionKind::Standard { items } => items
            .iter()
            .copied()
            .filter(|id| project.get(*id).is_some())
            .collect(),
        CollectionKind::Search { query, options } => search(project, query, options.clone())
            .into_iter()
            .map(|item| item.id)
            .collect(),
    }
}

pub(super) fn update_selection(
    selection: &mut Vec<Uuid>,
    anchor: &mut Option<Uuid>,
    order: &[Uuid],
    id: Uuid,
    modifiers: Modifiers,
) {
    if modifiers.shift
        && let Some(start) = anchor.and_then(|id| order.iter().position(|x| *x == id))
        && let Some(end) = order.iter().position(|x| *x == id)
    {
        *selection = order[start.min(end)..=start.max(end)].to_vec();
    } else {
        if modifiers.command {
            if selection.contains(&id) {
                selection.retain(|item| *item != id);
            } else {
                selection.push(id);
            }
        } else {
            selection.clear();
            selection.push(id);
        }
        *anchor = Some(id);
    }
}

impl Workspace {
    pub(super) fn is_collection(&self, id: Uuid) -> bool {
        is_collection(&self.project, id)
    }

    pub(super) fn collection_location(&self, secondary: bool) -> Option<Location> {
        let pane = self.collections.panes[usize::from(secondary)].as_ref()?;
        Some(Location {
            ordinary_selection: false,
            content: None,
            primary: pane.id,
            selection: pane.subset.clone(),
        })
    }

    pub(super) fn prepare_collection_location(
        &mut self,
        target: Option<&Location>,
        secondary: bool,
    ) {
        let pane = target
            .filter(|target| self.is_collection(target.primary))
            .map(|target| {
                let id = target.primary;
                let collection = self
                    .project
                    .organization_state
                    .as_ref()
                    .and_then(|org| org.collection(id));
                let (mut view, editable) =
                    collection.map_or((self.collections.search_view, false), |collection| {
                        (
                            collection.view,
                            matches!(collection.kind, CollectionKind::Standard { .. }),
                        )
                    });
                if (!editable || !target.selection.is_empty())
                    && view.arrangement == CardArrangement::Freeform
                {
                    view.arrangement = CardArrangement::Linear;
                }
                let saved_results = self.search_collection_criteria(id).map(|(query, options)| {
                    if id == SEARCH_RESULTS {
                        self.search.fresh_member_ids(&self.project, &query, options)
                    } else {
                        search(&self.project, &query, options)
                            .into_iter()
                            .map(|item| item.id)
                            .collect()
                    }
                });
                CollectionPane {
                    id,
                    subset: target.selection.clone(),
                    saved_results,
                    view,
                    selection: Vec::new(),
                    anchor: None,
                }
            });
        let slot = &mut self.collections.panes[usize::from(secondary)];
        if slot.is_some() || pane.is_some() {
            self.board.leave(secondary);
        }
        *slot = pane;
    }

    fn collection_menu_entries(&self) -> Vec<(Uuid, String)> {
        let mut entries = vec![(SEARCH_RESULTS, "Search Results".into())];
        if let Some(organization) = &self.project.organization_state {
            entries.extend(
                organization
                    .collections()
                    .iter()
                    .map(|c| (c.id, c.name.clone())),
            );
        }
        entries
    }

    pub(super) fn sidebar_collections_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Collections", |ui| {
            let saved = self.sidebar_search_collection().filter(|id| *id != SEARCH_RESULTS);
            if ui
                .add_enabled(saved.is_some(), egui::Button::new("Convert to Standard Collection"))
                .clicked()
                && let Some(id) = saved
            {
                self.freeze_sidebar_search(id);
                ui.close();
            }
            for (label, forward) in [("Next Collection", true), ("Previous Collection", false)] {
                if ui.button(label).clicked() {
                    self.cycle_sidebar_collection(forward);
                    ui.close();
                }
            }
            ui.separator();
            for (id, name) in self.sidebar_collection_menu_entries() {
                if ui.push_id(id, |ui| {
                    ui.selectable_label(self.collections.sidebar == id, name)
                }).inner.clicked() {
                    self.switch_sidebar_collection(id);
                    ui.close();
                }
            }
        });
    }

    fn sidebar_collection_menu_entries(&self) -> Vec<(Option<Uuid>, String)> {
        self.collection_menu_entries().into_iter().rev()
            .map(|(id, name)| (Some(id), name))
            .chain(std::iter::once((None, "Binder".into())))
            .collect()
    }

    fn switch_sidebar_collection(&mut self, id: Option<Uuid>) {
        self.set_sidebar_collection(id);
        self.remember_sidebar_collection();
    }

    pub(super) fn editor_collections_menu(&mut self, ui: &mut egui::Ui, secondary: bool, label: &str) {
        ui.menu_button(label, |ui| self.editor_collection_choices(ui, secondary));
    }

    pub(super) fn editor_collections_icon(&mut self, ui: &mut egui::Ui, secondary: bool) {
        crate::editor_icon_menu(ui, ToolbarIcon::Layers, "Collections", |ui| {
            self.editor_collection_choices(ui, secondary);
        });
    }

    fn editor_collection_choices(&mut self, ui: &mut egui::Ui, secondary: bool) {
        for (id, name) in self.collection_menu_entries() {
            if ui.push_id(id, |ui| ui.button(name)).inner.clicked() {
                self.open_in_pane(Some(id), secondary);
                ui.close();
            }
        }
    }

    fn cycle_sidebar_collection(&mut self, forward: bool) {
        let tabs = self.sidebar_collection_tabs();
        let current = tabs.iter().position(|id| *id == self.collections.sidebar).unwrap_or(0);
        let step = if forward { 1 } else { tabs.len() - 1 };
        self.switch_sidebar_collection(tabs[(current + step) % tabs.len()]);
    }

    fn sidebar_collection_tabs(&self) -> Vec<Option<Uuid>> {
        std::iter::once(None)
            .chain(self.collection_menu_entries().into_iter().map(|(id, _)| Some(id)))
            .collect()
    }

    fn remember_sidebar_collection(&mut self) {
        let position = self.sidebar_collection_tabs().iter()
            .position(|id| *id == self.collections.sidebar);
        let organization = self.project.organization_state.get_or_insert_with(Default::default);
        if organization.sidebar_collection_position != position {
            organization.sidebar_collection_position = position;
            self.edited();
        }
    }

    fn freeze_sidebar_search(&mut self, id: Uuid) {
        let members = self.collection_members(id);
        let first = members.first().copied();
        let Some(organization) = &mut self.project.organization_state else {
            return;
        };
        if let Err(error) = organization.freeze_saved_search(id, members) {
            self.problem = Some(error.to_string());
            return;
        }
        self.set_sidebar_collection(Some(id));
        self.collections.sidebar_selection = first.into_iter().collect();
        self.collections.sidebar_anchor = first;
        self.collections.sidebar_reveal = true;
        for pane in self.collections.panes.iter_mut().flatten().filter(|pane| pane.id == id) {
            pane.saved_results = None;
            pane.anchor = pane.subset.first().copied().or(first);
            pane.selection = pane.anchor.into_iter().collect();
        }
        self.edited();
    }

    fn sidebar_collection_destination(&self) -> bool {
        self.secondary.is_some()
            && match self.collections.routing {
                SidebarRouting::Primary | SidebarRouting::Both => false,
                SidebarRouting::Other => true,
                SidebarRouting::Opposite => !self.active_secondary,
                SidebarRouting::Active | SidebarRouting::Neither => self.active_secondary,
            }
    }

    pub(super) fn sidebar_binder_destination(&self) -> Option<bool> {
        (self.collections.routing != SidebarRouting::Neither)
            .then(|| self.sidebar_collection_destination())
    }

    pub(super) fn sidebar_routes_to_both(&self) -> bool {
        self.secondary.is_some() && self.collections.routing == SidebarRouting::Both
    }

    pub(super) fn binder_target_indicator(&self, second: bool) -> bool {
        self.sidebar_binder_destination() == Some(second)
            || (second && self.sidebar_routes_to_both())
    }

    pub(super) fn binder_diversion_target(&self) -> Option<bool> {
        self.secondary?;
        match self.collections.routing {
            SidebarRouting::Primary | SidebarRouting::Both => Some(true),
            SidebarRouting::Other => Some(false),
            SidebarRouting::Active | SidebarRouting::Opposite | SidebarRouting::Neither => None,
        }
    }

    pub(super) fn binder_routing_menu(&mut self, ui: &mut egui::Ui) {
        if let Some(route) = binder_routing_menu(ui, self.collections.routing, self.stacked) {
            self.set_binder_routing(route);
        }
    }

    pub(super) fn set_binder_routing(&mut self, route: SidebarRouting) {
        self.collections.routing = route;
        self.store_binder_routing();
    }

    pub(super) fn store_binder_routing(&mut self) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        let key = crate::reference_project_path(path);
        let saved = scribbler::preferences::ProjectBinderRouting {
            project: self.project.id,
            destination: self.collections.routing,
            divert_non_groups: self.editor_lock.open_non_group_in_other,
        };
        let stored = &mut self.preferences.project_binder_routing;
        let changed = if saved.destination == SidebarRouting::default() && !saved.divert_non_groups
        {
            stored.remove(&key).is_some()
        } else {
            stored.insert(key, saved) != Some(saved)
        };
        if changed {
            self.persist_preferences();
        }
    }

    pub(super) fn restore_binder_routing(&mut self, key: &std::path::Path) {
        if let Some(saved) = self.preferences.project_binder_routing.get(key)
            && saved.project == self.project.id
        {
            self.collections.routing = saved.destination;
            self.editor_lock.open_non_group_in_other = saved.divert_non_groups;
        }
    }

    pub(super) fn reset_sidebar_routing(&mut self) {
        self.collections.routing = SidebarRouting::default();
        self.detached_binder_selection.clear();
        self.detached_binder_anchor = None;
    }

    pub(super) fn show_binder_view(&mut self) {
        self.set_sidebar_collection(None);
        if self.project.organization_state.as_ref().is_some_and(|org| org.sidebar_collection_position.is_some()) {
            self.remember_sidebar_collection();
        }
        self.collections.sidebar_reveal = false;
    }

    pub(super) fn dismiss_project_search(&mut self) {
        if self.sidebar_search_collection().is_some() {
            self.show_binder_view();
        } else {
            self.search.query.clear();
        }
    }

    fn search_collection_criteria(&self, id: Uuid) -> Option<(String, SearchOptions)> {
        let organization = self.project.organization_state.as_ref();
        if id == SEARCH_RESULTS {
            return organization.and_then(|org| org.search_results.clone());
        }
        match &organization?.collection(id)?.kind {
            CollectionKind::Search { query, options } => Some((query.clone(), options.clone())),
            CollectionKind::Standard { .. } => None,
        }
    }

    pub(super) fn sidebar_search_collection(&self) -> Option<Uuid> {
        self.collections.sidebar.filter(|id| {
            *id == SEARCH_RESULTS
                || self.project.organization_state.as_ref()
                    .and_then(|organization| organization.collection(*id))
                    .is_some_and(|collection| matches!(collection.kind, CollectionKind::Search { .. }))
        })
    }

    fn select_sidebar_collection(&mut self, id: Option<Uuid>) {
        if self.collections.sidebar != id {
            if let Some(previous) = self.collections.sidebar {
                self.collections.sidebar_rows.insert(previous, (
                    std::mem::take(&mut self.collections.sidebar_selection),
                    self.collections.sidebar_anchor.take(),
                ));
            }
            let (selection, anchor) = id
                .and_then(|id| self.collections.sidebar_rows.remove(&id))
                .unwrap_or_default();
            self.collections.sidebar_selection = selection;
            self.collections.sidebar_anchor = anchor;
        }
        self.collections.sidebar = id;
        if let Some(organization) = &mut self.project.organization_state {
            organization.active_saved_search = id.filter(|id| {
                organization.collection(*id).is_some_and(|collection| {
                    matches!(collection.kind, CollectionKind::Search { .. })
                })
            });
        }
    }

    pub(super) fn set_sidebar_collection(&mut self, id: Option<Uuid>) {
        let criteria = id.and_then(|id| self.search_collection_criteria(id));
        self.select_sidebar_collection(id);
        if self.project.organization_state.as_ref().is_some_and(|org| org.sidebar_collection_position.is_some()) {
            self.remember_sidebar_collection();
        }
        if let Some((query, options)) = criteria {
            self.binder_search_visible = true;
            self.search.restore_saved_search(query, options);
        } else {
            self.search
                .restore_saved_search(String::new(), self.ordinary_search_options());
        }
        self.reconcile_project_search_field();
        self.refresh_project_search(true);
        if let Some(id) = id {
            let members = self.collection_members(id);
            self.collections.sidebar_selection.retain(|item| members.contains(item));
            self.collections.sidebar_anchor = self.collections.sidebar_anchor
                .filter(|item| members.contains(item));
        }
    }

    pub(super) fn project_search_selection(&self) -> Vec<Uuid> {
        self.selected
            .map_or_else(Vec::new, |id| self.binder_action_selection(&id))
    }

    pub(super) fn update_project_search(
        &mut self,
        controls: crate::search_view::SearchControls,
    ) {
        if controls.binder {
            self.show_binder_view();
            return;
        }
        if controls.reset {
            self.reset_project_search();
            return;
        }
        if controls.submit && self.search.query.is_empty() {
            self.show_binder_view();
            return;
        }

        let query_changed = self.search.query_changed();
        let options_changed = self.search.options_changed();
        let collection = self.sidebar_search_collection();
        if (query_changed && collection != Some(SEARCH_RESULTS))
            || (controls.submit && collection.is_none())
        {
            self.select_sidebar_collection(Some(SEARCH_RESULTS));
            self.remember_sidebar_collection();
        }

        if (options_changed || controls.field_selected)
            && collection.is_none_or(|id| id == SEARCH_RESULTS)
        {
            let remembered = self.preferences.project_search_options();
            let mut options = self.search.options.clone();
            if !controls.field_selected {
                options.restore_field_selection(&remembered.field_selection());
            }
            if options != remembered {
                self.preferences.remember_project_search_options(options);
                self.persist_preferences();
            }
        }
        if self.search.query.is_empty()
            && collection.is_none_or(|id| id == SEARCH_RESULTS)
            && self.search.compile_mode_changed()
        {
            self.remember_empty_compile_mode();
        } else if query_changed || options_changed {
            self.store_project_search();
        }
        self.refresh_project_search(controls.submit);
    }

    fn reset_project_search(&mut self) {
        let query = match self.sidebar_search_collection() {
            Some(id) if id != SEARCH_RESULTS => self
                .search_collection_criteria(SEARCH_RESULTS)
                .map_or_else(String::new, |(query, _)| query),
            _ => self.search.query.clone(),
        };
        if query.is_empty()
            && let Some(organization) = &mut self.project.organization_state
            && organization
                .search_results
                .as_ref()
                .is_some_and(|(query, _)| query.is_empty())
        {
            organization.search_results = None;
            self.edited();
        }
        let options = SearchOptions::factory();
        self.preferences
            .remember_project_search_options(options.clone());
        self.persist_preferences();
        self.start_project_search(query, options);
    }

    pub(super) fn start_project_search(
        &mut self,
        query: String,
        options: SearchOptions,
    ) {
        self.binder_search_visible = true;
        self.select_sidebar_collection(Some(SEARCH_RESULTS));
        self.remember_sidebar_collection();
        self.search.restore_saved_search(query, options);
        self.store_project_search();
        self.refresh_project_search(true);
    }

    fn ordinary_search_options(&self) -> SearchOptions {
        self.preferences
            .remembered_project_search_options()
            .or_else(|| {
                self.search_collection_criteria(SEARCH_RESULTS)
                    .filter(|(query, _)| query.is_empty())
                    .map(|(_, options)| options)
            })
            .unwrap_or_else(SearchOptions::factory)
    }

    pub(super) fn load_project_search_preference(&mut self) {
        self.search
            .restore_saved_search(String::new(), self.ordinary_search_options());
        self.search
            .options
            .remove_missing_custom_fields(&self.project);
        self.refresh_project_search(true);
    }

    pub(super) fn reconcile_project_search_field(&mut self) {
        if self.search.options.remove_missing_custom_fields(&self.project) {
            self.store_project_search();
        }
    }

    fn remember_empty_compile_mode(&mut self) {
        let organization = self
            .project
            .organization_state
            .get_or_insert_with(Default::default);
        if organization
            .search_results
            .as_ref()
            .is_none_or(|(query, _)| query.is_empty())
        {
            organization.search_results = Some((String::new(), self.search.options.clone()));
            self.edited();
        }
    }

    fn store_project_search(&mut self) {
        if self.search.query.is_empty() {
            return;
        }
        let Some(id) = self.sidebar_search_collection() else {
            return;
        };
        let organization = self.project.organization_state.get_or_insert_with(Default::default);
        if id == SEARCH_RESULTS {
            let criteria = (self.search.query.clone(), self.search.options.clone());
            if organization.search_results.as_ref() != Some(&criteria) {
                organization.search_results = Some(criteria);
                self.edited();
            }
        } else if organization.update_search_options(id, self.search.options.clone()).is_ok() {
            self.edited();
        }
    }

    fn can_replace_saved_search(&self, id: Uuid) -> bool {
        self.sidebar_search_collection() == Some(SEARCH_RESULTS)
            && !self.search.query.is_empty()
            && !self.search.options.selected_only
            && id != SEARCH_RESULTS
            && self.search_collection_criteria(id).is_some()
    }

    fn replace_saved_search(&mut self, id: Uuid) {
        if !self.can_replace_saved_search(id) {
            return;
        }
        let Some(organization) = &mut self.project.organization_state else {
            return;
        };
        if organization.replace_search_criteria(id, self.search.query.clone(), self.search.options.clone()).is_ok()
        {
            for pane in self.collections.panes.iter_mut().flatten().filter(|pane| pane.id == id) {
                pane.saved_results = None;
            }
            self.edited();
        }
    }

    pub(super) fn refresh_project_search(&mut self, force: bool) {
        let selection = self.project_search_selection();
        self.search.update(&self.project, &selection, force);
        if force {
            let members = self.search.member_ids(&self.project);
            if self.sidebar_search_collection().is_some() {
                self.collections.sidebar_selection.retain(|id| members.contains(id));
                self.collections.sidebar_anchor = self.collections.sidebar_anchor
                    .filter(|id| members.contains(id));
            }
        }
    }

    pub(super) fn open_search_results_page(&mut self, ctx: &egui::Context) {
        let secondary = self.active_secondary && self.secondary.is_some();
        self.planning_view.open = false;
        if self.sidebar_search_collection() != Some(SEARCH_RESULTS) {
            self.set_sidebar_collection(Some(SEARCH_RESULTS));
        }
        self.open_in_pane(Some(SEARCH_RESULTS), secondary);
        if let Some(pane) = &mut self.collections.panes[usize::from(secondary)] {
            pane.saved_results = None;
        }
        self.open_project_search_controls(ctx);
    }

    pub(super) fn open_sidebar_search_group(&mut self) {
        let Some(id) = self.sidebar_search_collection() else {
            return;
        };
        self.open_automatic_editor_item(id, self.sidebar_collection_destination(), None);
    }

    pub(super) fn activate_saved_search(&mut self, id: Uuid) {
        self.set_sidebar_collection(Some(id));
        self.remember_sidebar_collection();
        self.collections.sidebar_reveal = true;
        self.open_automatic_editor_item(id, self.sidebar_collection_destination(), None);
    }

    pub(super) fn restore_active_saved_search(&mut self) {
        if let Some(position) = self.project.organization_state.as_ref()
            .and_then(|organization| organization.sidebar_collection_position)
            && let Some(&tab) = self.sidebar_collection_tabs().get(position)
        {
            self.set_sidebar_collection(tab);
            if let Some(id) = self.sidebar_search_collection().filter(|id| *id != SEARCH_RESULTS) {
                self.open_automatic_editor_item(id, self.sidebar_collection_destination(), None);
            }
            return;
        }
        let Some(id) = self.project.organization_state.as_ref().and_then(|organization| {
            let id = organization.active_saved_search?;
            matches!(organization.collection(id)?.kind, CollectionKind::Search { .. }).then_some(id)
        }) else {
            if let Some((query, _)) = self
                .project
                .organization_state
                .as_ref()
                .and_then(|org| org.search_results.as_ref())
            {
                self.set_sidebar_collection((!query.is_empty()).then_some(SEARCH_RESULTS));
            }
            return;
        };
        self.activate_saved_search(id);
    }

    pub(super) fn collection_sidebar(&mut self, ui: &mut egui::Ui) {
        let reveal = std::mem::take(&mut self.collections.sidebar_reveal);
        egui::CollapsingHeader::new("Collections")
            .open(reveal.then_some(true))
            .show(ui, |ui| {
                self.binder_routing_menu(ui);
                for (id, name) in self.collection_menu_entries() {
                    let response = ui
                        .push_id(id, |ui| {
                            ui.selectable_label(self.collections.sidebar == Some(id), name)
                        })
                        .inner;
                    if self.can_replace_saved_search(id) {
                        response.context_menu(|ui| {
                            if ui.button("Update Saved Search to Use Current Search Settings").clicked() {
                                self.replace_saved_search(id);
                                ui.close();
                            }
                        });
                    }
                    if response.clicked() {
                        self.set_sidebar_collection(Some(id));
                        self.remember_sidebar_collection();
                        self.open_automatic_editor_item(
                            id,
                            self.sidebar_collection_destination(),
                            None,
                        );
                    }
                }
                let Some(id) = self.collections.sidebar else {
                    return;
                };
                if id != SEARCH_RESULTS
                    && ui
                        .indent(("collection actions", id), |ui| {
                            ui.button(crate::tr("Delete Collection")).clicked()
                        })
                        .inner
                    && self.project
                        .organization_state
                        .as_mut()
                        .is_some_and(|organization| organization.remove_collection(id))
                {
                    self.close_deleted_collection(id);
                    self.edited();
                    return;
                }
                let ids = self.collection_members(id);
                let standard = self.standard_collection_items(id).is_some();
                self.collections
                    .sidebar_selection
                    .retain(|id| ids.contains(id));
                ui.indent(id, |ui| {
                    let mut duplicate = None;
                    let mut icon_change = None;
                    let mut row_has_focus = false;
                    let mut trash_clicked = false;
                    let mut trash_inline = false;
                    let selected_members: Vec<_> = ids
                        .iter()
                        .copied()
                        .filter(|id| self.collections.sidebar_selection.contains(id))
                        .collect();
                    let trash_row = self
                        .collections
                        .sidebar_anchor
                        .filter(|anchor| selected_members.contains(anchor))
                        .or_else(|| selected_members.first().copied());
                    let can_trash = standard && self.project.can_trash(&selected_members);
                    egui::ScrollArea::vertical()
                        .id_salt("collection members")
                        .max_height(150.0)
                        .show(ui, |ui| {
                            for &member in &ids {
                                let Some(item) = self.project.get(member) else {
                                    continue;
                                };
                                let response = ui
                                    .push_id(member, |ui| {
                                        let selected =
                                            self.collections.sidebar_selection.contains(&member);
                                        if !standard {
                                            return ui.selectable_label(selected, &item.title);
                                        }
                                        let (location, trashed) =
                                            sidebar_binder_location(&self.project, member);
                                        ui.horizontal(|ui| {
                                            if let Some(icon) = writing_utilities::binder_icon_picker(ui, item, false, trashed) {
                                                icon_change = Some(crate::TreeAction::Icon(member, icon));
                                            }
                                            ui.vertical(|ui| {
                                                let response = ui
                                                    .horizontal(|ui| {
                                                        let mut bounds = ui.available_rect_before_wrap();
                                                        let inline_trash = trash_row == Some(member)
                                                            && bounds.top() >= ui.clip_rect().top()
                                                            && bounds.top() + 24.0 <= ui.clip_rect().bottom()
                                                            && bounds.width() >= 48.0;
                                                        if inline_trash {
                                                            bounds.max.x -= 24.0 + ui.spacing().item_spacing.x;
                                                        }
                                                        let title = ui
                                                            .scope_builder(
                                                                egui::UiBuilder::new()
                                                                    .id_salt("title")
                                                                    .max_rect(bounds),
                                                                |ui| {
                                                                    ui.add(
                                                                        egui::Button::selectable(selected, &item.title)
                                                                            .truncate(),
                                                                    )
                                                                },
                                                            )
                                                            .inner;
                                                        if inline_trash {
                                                            trash_inline = true;
                                                            trash_clicked = ToolbarIcon::Trash
                                                                .action(ui, "Move to Trash", can_trash)
                                                                .clicked();
                                                        }
                                                        title
                                                    })
                                                    .inner;
                                                if !location.is_empty() {
                                                    ui.label(egui::RichText::new(location).weak());
                                                }
                                                response
                                            })
                                            .inner
                                        })
                                        .inner
                                    })
                                    .inner;
                                row_has_focus |= response.has_focus();
                                if response.has_focus() || response.clicked() {
                                    self.opml_focused_editor = None;
                                }
                                if reveal && self.collections.sidebar_anchor == Some(member) {
                                    response.scroll_to_me(Some(egui::Align::Center));
                                }
                                if response.has_focus()
                                    && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::D))
                                {
                                    duplicate = Some(true);
                                }
                                if response.clicked() {
                                    response.request_focus();
                                    row_has_focus |= standard;
                                    update_selection(
                                        &mut self.collections.sidebar_selection,
                                        &mut self.collections.sidebar_anchor,
                                        &ids,
                                        member,
                                        ui.input(|input| input.modifiers),
                                    );
                                }
                                if response.double_clicked()
                                    && let Some(second) = self.sidebar_binder_destination()
                                {
                                    self.open_in_pane(Some(member), second);
                                }
                            }
                        });
                    if let Some(action) = icon_change {
                        self.apply_tree_action(action);
                    }
                    let ordered: Vec<_> = ids
                        .iter()
                        .copied()
                        .filter(|id| self.collections.sidebar_selection.contains(id))
                        .collect();
                    if !standard && ui
                        .add_enabled(
                            !ordered.is_empty(),
                            egui::Button::new("New Collection from Selected Results…"),
                        )
                        .clicked()
                    {
                        self.search.name_collection_from_hits(ordered.clone());
                    }
                    let trash_key = standard && row_has_focus
                        && ui.input_mut(|input| {
                            input.consume_key(Modifiers::COMMAND, Key::Delete)
                                || input.consume_key(Modifiers::COMMAND, Key::Backspace)
                        });
                    let remove_key = standard && row_has_focus
                        && ui.input_mut(|input| {
                            input.modifiers.is_none()
                                && input.consume_key(Modifiers::NONE, Key::Delete)
                        });
                    let (remove, merge, open) = ui.horizontal_wrapped(|ui| {
                        let remove = standard && ToolbarIcon::Unlink
                            .action(ui, "Remove References", !ordered.is_empty())
                            .clicked();
                        if standard && !trash_inline {
                            trash_clicked = ToolbarIcon::Trash
                                .action(ui, "Move to Trash", self.project.can_trash(&ordered))
                                .clicked();
                        }
                        crate::editor_icon_menu(ui, ToolbarIcon::Gear, "Documents", |ui| {
                            duplicate = crate::duplicate_menu(
                                ui,
                                self.project.can_duplicate_items(&ordered),
                            )
                            .or(duplicate);
                        });
                        let merge = ToolbarIcon::Merge
                            .action(ui, "Merge", self.project.can_merge_selected_documents(&ordered))
                            .clicked();
                        let open = ToolbarIcon::SquareArrowUpRightExit
                            .action(ui, "Open Selected", self.collections.sidebar_selection.len() > 1)
                            .clicked();
                        (remove, merge, open)
                    }).inner;
                    if (trash_clicked || trash_key) && self.trash_sidebar_members(id, &ordered) {
                        return;
                    }
                    if remove || remove_key {
                        self.remove_collection_references(id, &ordered);
                        self.collections.sidebar_selection.clear();
                        self.collections.sidebar_anchor = None;
                        return;
                    }
                    if let Some(full) = duplicate {
                        self.request_document_duplication(ordered.clone(), full, Origin::Collection { id, secondary: None });
                    }
                    if merge {
                        self.request_document_merge(
                            ordered.clone(),
                            crate::document_merge::MergeOrigin::CollectionSidebar,
                        );
                        ui.close();
                    }
                    if open {
                        self.open_location(
                            Some(Location {
                                ordinary_selection: false,
                                content: None,
                                primary: id,
                                selection: ordered,
                            }),
                            self.sidebar_collection_destination(),
                        );
                    }
                });
            });
    }

    pub(super) fn close_deleted_collection(&mut self, id: Uuid) {
        if self.collections.sidebar == Some(id) {
            self.show_binder_view();
        } else if self
            .project
            .organization_state
            .as_ref()
            .is_some_and(|organization| organization.sidebar_collection_position.is_some())
        {
            self.remember_sidebar_collection();
        }
        self.collections.sidebar_rows.remove(&id);

        let active = self.active_secondary;
        for secondary in [false, true] {
            let current = if secondary { self.secondary } else { self.selected };
            if current != Some(id) {
                continue;
            }
            self.step_pane_history(secondary, false);
            if self
                .pane_location(secondary)
                .is_some_and(|location| location.primary == id)
            {
                let draft = self.project.items.iter().find(|item| item.kind == Kind::Draft);
                self.open_in_pane(draft.map(|item| item.id), secondary);
            }
        }
        self.active_secondary = active && self.secondary.is_some();
    }

    pub(super) fn sidebar_navigation_is_collection(&self) -> bool {
        self.collections.sidebar.is_some()
    }

    pub(super) fn sidebar_navigation_order(&self) -> Vec<Uuid> {
        if let Some(id) = self.collections.sidebar {
            return self.collection_members(id);
        }
        let roots = self
            .binder_hoist
            .as_ref()
            .and_then(|(id, _)| self.project.get(*id))
            .map_or(self.project.items.as_slice(), |item| {
                item.children.as_slice()
            });
        if self.story_binder.active() {
            return self.story_binder.items(&self.project, roots).into_iter().map(|item| item.id).collect();
        }
        walk(roots).into_iter().map(|item| item.id).collect()
    }

    pub(super) fn collection_members(&self, id: Uuid) -> Vec<Uuid> {
        if self.sidebar_search_collection() == Some(id) {
            self.search.member_ids(&self.project)
        } else if id == SEARCH_RESULTS {
            self.search_collection_criteria(id)
                .map_or_else(Vec::new, |(query, options)| {
                    self.search.fresh_member_ids(&self.project, &query, options)
                })
        } else {
            self.project
                .organization_state
                .as_ref()
                .and_then(|org| org.collection(id))
                .map_or_else(Vec::new, |collection| {
                    members(&self.project, &collection.kind)
                })
        }
    }

    pub(super) fn collection_duplicate_selection(&self, secondary: bool) -> Option<(Uuid, Vec<Uuid>)> {
        let pane = self.collections.panes[usize::from(secondary)].as_ref()?;
        Some((pane.id, self.collection_merge_selection(secondary)?))
    }

    pub(super) fn sidebar_duplicate_selection(&self) -> Option<(Uuid, Vec<Uuid>)> {
        let id = self.collections.sidebar?;
        if self.collections.sidebar_selection.is_empty() {
            return None;
        }
        Some((id, self.collection_members(id).into_iter()
            .filter(|member| self.collections.sidebar_selection.contains(member)).collect()))
    }

    pub(super) fn select_collection_duplicates(&mut self, id: Uuid, secondary: Option<bool>, copies: Vec<Uuid>) {
        let members = self.collection_members(id);
        if let Some(secondary) = secondary {
            let Some(pane) = &mut self.collections.panes[usize::from(secondary)] else { return; };
            if pane.id == id {
                let visible = if pane.subset.is_empty() { &members } else { &pane.subset };
                pane.selection = copies.into_iter().filter(|id| visible.contains(id)).collect();
                pane.anchor = pane.selection.first().copied();
                if let Some(copy) = pane.anchor {
                    self.board.reveal_card(secondary, copy);
                }
            }
        } else if self.collections.sidebar == Some(id) {
            self.collections.sidebar_selection = copies.into_iter().filter(|id| members.contains(id)).collect();
            self.collections.sidebar_anchor = self.collections.sidebar_selection.first().copied();
            self.collections.sidebar_reveal = true;
        }
    }

    fn standard_collection_items(&self, id: Uuid) -> Option<&[Uuid]> {
        let collection = self.project.organization_state.as_ref()?.collection(id)?;
        match &collection.kind {
            CollectionKind::Standard { items } => Some(items),
            CollectionKind::Search { .. } => None,
        }
    }

    fn trash_sidebar_members(&mut self, id: Uuid, selection: &[Uuid]) -> bool {
        if !self
            .standard_collection_items(id)
            .is_some_and(|items| selection.iter().all(|member| items.contains(member)))
            || !self.project.trash(selection)
        {
            return false;
        }

        self.remove_collection_references(id, selection);
        self.collections.sidebar_selection.clear();
        self.collections.sidebar_anchor = None;
        true
    }

    pub(super) fn collection_merge_selection(&self, secondary: bool) -> Option<Vec<Uuid>> {
        let pane = self.collections.panes[usize::from(secondary)].as_ref()?;
        let ordered = self.board.collection_print_ids(
            &self.project,
            pane.id,
            &pane.member_ids(self),
            secondary,
            pane.effective_mode(&self.project) == View::Corkboard,
            pane.view.arrangement,
        );
        Some(
            ordered
                .into_iter()
                .filter(|id| pane.selection.contains(id))
                .collect(),
        )
    }

    pub(super) fn select_collection_merge_survivor(&mut self, secondary: bool, survivor: Uuid) {
        if let Some(pane) = &mut self.collections.panes[usize::from(secondary)] {
            pane.selection = vec![survivor];
            pane.anchor = Some(survivor);
        }
    }

    pub(super) fn select_sidebar_merge_survivor(&mut self, survivor: Uuid) {
        self.collections.sidebar_selection = vec![survivor];
        self.collections.sidebar_anchor = Some(survivor);
    }

    pub(super) fn collection_print_scope(&self, secondary: bool) -> Option<CollectionPrintScope> {
        let pane = self.collections.panes[usize::from(secondary)].as_ref()?;
        let title = if !pane.subset.is_empty() {
            "Multiple Selection"
        } else if pane.id == SEARCH_RESULTS {
            "Search Results"
        } else {
            self.project
                .organization_state
                .as_ref()?
                .collection(pane.id)?
                .name
                .as_str()
        };
        let cards = pane.effective_mode(&self.project) == View::Corkboard;
        let ids = self.board.collection_print_ids(
            &self.project,
            pane.id,
            &pane.member_ids(self),
            secondary,
            cards,
            pane.view.arrangement,
        );
        (!ids.is_empty()).then(|| CollectionPrintScope {
            title: title.to_owned(),
            ids,
            cards,
        })
    }

    pub(super) fn collection_editor_mode(&self, secondary: bool) -> Option<View> {
        self.collections.panes[usize::from(secondary)].as_ref()
            .map(|pane| pane.effective_mode(&self.project))
    }

    pub(super) fn choose_collection_editor_mode(&mut self, secondary: bool, mode: View) -> bool {
        let Some(pane) = self.collections.panes[usize::from(secondary)].as_mut() else {
            return false;
        };
        if mode != View::Document {
            pane.view.set_mode(mode);
            let id = pane.id;
            if pane.subset.is_empty() {
                self.persist_collection_mode(id, secondary, mode);
            }
        }
        true
    }

    fn persist_collection_mode(&mut self, id: Uuid, secondary: bool, mode: View) {
        if id == SEARCH_RESULTS {
            self.collections.search_view.set_mode(mode);
            return;
        }
        let Some(organization) = &mut self.project.organization_state else {
            return;
        };
        let Some(collection) = organization.collection(id) else {
            return;
        };
        let mut view = collection.view;
        let locked = collection.locked_group_view.is_some();
        view.set_mode(mode);
        let changed = organization.set_collection_view(id, view) == Ok(true);
        let lock_changed = locked
            && organization.set_collection_view_lock(id, Some(mode)) == Ok(true);
        if changed || lock_changed {
            self.edited();
        }
        if locked {
            self.set_preferred_group_view(secondary, mode);
        }
    }

    pub(super) fn collection_content(&mut self, ui: &mut egui::Ui, secondary: bool) -> bool {
        let index = usize::from(secondary);
        let Some(pane) = self.collections.panes[index].take() else {
            return false;
        };
        let id = pane.id;
        let collection = self
            .project
            .organization_state
            .as_ref()
            .and_then(|org| org.collection(id));
        if collection.is_none() && id != SEARCH_RESULTS {
            self.scrivenings_sessions[index] = Default::default();
            self.board.leave(secondary);
            ui.label("This collection no longer exists.");
            return true;
        }
        self.media_viewer.leave_pane(secondary);
        let title = collection.map_or_else(
            || "Search Results".to_owned(),
            |collection| collection.name.clone(),
        );
        let subset = !pane.subset.is_empty();
        let ids = pane.member_ids(self);
        let editable = !subset
            && collection.is_some_and(|c| matches!(c.kind, CollectionKind::Standard { .. }));
        let mut pane = pane;
        pane.selection.retain(|id| ids.contains(id));
        let mode = pane.effective_mode(&self.project);
        let previous_arrangement = pane.view.arrangement;
        let mut reveal_tree = false;
        let mut reveal_collection = None;
        let mut copy_to_collection = None;
        let mut create = false;
        let mut remove = false;
        let mut rename = false;
        let selection = pane.selection.clone();
        let sidebar_search = self.sidebar_search_collection();
        let search = &self.search;
        let mut header = |ui: &mut egui::Ui, project: &Project| {
            let targets = project
                .organization_state
                .as_ref()
                .map_or(&[][..], |org| org.collections());
            if id == SEARCH_RESULTS || subset {
                ui.heading(if subset { "Multiple Selection" } else { &title });
            } else {
                let title_button =
                    egui::Button::new(egui::RichText::new(&title).heading()).frame(false);
                rename = ui
                    .add(title_button)
                    .on_hover_text("Rename Collection")
                    .clicked();
            }
            ui.menu_button("Collection", |ui| {
                if id != SEARCH_RESULTS && !subset && ui.button("Rename Collection…").clicked() {
                    rename = true;
                    ui.close();
                }
                if ui
                    .add_enabled(editable, egui::Button::new(crate::tr("Add Item")))
                    .clicked()
                {
                    create = true;
                    ui.close();
                }
                if ui
                    .add_enabled(
                        editable && !selection.is_empty(),
                        egui::Button::new("Remove References"),
                    )
                    .clicked()
                {
                    remove = true;
                    ui.close();
                }
                if ui
                    .add_enabled(
                        !selection.is_empty(),
                        egui::Button::new("Reveal in Project Tree"),
                    )
                    .clicked()
                {
                    reveal_tree = true;
                    ui.close();
                }
                ui.add_enabled_ui(!selection.is_empty(), |ui| {
                    ui.menu_button("Copy to Collection", |ui| {
                        for target in targets {
                            if target.id != id
                                && matches!(target.kind, CollectionKind::Standard { .. })
                                && ui
                                    .push_id(target.id, |ui| ui.button(&target.name))
                                    .inner
                                    .clicked()
                            {
                                copy_to_collection = Some(target.id);
                                ui.close();
                            }
                        }
                    });
                });
                ui.add_enabled_ui(!selection.is_empty(), |ui| {
                    ui.menu_button("Reveal in Collection", |ui| {
                        for target in targets {
                            let members = if sidebar_search == Some(target.id) {
                                search.member_ids(project)
                            } else {
                                members(project, &target.kind)
                            };
                            let eligible = selection.iter().all(|id| members.contains(id));
                            if ui
                                .push_id(target.id, |ui| {
                                    ui.add_enabled(eligible, egui::Button::new(&target.name))
                                })
                                .inner
                                .clicked()
                            {
                                reveal_collection = Some(target.id);
                                ui.close();
                            }
                        }
                    });
                });
            });
        };
        pane.view.set_mode(mode);
        let previous_defaults = self.preferences.group_filter_defaults;
        if mode == View::Scrivenings {
            ui.horizontal_wrapped(|ui| header(ui, &self.project));
        }
        let outcome = if mode == View::Scrivenings {
            self.board.leave(secondary);
            let sections = ids.iter().copied()
                .filter(|&id| self.project.get(id).is_some_and(scrivenings::has_manuscript))
                .map(|id| scrivenings::Section { id, depth: 0 })
                .collect();
            self.render_scrivenings(
                ui,
                sections,
                ("collection text", id, secondary),
                secondary,
                pane.anchor,
                false,
                None,
            );
            crate::board_view::BoardOutcome::default()
        } else {
            self.scrivenings_sessions[index] = Default::default();
            ui
                .push_id(("collection", id, secondary), |ui| {
                    self.board.draw_collection_with_header(
                        ui,
                        &mut self.project,
                        CollectionBoard {
                            id,
                            members: &ids,
                            selected: &pane.selection,
                            secondary,
                            cards: mode == View::Corkboard,
                            editable,
                            arrangement: &mut pane.view.arrangement,
                        },
                        &mut self.preferences.group_filter_defaults,
                        header,
                    )
                })
                .inner
        };
        if self.preferences.group_filter_defaults != previous_defaults {
            self.persist_preferences();
        }
        self.edit_outline_target(outcome.target_edit);
        if outcome.custom_columns_settings {
            self.project_settings.open_custom_fields(&self.project);
        }
        if outcome.custom_metadata_changed {
            self.refresh_project_search(true);
        }
        self.apply_outline_compile_inclusion(outcome.compile_inclusion, ui.ctx());
        if outcome.changed {
            self.edited();
        }
        let mut shortcuts = false;
        let mut duplicate_order = Vec::new();
        if let Some(interaction) = outcome.collection {
            shortcuts = interaction.keyboard_ready;
            if let Some(selection) = interaction.restored_selection {
                pane.anchor = selection.first().copied();
                pane.selection = selection;
            }
            if let Some((member, modifiers)) = interaction.clicked {
                update_selection(
                    &mut pane.selection,
                    &mut pane.anchor,
                    &interaction.display_order,
                    member,
                    modifiers,
                );
            }
            duplicate_order = interaction.display_order.into_iter()
                .filter(|id| pane.selection.contains(id)).collect();
            if let Some((source, destination)) = interaction.rearranged {
                self.reorder_collection(id, source, destination);
            }
        }
        if pane.view.arrangement != previous_arrangement && !subset {
            if id == SEARCH_RESULTS {
                self.collections.search_view = pane.view;
            } else if let Some(organization) = &mut self.project.organization_state
                && let Some(collection) = organization.collection(id)
            {
                let mut view = collection.view;
                view.arrangement = pane.view.arrangement;
                if organization.set_collection_view(id, view) == Ok(true) {
                    self.edited();
                }
            }
        }
        let selection = pane.selection.clone();
        self.collections.panes[index] = Some(pane);
        self.queue_copyholder_context(secondary, outcome.copyholder_selection);
        if let Some(crate::TreeAction::Duplicate(focused, full)) = outcome.action {
            if !duplicate_order.contains(&focused) {
                duplicate_order = vec![focused];
            }
            self.request_document_duplication(duplicate_order, full, Origin::Collection { id, secondary: Some(secondary) });
        }
        if rename {
            self.collections.rename = Some((id, title));
        }
        if create {
            self.create_collection_item(id, secondary);
        }
        if !selection.is_empty() && secondary == self.active_secondary && shortcuts {
            if ui.input_mut(|input| {
                input.consume_key(Modifiers::COMMAND, Key::Delete)
                    || input.consume_key(Modifiers::COMMAND, Key::Backspace)
            }) {
                self.trash_collection_items(&selection, secondary);
                return true;
            }
            if ui.input_mut(|input| {
                input.consume_key(Modifiers::NONE, Key::Delete)
                    || input.consume_key(Modifiers::NONE, Key::Backspace)
            }) {
                if editable {
                    remove = true;
                } else {
                    crate::beep();
                }
            }
        }
        if let Some(target) = copy_to_collection {
            self.copy_collection_references(target, &selection);
        }
        if remove {
            self.remove_collection_references(id, &selection);
        }
        if reveal_tree {
            self.reveal_collection_in_tree(&selection);
        } else if let Some(target) = reveal_collection {
            self.reveal_collection_members(target, &selection, secondary);
        } else if let Some(opened) = outcome.opened {
            let other = self.link_selection && self.secondary.is_some();
            self.open_automatic_editor_item(
                opened,
                if other { !secondary } else { secondary },
                Some(secondary),
            );
        }
        true
    }

    fn reorder_collection(&mut self, id: Uuid, source: Uuid, destination: Uuid) {
        if let Some(organization) = &mut self.project.organization_state
            && let Some(CollectionKind::Standard { items }) =
                organization.collection(id).map(|c| &c.kind)
            && let Some(index) = items.iter().position(|id| *id == destination)
            && organization.move_collection_item(id, source, index).is_ok()
        {
            self.edited();
        }
    }

    pub(super) fn copy_collection_references(&mut self, target: Uuid, selection: &[Uuid]) {
        let Some(organization) = &mut self.project.organization_state else {
            return;
        };
        let mut changed = false;
        for &member in selection {
            changed |= organization.add_collection_item(target, member).unwrap_or(false);
        }
        if changed {
            self.edited();
        }
    }

    fn remove_collection_references(&mut self, id: Uuid, selection: &[Uuid]) {
        let Some(organization) = &mut self.project.organization_state else {
            return;
        };
        let mut changed = false;
        for member in selection {
            changed |= organization.remove_collection_item(id, *member) == Ok(true);
        }
        if changed {
            self.edited();
        }
    }

    fn trash_collection_items(&mut self, selection: &[Uuid], secondary: bool) {
        if self.project.trash(selection) {
            self.edited();
            let trash = self
                .project
                .items
                .iter()
                .find(|item| item.kind == Kind::Trash)
                .map(|item| item.id);
            self.open_in_pane(trash, secondary);
        }
    }

    fn reveal_collection_in_tree(&mut self, selection: &[Uuid]) {
        let Some(&primary) = selection.last() else {
            return;
        };
        let paths: Vec<_> = selection
            .iter()
            .filter_map(|id| ancestor_path(&self.project, *id))
            .collect();
        self.binder_hoist = None;
        let mut changed = false;
        for ancestor in paths.into_iter().flatten() {
            if let Some(item) = self.project.get_mut(ancestor)
                && !item.expanded
            {
                item.expanded = true;
                changed = true;
            }
        }
        if changed {
            self.edited();
        }
        self.dismiss_project_search();
        self.binder_reveal_selection = None;
        self.tree_reveal = Some((vec![primary], false));
        let selection = if selection.len() < 2 {
            Vec::new()
        } else {
            selection.to_vec()
        };
        self.open_location(Some(Location { primary, selection, ordinary_selection: false, content: None }), false);
    }

    fn reveal_collection_members(&mut self, target: Uuid, selection: &[Uuid], secondary: bool) {
        self.open_in_pane(Some(target), secondary);
        self.set_sidebar_collection(Some(target));
        self.collections.sidebar_selection = selection.to_vec();
        self.collections.sidebar_anchor = selection.last().copied();
        self.collections.sidebar_reveal = true;
        if let Some(pane) = &mut self.collections.panes[usize::from(secondary)] {
            pane.selection = selection.to_vec();
            pane.anchor = selection.last().copied();
        }
    }

    fn create_collection_item(&mut self, collection: Uuid, secondary: bool) {
        let Some((item, notice)) = create_item(&mut self.project, collection) else {
            return;
        };
        if let Some(pane) = &mut self.collections.panes[usize::from(secondary)] {
            pane.selection = vec![item];
            pane.anchor = Some(item);
        }
        if !self.preferences.suppress_collection_storage_notice {
            self.collections.storage_notice = notice;
        }
        self.edited();
    }

    pub(super) fn collection_dialogs(&mut self, ctx: &egui::Context) {
        if let Some((id, mut title)) = self.collections.rename.take() {
            let mut open = true;
            let mut cancel = false;
            let mut rename = false;
            egui::Window::new("Rename Collection")
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    let field = ui.text_edit_singleline(&mut title);
                    rename = !title.trim().is_empty()
                        && (ui.button("Rename").clicked()
                            || (field.lost_focus()
                                && ui.input(|input| input.key_pressed(Key::Enter))));
                    cancel = ui.button("Cancel").clicked();
                });
            if rename {
                if let Some(organization) = &mut self.project.organization_state
                    && organization.rename_collection(id, title.trim()).is_ok()
                {
                    self.edited();
                }
            } else if open && !cancel {
                self.collections.rename = Some((id, title));
            }
        }
        if let Some(folder) = self.collections.storage_notice.take() {
            let mut open = true;
            let mut done = false;
            let before = self.preferences.suppress_collection_storage_notice;
            egui::Window::new("Collection Storage")
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "New items for this collection are stored in {folder}."
                    ));
                    ui.checkbox(
                        &mut self.preferences.suppress_collection_storage_notice,
                        "Do not show again",
                    );
                    done = ui.button("OK").clicked();
                });
            if before != self.preferences.suppress_collection_storage_notice {
                self.persist_preferences();
            }
            if open && !done {
                self.collections.storage_notice = Some(folder);
            }
        }
    }
}

fn create_item(project: &mut Project, id: Uuid) -> Option<(Uuid, Option<String>)> {
    let collection = project.organization_state.as_ref()?.collection(id)?;
    if !matches!(collection.kind, CollectionKind::Standard { .. }) {
        return None;
    }
    let title = format!("{} (Unsorted)", collection.name);
    let folder = project
        .items
        .iter()
        .filter(|root| !matches!(root.kind, Kind::Draft | Kind::Trash))
        .find_map(|root| {
            walk(std::slice::from_ref(root))
                .into_iter()
                .find(|item| {
                    item.title == title && (item.kind == Kind::Folder
                        || (item.kind == Kind::Text && !item.children.is_empty()))
                })
                .map(|item| item.id)
        });
    let (folder, notice) = if let Some(folder) = folder {
        (folder, None)
    } else {
        let index = project
            .items
            .iter()
            .position(|item| item.kind == Kind::Trash)?;
        let folder = Item::new(&title, Kind::Text);
        let id = folder.id;
        project.items.insert(index, folder);
        (id, Some(title))
    };
    let item = project.add_text_child_from_template(folder, "Untitled Text", NewDocument::Inherit)?;
    project
        .organization_state
        .as_mut()?
        .add_collection_item(id, item)
        .ok()?;
    Some((item, notice))
}

#[cfg(test)]
mod tests {
    mod trash_membership;

    use super::*;
    use scribbler::{
        group_views::CardPosition,
        organization::OrganizationError,
        project_search::{SearchField, SearchOptions},
    };

    fn fixture() -> (Workspace, [Uuid; 3], [Uuid; 3]) {
        let mut workspace = Workspace::blank();
        let mut ids = [Uuid::nil(); 3];
        let mut parents = [Uuid::nil(); 3];
        for (index, title) in ["A", "B", "C"].into_iter().enumerate() {
            let mut folder = Item::new(format!("Folder {title}"), Kind::Folder);
            let item = Item::new(title, Kind::Text);
            parents[index] = folder.id;
            ids[index] = item.id;
            folder.children.push(item);
            workspace.project.items[0].children.push(folder);
        }
        (workspace, ids, parents)
    }

    fn collection(workspace: &mut Workspace, title: &str, kind: CollectionKind) -> Uuid {
        workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .create_collection(title, kind)
    }

    fn standard(workspace: &mut Workspace, title: &str, items: Vec<Uuid>) -> Uuid {
        collection(workspace, title, CollectionKind::Standard { items })
    }

    fn saved_search(workspace: &mut Workspace, query: &str) -> Uuid {
        collection(
            workspace,
            "Saved",
            CollectionKind::search_with_options(
                query,
                SearchOptions {
                    field: SearchField::Title,
                    ..Default::default()
                },
            ),
        )
    }

    #[test]
    fn collections_icon_opens_picker_in_target_editor() {
        let (mut workspace, [first, second, _], _) = fixture();
        let named = standard(&mut workspace, "Reference Group", vec![second]);
        saved_search(&mut workspace, "B");
        workspace.open_in_pane(Some(first), false);
        workspace.open_in_pane(Some(second), true);

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| workspace.editor_collections_icon(ui, true),
            )
        };
        let position = |output: &egui::FullOutput, name: &str| {
            crate::toolbar_icons::control_position(output, name)
                .unwrap_or_else(|| panic!("missing control {name}"))
        };
        let click = |pos, pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let output = frame(vec![]);
        let control = position(&output, "Collections");
        frame(click(control, true));
        frame(click(control, false));
        let output = frame(vec![]);
        position(&output, "Search Results");
        position(&output, "Saved");
        let option = position(&output, "Reference Group");
        frame(click(option, true));
        frame(click(option, false));

        assert_eq!(workspace.selected, Some(first));
        assert_eq!(workspace.collection_location(true).unwrap().primary, named);
    }

    #[test]
    fn ddm_t01_collection_display_and_membership_order() {
        use crate::document_duplicate::tests::{fixture, titles, add_prior_edit};
        for full in [false, true] {
            let (mut workspace, draft, ids) = fixture(&["A", "Keep", "B", "C"]);
            let order = vec![ids[2], ids[1], ids[0], ids[3]];
            let collection = standard(&mut workspace, "Reordered", order.clone());
            workspace.open_in_pane(Some(collection), false);
            add_prior_edit(&mut workspace);
            let pane = workspace.collections.panes[0].as_mut().unwrap();
            for (id, modifiers) in [(ids[0], Modifiers::NONE), (ids[2], Modifiers::COMMAND)] {
                update_selection(&mut pane.selection, &mut pane.anchor, &order, id, modifiers);
            }
            let (id, selected) = workspace.collection_duplicate_selection(false).unwrap();
            assert_eq!(selected, [ids[2], ids[0]]);
            workspace.request_document_duplication(selected, full, Origin::Collection { id, secondary: Some(false) });
            let titles_of_copies = if full { ["B-1", "A-1"] } else { ["B", "A"] };
            assert_eq!(titles(&workspace.project, draft), ["A", titles_of_copies[0], titles_of_copies[1], "Keep", "B", "C"]);
            let copies = &workspace.collections.panes[0].as_ref().unwrap().selection;
            assert_eq!(copies.len(), 2);
            assert_eq!(workspace.collection_members(id), [ids[2], ids[1], ids[0], copies[0], copies[1], ids[3]]);
            assert_eq!(workspace.collections.panes[0].as_ref().unwrap().id, collection);
            assert!(!workspace.can_replay_binder_history(false));
        }
    }

    #[test]
    fn dm_t01_collection_display_order_overrides_click_and_binder_order() {
        use crate::document_merge::tests::{documents, in_trash, run, saved};
        let (mut workspace, _, ids) = documents(&["first", "unrelated", "last"]);
        let [a, unrelated, b] = ids.as_slice() else {
            unreachable!()
        };
        let members = vec![*b, *unrelated, *a];
        let collection = collection(
            &mut workspace,
            "Reverse",
            CollectionKind::Standard {
                items: members.clone(),
            },
        );
        workspace.open_in_pane(Some(collection), false);
        let pane = workspace.collections.panes[0].as_mut().unwrap();
        for (index, id) in [*a, *b].into_iter().enumerate() {
            update_selection(
                &mut pane.selection,
                &mut pane.anchor,
                &members,
                id,
                if index == 0 {
                    Modifiers::NONE
                } else {
                    Modifiers::COMMAND
                },
            );
        }
        let path = saved(&mut workspace);
        let (ordered, origin) = workspace.active_merge_selection();
        assert_eq!(ordered, [*b, *a]);
        workspace.request_document_merge(ordered, origin);
        run(
            &mut workspace,
            &egui::Context::default(),
            Default::default(),
        );
        assert_eq!(workspace.problem, None);
        assert_eq!(
            workspace.collections.panes[0].as_ref().unwrap().selection,
            [*b]
        );
        let reopened = Project::read(&path).unwrap();
        assert_eq!(reopened.get(*b).unwrap().text, "last\n\nfirst");
        assert!(in_trash(&reopened, *a));
        assert_eq!(reopened.get(*unrelated).unwrap().text, "unrelated");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn quick_reference_space_opens_eligible_rows_in_binder_order_without_changing_split() {
        use crate::{TreeAction, item_button};

        let (mut workspace, [manuscript, reference, text], parents) = fixture();
        workspace.project.get_mut(parents[2]).unwrap().expanded = true;
        let root = workspace.project.items[0].id;
        workspace.project.items[0].expanded = true;
        let pdf = Item::new("PDF", Kind::Text);
        let pdf_id = workspace.project.add_after(pdf, text).unwrap();
        workspace.open_in_pane(Some(manuscript), false);
        workspace.open_in_pane(Some(reference), true);
        workspace.stacked = true;
        workspace.collections.routing = SidebarRouting::Neither;
        let panes = [
            workspace.pane_location(false),
            workspace.pane_location(true),
        ];
        let visible = [root, manuscript, reference, text, pdf_id];
        workspace.select_binder_row(pdf_id, Modifiers::NONE, &visible);
        workspace.select_binder_row(text, Modifiers::COMMAND, &visible);
        workspace.select_binder_row(root, Modifiers::COMMAND, &visible);

        let ctx = egui::Context::default();
        let frame = |input| {
            let mut chosen = None;
            let mut action = None;
            let mut row = None;
            let _ = ctx.run_ui(input, |ui| {
                row = Some(
                    item_button(
                        ui,
                        workspace.project.get(root).unwrap(),
                        Some(root),
                        &mut chosen,
                        &mut action,
                        false,
                        Default::default(),
                        true,
                        false,
                        false,
                    )
                    .id,
                );
            });
            (row.unwrap(), chosen, action)
        };
        let space = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Space,
                physical_key: Some(Key::Space),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let (row, _, _) = frame(Default::default());
        assert!(frame(space()).2.is_none());
        ctx.memory_mut(|memory| memory.request_focus(row));
        let (_, chosen, action) = frame(space());
        assert!(chosen.is_none());
        let action = action.unwrap();
        assert!(matches!(action, TreeAction::ReferenceSelection(id) if id == root));
        workspace.apply_tree_action(action);
        assert_eq!(
            workspace.reference_panels.open_items().collect::<Vec<_>>(),
            [text, pdf_id]
        );
        assert_eq!(
            [
                workspace.pane_location(false),
                workspace.pane_location(true)
            ],
            panes
        );
        assert!(workspace.stacked && workspace.active_secondary);
    }

    #[test]
    fn collection_split_navigation_keeps_independent_whole_and_subset_scopes() {
        let (mut workspace, [a, b, c], parents) = fixture();
        let collection = standard(&mut workspace, "Ordered", vec![c, a, b]);
        workspace.open_in_pane(Some(a), true);
        workspace.collections.routing = SidebarRouting::Neither;
        assert_eq!(workspace.sidebar_binder_destination(), None);
        let destination = workspace.sidebar_collection_destination();
        assert!(destination);
        workspace.open_in_pane(Some(collection), destination);
        workspace.open_location(
            Some(Location {
                ordinary_selection: false,
                content: None,
                primary: collection,
                selection: vec![a, b],
            }),
            false,
        );

        assert!(
            workspace
                .collection_location(true)
                .unwrap()
                .selection
                .is_empty()
        );
        assert_eq!(
            workspace.collection_location(false).unwrap().selection,
            [a, b]
        );
        assert_eq!(workspace.collection_members(collection), [c, a, b]);
        for (id, parent) in [a, b, c].into_iter().zip(parents) {
            assert_eq!(
                ancestor_path(&workspace.project, id).unwrap().last(),
                Some(&parent)
            );
        }
    }

    #[test]
    fn collection_board_order_persists_without_reordering_binder_items() {
        let (mut workspace, [a, b, c], parents) = fixture();
        let collection = standard(&mut workspace, "Ordered", vec![c, a, b]);
        workspace.reorder_collection(collection, a, c);
        assert_eq!(workspace.collection_members(collection), [a, c, b]);

        let position = CardPosition::new(0, 130);
        workspace
            .project
            .group_views
            .move_card(collection, a, position);
        assert!(workspace.project.commit_collection_board_order(collection));
        assert_eq!(workspace.collection_members(collection), [c, b, a]);
        assert_eq!(
            workspace.project.group_views.position(collection, a, 2),
            position
        );
        assert_eq!(
            workspace.project.group_views.position(parents[0], a, 0),
            CardPosition::new(0, 0)
        );
        let restored: Project =
            serde_json::from_value(serde_json::to_value(&workspace.project).unwrap()).unwrap();
        assert_eq!(restored.group_views.position(collection, a, 2), position);
        for (id, parent) in [a, b, c].into_iter().zip(parents) {
            assert_eq!(ancestor_path(&restored, id).unwrap().last(), Some(&parent));
        }
    }

    #[test]
    fn ssu_replaces_named_criteria_without_selecting_target_or_requiring_hits() {
        let (mut workspace, [a, _, _], _) = fixture();
        let id = saved_search(&mut workspace, "before");
        workspace.project.get_mut(a).unwrap().title = "Café".into();
        let options = SearchOptions {
            field: SearchField::Title,
            mode: scribbler::project_search::SearchMatch::Exact,
            ..Default::default()
        };
        for (query, expected) in [("Café", vec![a]), ("Missing", vec![])] {
            workspace.start_project_search(query.into(), options.clone());
            assert!(workspace.can_replace_saved_search(id));
            workspace.replace_saved_search(id);
            assert_eq!(workspace.sidebar_search_collection(), Some(SEARCH_RESULTS));
            assert_eq!(workspace.collection_members(id), expected);
            assert_eq!(workspace.search_collection_criteria(id), Some((query.into(), options.clone())));
        }
        workspace.search.query.clear();
        workspace.update_project_search(crate::search_view::SearchControls {
            submit: true,
            ..Default::default()
        });
        assert_eq!(workspace.sidebar_search_collection(), None);
        assert!(!workspace.can_replace_saved_search(id));
        let mut reopened = Workspace::blank();
        reopened.project = serde_json::from_value(
            serde_json::to_value(&workspace.project).unwrap(),
        ).unwrap();
        reopened.restore_active_saved_search();
        reopened.activate_saved_search(id);
        assert_eq!(reopened.search.query, "Missing");
        assert_eq!(reopened.search.options, options);
        assert!(reopened.collection_members(id).is_empty());
    }

    #[test]
    fn csm_sidebar_targets_reverse_tab_order_and_duplicate_names_by_id() {
        let (mut workspace, [a, b, c], _) = fixture();
        let first = standard(&mut workspace, "Same", vec![a]);
        let second = standard(&mut workspace, "Same", vec![b]);
        let saved = saved_search(&mut workspace, "needle");
        workspace.project.get_mut(c).unwrap().title = "needle".into();
        workspace.open_in_pane(Some(a), false);
        workspace.open_in_pane(Some(b), true);
        workspace.binder_visible = false;
        workspace.active_secondary = true;
        assert_eq!(
            workspace.sidebar_collection_menu_entries().into_iter()
                .map(|(id, _)| id).collect::<Vec<_>>(),
            [Some(saved), Some(second), Some(first), Some(SEARCH_RESULTS), None],
        );
        for (id, member) in [(second, b), (first, a), (saved, c)] {
            workspace.switch_sidebar_collection(Some(id));
            assert_eq!(workspace.collections.sidebar, Some(id));
            assert_eq!(workspace.collection_members(id), [member]);
        }
        workspace.switch_sidebar_collection(None);
        assert_eq!(workspace.collections.sidebar, None);
        assert_eq!(workspace.selected, Some(a));
        assert_eq!(workspace.secondary, Some(b));
        assert!(!workspace.binder_visible);
        assert!(workspace.active_secondary);
        workspace.open_in_pane(Some(second), true);
        assert_eq!(workspace.collection_location(true).unwrap().primary, second);
        assert_eq!(workspace.collections.sidebar, None);
    }

    #[test]
    fn cc_sidebar_cycle_wraps_and_preserves_editor_and_hidden_sidebar() {
        let (mut workspace, [a, b, c], _) = fixture();
        workspace.open_in_pane(Some(a), false);
        workspace.open_in_pane(Some(b), true);
        workspace.active_secondary = true;
        workspace.binder_visible = false;
        let first = standard(&mut workspace, "First", vec![a]);
        let middle = standard(&mut workspace, "Middle", vec![b, c]);
        let last = saved_search(&mut workspace, "new match");
        workspace.set_sidebar_collection(Some(middle));
        workspace.collections.sidebar_selection = vec![c];
        workspace.collections.sidebar_anchor = Some(c);

        workspace.cycle_sidebar_collection(true);
        assert_eq!(workspace.sidebar_search_collection(), Some(last));
        workspace.project.get_mut(a).unwrap().title = "new match".into();
        workspace.cycle_sidebar_collection(false);
        assert_eq!(workspace.collections.sidebar_selection, [c]);
        workspace.cycle_sidebar_collection(true);
        assert_eq!(workspace.collection_members(last), [a]);
        workspace.cycle_sidebar_collection(true);
        assert_eq!(workspace.collections.sidebar, None);
        workspace.cycle_sidebar_collection(true);
        assert_eq!(workspace.collections.sidebar, Some(SEARCH_RESULTS));
        workspace.cycle_sidebar_collection(true);
        assert_eq!(workspace.collections.sidebar, Some(first));
        assert_eq!(workspace.selected, Some(a));
        assert_eq!(workspace.secondary, Some(b));
        assert!(workspace.active_secondary);
        assert!(!workspace.binder_visible);

        let mut reopened = Workspace::blank();
        reopened.project = serde_json::from_value(
            serde_json::to_value(&workspace.project).unwrap(),
        ).unwrap();
        reopened.restore_active_saved_search();
        assert_eq!(reopened.collections.sidebar, Some(first));
        let mut blank = Workspace::blank();
        blank.cycle_sidebar_collection(false);
        assert_eq!(blank.collections.sidebar, Some(SEARCH_RESULTS));
        blank.cycle_sidebar_collection(true);
        assert_eq!(blank.collections.sidebar, None);
    }

    #[test]
    fn ssc_saved_search_freeze_preserves_order_and_separates_builtin_results() {
        let (mut workspace, [a, b, c], parents) = fixture();
        workspace.project.get_mut(a).unwrap().title = "Match Z".into();
        workspace.project.get_mut(b).unwrap().title = "Match A".into();
        let options = SearchOptions {
            field: SearchField::Title,
            order: scribbler::project_search::SearchOrder::TitleAscending,
            ..Default::default()
        };
        workspace.start_project_search("Match".into(), options.clone());
        let saved = collection(
            &mut workspace,
            "Frozen",
            CollectionKind::search_with_options("Match", options.clone()),
        );
        workspace.activate_saved_search(saved);
        assert_eq!(workspace.collection_members(saved), [b, a]);
        workspace.search.name_collection_from_hits(vec![a]);
        assert!(workspace.accept_saved_search_name(|| panic!("default name is valid")));
        let separate = workspace.project.organization_state.as_ref().unwrap()
            .collections().last().unwrap().id;
        assert_eq!(workspace.sidebar_search_collection(), Some(saved));
        assert_eq!(workspace.collection_members(separate), [a]);
        workspace.freeze_sidebar_search(saved);
        assert!(workspace.dirty());
        assert_eq!(workspace.collections.sidebar_selection, [b]);
        assert_eq!(workspace.collections.sidebar_anchor, Some(b));
        assert_eq!(workspace.sidebar_search_collection(), None);
        assert!(!workspace.can_replay_binder_history(false));

        workspace.project.get_mut(a).unwrap().title = "Renamed".into();
        workspace.project.get_mut(c).unwrap().title = "Match B".into();
        assert_eq!(workspace.collection_members(saved), [b, a]);
        assert_eq!(workspace.collection_members(SEARCH_RESULTS), [b, c]);
        workspace.reorder_collection(saved, a, b);
        let project: Project =
            serde_json::from_value(serde_json::to_value(&workspace.project).unwrap()).unwrap();
        let organization = project.organization_state.as_ref().unwrap();
        assert_eq!(organization.active_saved_search, None);
        let frozen = organization.collection(saved).unwrap();
        assert_eq!(frozen.name, "Frozen");
        assert_eq!(frozen.kind, CollectionKind::Standard { items: vec![a, b] });
        for (id, parent) in [a, b, c].into_iter().zip(parents) {
            assert_eq!(ancestor_path(&project, id).unwrap().last(), Some(&parent));
        }

        let empty = saved_search(&mut workspace, "no hits");
        workspace.activate_saved_search(empty);
        workspace.freeze_sidebar_search(empty);
        assert_eq!(workspace.standard_collection_items(empty), Some([].as_slice()));
        assert!(workspace.collections.sidebar_selection.is_empty());
    }

    #[test]
    fn collection_history_replays_saved_search_using_current_titles() {
        let (mut workspace, [a, b, c], _) = fixture();
        let saved = saved_search(&mut workspace, "match");
        let blank = saved_search(&mut workspace, "");
        workspace.search.query = "Binder search".into();
        workspace.search.options.case_sensitive = true;
        workspace.project.get_mut(a).unwrap().title = "First match".into();
        workspace.open_in_pane(Some(saved), false);
        assert_eq!(workspace.collection_members(saved), [a]);
        workspace.open_in_pane(Some(c), false);
        workspace.project.get_mut(b).unwrap().title = "Second match".into();
        workspace.step_pane_history(false, false);
        assert_eq!(workspace.collection_location(false).unwrap().primary, saved);
        assert_eq!(workspace.collection_members(saved), [a, b]);
        workspace.step_pane_history(false, true);
        assert_eq!(workspace.selected, Some(c));
        assert_eq!(workspace.search.query, "Binder search");
        assert!(workspace.search.options.case_sensitive);
        assert!(workspace.collection_members(blank).is_empty());
        assert!(matches!(
            serde_json::from_str::<CollectionKind>(r#"{"type":"search"}"#).unwrap(),
            CollectionKind::Search { query, .. } if query.is_empty()
        ));
    }

    #[test]
    fn collection_creation_reuses_eligible_folder_and_reference_removal_keeps_item() {
        let (mut workspace, [a, _, _], _) = fixture();
        let existing = standard(&mut workspace, "Existing", vec![a]);
        let missing = standard(&mut workspace, "Missing", vec![]);
        let folder = Item::new("Existing (Unsorted)", Kind::Folder);
        let folder_id = folder.id;
        workspace.project.items[1].children.push(folder);
        workspace.project.items[0]
            .children
            .push(Item::new("Missing (Unsorted)", Kind::Folder));

        let (first, notice) = create_item(&mut workspace.project, existing).unwrap();
        assert!(notice.is_none());
        assert_eq!(
            ancestor_path(&workspace.project, first).unwrap().last(),
            Some(&folder_id)
        );
        let direct = workspace
            .project
            .add_text_from_template(Some(folder_id), "Direct", NewDocument::Blank)
            .unwrap();
        assert_eq!(workspace.collection_members(existing), [a, first]);
        assert!(workspace.project.get(direct).is_some());
        let (second, notice) = create_item(&mut workspace.project, missing).unwrap();
        assert_eq!(notice.as_deref(), Some("Missing (Unsorted)"));
        let roots = &workspace.project.items;
        let index = roots
            .iter()
            .position(|root| root.kind == Kind::Trash)
            .unwrap();
        assert_eq!(roots[index - 1].title, "Missing (Unsorted)");
        assert_eq!(roots[index - 1].children[0].id, second);
        assert_eq!(workspace.collection_members(missing), [second]);
        workspace.remove_collection_references(existing, &[first]);
        assert_eq!(workspace.collection_members(existing), [a]);
        assert!(workspace.project.get(first).is_some());
    }

    #[test]
    fn collection_saved_search_rejects_membership_mutations_and_allows_project_trash() {
        let (mut workspace, [a, b, _], _) = fixture();
        workspace.project.get_mut(a).unwrap().title = "Hit A".into();
        workspace.project.get_mut(b).unwrap().title = "Hit B".into();
        let saved = saved_search(&mut workspace, "Hit");
        assert!(create_item(&mut workspace.project, saved).is_none());
        let organization = workspace.project.organization_state.as_mut().unwrap();
        assert_eq!(
            organization.add_collection_item(saved, a),
            Err(OrganizationError::WrongCollectionKind)
        );
        assert_eq!(
            organization.remove_collection_item(saved, a),
            Err(OrganizationError::WrongCollectionKind)
        );
        assert_eq!(
            organization.move_collection_item(saved, a, 1),
            Err(OrganizationError::WrongCollectionKind)
        );
        organization
            .set_collection_view(
                saved,
                CollectionView {
                    outline: true,
                    arrangement: CardArrangement::Freeform,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            organization.collection(saved).unwrap().view.arrangement,
            CardArrangement::Linear
        );
        assert_eq!(workspace.collection_members(saved), [a, b]);
        workspace.trash_collection_items(&[a], false);
        let trash = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Trash)
            .unwrap();
        assert_eq!(trash.children[0].id, a);
        assert_eq!(workspace.collection_members(saved), [b, a]);
        workspace
            .project
            .organization_state
            .as_mut()
            .unwrap()
            .update_search_options(
                saved,
                SearchOptions {
                    exclude_trash: true,
                    ..SearchOptions::default()
                },
            )
            .unwrap();
        assert_eq!(workspace.collection_members(saved), [b]);
    }

    #[test]
    fn reveal_draft_returns_to_full_binder_without_navigating_locked_editor() {
        let (mut workspace, [a, b, _], _) = fixture();
        let draft = workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Draft)
            .unwrap();
        draft.title = "Book".into();
        let draft = draft.id;
        workspace.project.items.push(Item::new("Draft", Kind::Folder));
        let collection = standard(&mut workspace, "Collection", vec![a, b]);
        workspace.open_in_pane(Some(a), false);
        workspace.editor_lock.panes[0] = true;
        let before = workspace.pane_location(false);
        for sidebar in [Some(collection), Some(SEARCH_RESULTS), None] {
            workspace.set_sidebar_collection(sidebar);
            workspace.binder_visible = false;
            workspace.binder_hoist = Some((b, Default::default()));
            workspace.reveal_draft(draft);
            assert!(workspace.binder_visible);
            assert!(workspace.binder_hoist.is_none());
            assert!(workspace.collections.sidebar.is_none());
            assert!(workspace.search.query.is_empty());
            assert_eq!(workspace.binder_reveal_selection, Some(draft));
            assert_eq!(workspace.tree_reveal, Some((vec![draft], true)));
            assert_eq!(workspace.pane_location(false), before);
            assert_eq!(workspace.collection_members(collection), [a, b]);
        }
    }

    #[test]
    fn quick_reference_reveal_qrv_t02_returns_from_sidebar_collection() {
        let (mut workspace, [a, b, _], _) = fixture();
        let collection = standard(&mut workspace, "Collection", vec![a, b]);
        workspace.reveal_collection_members(collection, &[a], false);
        let editor = workspace.pane_location(false);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            workspace.reveal_reference_in_binder(ui.ctx(), egui::ViewportId::ROOT, Some(b));
        });
        assert!(workspace.collections.sidebar.is_none());
        assert!(workspace.collections.sidebar_selection.is_empty());
        assert_eq!(workspace.binder_reveal_selection, Some(b));
        assert_eq!(workspace.pane_location(false), editor);
    }

    #[test]
    fn collection_reveal_and_rename_keep_underlying_identities() {
        let (mut workspace, [a, b, _], parents) = fixture();
        let first = standard(&mut workspace, "First", vec![a, b]);
        let second = standard(&mut workspace, "Other", vec![b, a]);
        workspace.open_in_pane(Some(first), false);
        workspace.reveal_collection_members(second, &[a, b], false);
        assert_eq!(workspace.collections.sidebar_selection, [a, b]);
        assert_eq!(
            workspace.collections.panes[0].as_ref().unwrap().selection,
            [a, b]
        );
        workspace.reveal_collection_in_tree(&[a, b]);
        assert_eq!(workspace.binder_selection, [a, b]);
        assert!(
            parents[..2]
                .iter()
                .all(|id| workspace.project.get(*id).unwrap().expanded)
        );
        workspace
            .project
            .organization_state
            .as_mut()
            .unwrap()
            .rename_collection(second, "Renamed")
            .unwrap();
        workspace.step_pane_history(false, false);
        assert_eq!(
            workspace.collection_location(false).unwrap().primary,
            second
        );
        assert!(
            workspace
                .collection_menu_entries()
                .contains(&(second, "Renamed".into()))
        );
        assert!(
            workspace
                .project
                .organization_state
                .as_mut()
                .unwrap()
                .rename_collection(SEARCH_RESULTS, "Unavailable")
                .is_err()
        );
    }

    #[test]
    fn collection_board_pointer_reorders_and_delete_removes_only_the_selected_reference() {
        use egui::{Event, PointerButton, Pos2, epaint::Shape};

        fn label_center(shape: &Shape, title: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(text) if text.galley.text() == title => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                Shape::Vec(children) => {
                    children.iter().find_map(|shape| label_center(shape, title))
                }
                _ => None,
            }
        }

        let context = egui::Context::default();
        let (mut workspace, [a, b, c], _) = fixture();
        let collection = standard(&mut workspace, "Ordered", vec![c, a, b]);
        workspace.open_in_pane(Some(collection), false);
        let frame = |workspace: &mut Workspace, events| {
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(840.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.collection_content(ui, false);
                },
            )
        };
        let baseline = frame(&mut workspace, vec![]);
        let point = |title| {
            baseline
                .shapes
                .iter()
                .find_map(|shape| label_center(&shape.shape, title))
                .unwrap()
        };
        let (source, target) = (point("C"), point("B"));
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut workspace,
            vec![Event::PointerMoved(source), button(source, true)],
        );
        frame(&mut workspace, vec![Event::PointerMoved(target)]);
        frame(&mut workspace, vec![button(target, false)]);
        assert_eq!(workspace.collection_members(collection), [a, b, c]);

        let current = frame(&mut workspace, vec![]);
        let selected = current
            .shapes
            .iter()
            .find_map(|shape| label_center(&shape.shape, "B"))
            .unwrap();
        frame(
            &mut workspace,
            vec![Event::PointerMoved(selected), button(selected, true)],
        );
        frame(&mut workspace, vec![button(selected, false)]);
        assert_eq!(
            workspace.collections.panes[0].as_ref().unwrap().selection,
            [b]
        );
        frame(
            &mut workspace,
            vec![Event::Key {
                key: Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert_eq!(workspace.collection_members(collection), [a, c]);
        assert!(workspace.project.get(b).is_some());
    }
}
