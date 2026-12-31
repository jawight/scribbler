mod container_picker;
mod custom_columns;
mod outline_cells;
mod outline_resize;

use crate::{toolbar_icons::ToolbarIcon, ui_language::tr};
use outline_cells::{OutlineCell, OutlineEdit, OutlineTextField, TextDisplay, outline_edit_key, outline_text_cell};
use crate::{document_target_view::OutlineTargetEdit, editor_zoom};
use crate::group_document_targets::{eligible, outline_total, ratio, target};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, StrokeKind, Vec2};
use scribbler::progress::{Counts, DocumentTargetUnit};
use scribbler::{
    group_views::{
        CardPosition, CardRatio, CardSizing, FilterChoice, FilterSurface, FilterTextOptions,
        GroupFilter, MAX_CARD_WIDTH, MIN_CARD_WIDTH, OutlineCountColumns, OutlineCounts,
    },
    metadata::{FieldKind, FieldValue},
    organization::CardArrangement,
    project::{Item, Project},
};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Sort {
    #[default]
    Binder,
    Title,
    Label,
    Status,
    Section,
    Created,
    Modified,
}

impl Sort {
    fn label(self) -> &'static str {
        match self {
            Self::Binder => "Binder order",
            Self::Title => "Title",
            Self::Label => "Label",
            Self::Status => "Status",
            Self::Section => "Section Type",
            Self::Created => "Created Date",
            Self::Modified => "Modified Date",
        }
    }
}

#[derive(Default)]
struct GroupSession {
    mode: CardArrangement,
    sort: Sort,
    reverse: bool,
    drag: Option<Drag>,
    selection: Vec<Uuid>,
    merge_order: Vec<Uuid>,
    anchor: Option<Uuid>,
    expanded: HashSet<Uuid>,
    pre_filter_selection: Option<Vec<Uuid>>,
}

impl GroupSession {
    fn cycle_sort(&mut self, field: Sort) {
        if self.sort != field {
            self.sort = field;
            self.reverse = false;
        } else if self.reverse {
            self.sort = Sort::Binder;
            self.reverse = false;
        } else {
            self.reverse = true;
        }
    }

    fn reconcile_filter_selection(
        &mut self,
        filter: &GroupFilter,
        selected: &mut Vec<Uuid>,
        available: &[Uuid],
    ) {
        if filter.active() && self.pre_filter_selection.is_none() {
            self.pre_filter_selection = Some(selected.clone());
        }
        if !filter.open && let Some(saved) = self.pre_filter_selection.take() {
            selected.retain(|id| available.contains(id));
            if selected.is_empty() {
                *selected = saved;
            }
        }
        selected.retain(|id| available.contains(id));
    }
}

struct Drag {
    card: Uuid,
    start: CardPosition,
    grab: Vec2,
    offset: Option<Vec2>,
}

#[derive(Clone, Copy)]
struct CollectionDrag {
    scope: (Uuid, bool),
    item: Uuid,
}

impl Drag {
    fn position(&self) -> CardPosition {
        let offset = self.offset.unwrap_or_default();
        CardPosition {
            x: (self.start.x as f32 + offset.x).round() as u32,
            y: (self.start.y as f32 + offset.y).round() as u32,
        }
    }
}

#[derive(Default)]
pub(super) struct BoardOutcome {
    pub copyholder_selection: Option<Vec<Uuid>>,
    pub opened: Option<Uuid>,
    pub action: Option<crate::TreeAction>,
    pub changed: bool,
    pub target_edit: Option<OutlineTargetEdit>,
    pub custom_columns_settings: bool,
    pub custom_metadata_changed: bool,
    pub compile_inclusion: Option<crate::outline_compile_inclusion::Request>,
    disclosure: Option<(Uuid, bool)>,
    focus_result: Option<Uuid>,
    revealed_card: Option<Uuid>,
    container_jump: Option<Uuid>,
    select_with_subgroups: Option<Vec<Uuid>>,
    selected_card: Option<Uuid>,
    filtered: bool,
    outline_group_reorder: Option<bool>,
    pub collection: Option<CollectionInteraction>,
    group_selection: bool,
}

#[derive(Default)]
pub(super) struct CollectionInteraction {
    pub selected: Vec<Uuid>,
    pub restored_selection: Option<Vec<Uuid>>,
    pub clicked: Option<(Uuid, egui::Modifiers)>,
    pub rearranged: Option<(Uuid, Uuid)>,
    pub display_order: Vec<Uuid>,
    pub keyboard_ready: bool,
    reorder: Option<(Uuid, bool)>,
}

pub(super) struct CollectionBoard<'a> {
    pub id: Uuid,
    pub members: &'a [Uuid],
    pub selected: &'a [Uuid],
    pub secondary: bool,
    pub cards: bool,
    pub editable: bool,
    pub arrangement: &'a mut CardArrangement,
}

#[derive(Default)]
pub(super) struct BoardView {
    groups: HashMap<(Uuid, bool), GroupSession>,
    panes: [FilterPane; 2],
    pub compile_only_counts: Option<bool>,
    pub disable_live_row_resizing: bool,
}

#[derive(Default)]
struct FilterPane {
    scope: Option<(Vec<Uuid>, bool)>,
    filter: GroupFilter,
    initialized: bool,
    find: bool,
    decorations: [bool; 3],
    focused_result: Option<Uuid>,
    reveal_card: Option<Uuid>,
    focus_revealed_card: bool,
    container_jump: Option<Uuid>,
    visible_group_jump: Option<Uuid>,
    include_containers_in_group_jumps: bool,
    selected_card: Option<Uuid>,
    show_synopses: Option<bool>,
    center_outline: bool,
    outline_width: Option<f32>,
    secondary: bool,
    edit: Option<OutlineEdit>,
    title_resize: Option<outline_resize::TitleDrag>,
    disable_live_row_resizing: bool,
}

impl FilterPane {
    fn prepare(&mut self, ids: &[Uuid], cards: bool, defaults: FilterTextOptions) {
        if !self.initialized {
            self.filter.text = defaults;
            self.initialized = true;
        }
        if self
            .scope
            .as_ref()
            .is_none_or(|(scope, mode)| scope != ids || *mode != cards)
        {
            self.filter.open = false;
            self.edit = None;
            self.title_resize = None;
            self.selected_card = None;
            self.visible_group_jump = None;
            self.scope = Some((ids.to_vec(), cards));
        }
    }

    fn surface(&self, cards: bool) -> FilterSurface {
        let [label, status, keywords] = self.decorations;
        if cards {
            FilterSurface::Board {
                label,
                status,
                keywords,
            }
        } else {
            FilterSurface::OutlinePane {
                synopses: self.show_synopses,
                secondary: self.secondary,
            }
        }
    }
}

fn descendants<'a>(item: &'a Item, items: &mut Vec<&'a Item>) {
    for child in &item.children {
        items.push(child);
        descendants(child, items);
    }
}

fn group_matches(project: &Project, item: &Item, cards: bool, pane: &FilterPane) -> Vec<Uuid> {
    let mut candidates = Vec::new();
    if cards || !pane.filter.active() {
        candidates.extend(&item.children);
    } else {
        descendants(item, &mut candidates);
    }
    pane.filter
        .matching_ids(candidates, project, pane.surface(cards))
}

fn collection_matches(
    project: &Project,
    members: &[Uuid],
    cards: bool,
    pane: Option<&FilterPane>,
) -> Vec<Uuid> {
    let items = members.iter().filter_map(|id| project.get(*id));
    match pane {
        Some(pane) => pane
            .filter
            .matching_ids(items, project, pane.surface(cards)),
        None => items.map(|item| item.id).collect(),
    }
}

fn label_lane<'a>(project: &'a Project, item: &'a Item) -> Option<&'a str> {
    project
        .metadata
        .label_name(item)
        .filter(|label| !label.is_empty())
}

fn sort_ids(ids: &mut [Uuid], project: &Project, session: &GroupSession) {
    if session.sort == Sort::Binder {
        if session.reverse {
            ids.reverse();
        }
        return;
    }
    if matches!(session.sort, Sort::Created | Sort::Modified) {
        sort_outline_ids(ids, session.reverse, |id| {
            let item = project.get(id)?;
            match session.sort {
                Sort::Created => item.created_at.as_ref(),
                _ => item.modified_at.as_ref(),
            }?
            .unix_timestamp_nanos()
        });
    } else {
        sort_outline_ids(ids, session.reverse, |id| {
            let item = project.get(id)?;
            let value = match session.sort {
                Sort::Title => Some(item.title.as_str()),
                Sort::Label => project.metadata.label_name(item),
                Sort::Status => project.metadata.status_name(item),
                Sort::Section => project.section_name(id),
                _ => unreachable!(),
            }?;
            (!value.is_empty()).then(|| value.to_lowercase())
        });
    }
}

fn sort_outline_ids<K: Ord>(ids: &mut [Uuid], descending: bool, key: impl Fn(Uuid) -> Option<K>) {
    // These stable sorts keep ties in Binder order and blanks last.
    if descending {
        ids.sort_by_cached_key(|id| {
            let key = key(*id);
            (key.is_none(), std::cmp::Reverse(key))
        });
    } else {
        ids.sort_by_cached_key(|id| {
            let key = key(*id);
            (key.is_none(), key)
        });
    }
}

impl BoardView {
    pub(super) fn include_containers_in_group_jumps(&mut self, secondary: bool, include: bool) {
        self.panes[usize::from(secondary)].include_containers_in_group_jumps = include;
    }

    pub fn request_find(&mut self, secondary: bool) {
        self.panes[usize::from(secondary)].find = true;
    }

    pub(super) fn move_group_to_new_split(&mut self, group: Uuid) {
        self.panes[1] = std::mem::take(&mut self.panes[0]);
        self.panes[1].secondary = true;
        if let Some(session) = self.groups.remove(&(group, false)) {
            self.groups.insert((group, true), session);
        }
    }

    pub fn close_split(&mut self) {
        self.panes[1] = FilterPane::default();
    }

    pub fn leave(&mut self, secondary: bool) {
        let pane = &mut self.panes[usize::from(secondary)];
        pane.scope = None;
        pane.selected_card = None;
        pane.reveal_card = None;
        pane.title_resize = None;
        pane.focus_revealed_card = false;
        pane.container_jump = None;
        pane.visible_group_jump = None;
        pane.filter.open = false;
        pane.find = false;
    }

    pub fn cards_showing(&self, secondary: bool) -> bool {
        self.panes[usize::from(secondary)]
            .scope
            .as_ref()
            .is_some_and(|(_, cards)| *cards)
    }

    pub fn filtered(&self, ids: &[Uuid], secondary: bool, cards: bool) -> bool {
        let pane = &self.panes[usize::from(secondary)];
        pane.scope
            .as_ref()
            .is_some_and(|(scope, mode)| scope == ids && *mode == cards)
            && pane.filter.active()
    }

    pub fn group_export_ids(&self, project: &Project, group: &Item, secondary: bool) -> Vec<Uuid> {
        let pane = &self.panes[usize::from(secondary)];
        let mut ids = if self.filtered(&[group.id], secondary, false) {
            group_matches(project, group, false, pane)
        } else {
            group.children.iter().map(|item| item.id).collect()
        };
        if let Some(session) = self.groups.get(&(group.id, secondary)) {
            sort_ids(&mut ids, project, session);
        }
        export_ids(ids.into_iter().filter_map(|id| project.get(id)))
    }

    pub fn group_print_ids(
        &self,
        project: &Project,
        group: &Item,
        secondary: bool,
        cards: bool,
    ) -> Vec<Uuid> {
        let pane = &self.panes[usize::from(secondary)];
        let filtered = self.filtered(&[group.id], secondary, cards);
        let mut ids = if filtered {
            group_matches(project, group, cards, pane)
        } else {
            group.children.iter().map(|item| item.id).collect()
        };
        if cards {
            return ids;
        }
        if let Some(session) = self.groups.get(&(group.id, secondary)) {
            sort_ids(&mut ids, project, session);
        }
        if filtered {
            return ids;
        }
        export_ids(ids.into_iter().filter_map(|id| project.get(id)))
    }

    pub fn selection_print_ids(&self, project: &Project, ids: &[Uuid], cards: bool) -> Vec<Uuid> {
        let all_groups = selection_is_all_groups(project, ids);
        if self.filtered(ids, false, cards) {
            return selection_matches(project, ids, cards, all_groups, &self.panes[0]);
        }
        if !all_groups {
            return ids.to_vec();
        }
        let items = ids.iter().filter_map(|id| project.get(*id));
        if cards {
            let mut seen = HashSet::new();
            return items
                .flat_map(|item| &item.children)
                .filter_map(|child| seen.insert(child.id).then_some(child.id))
                .collect();
        }
        export_ids(items)
    }

    pub fn collection_print_ids(
        &self,
        project: &Project,
        id: Uuid,
        members: &[Uuid],
        secondary: bool,
        cards: bool,
        arrangement: CardArrangement,
    ) -> Vec<Uuid> {
        let filtered = self.filtered(&[id], secondary, cards);
        let pane = filtered.then(|| &self.panes[usize::from(secondary)]);
        let mut ids = collection_matches(project, members, cards, pane);
        if !cards {
            if let Some(session) = self.groups.get(&(id, secondary)) {
                sort_ids(&mut ids, project, session);
            }
        } else if !filtered {
            match arrangement {
                CardArrangement::Linear => {}
                CardArrangement::LabelLanes => ids.sort_by_cached_key(|id| {
                    project.get(*id).and_then(|item| label_lane(project, item))
                }),
                CardArrangement::Freeform => {
                    let width = project.group_views.card_sizing(secondary).width;
                    return project
                        .group_views
                        .visual_card_order_at_width(id, ids, width);
                }
            }
        }
        ids
    }

    #[cfg(test)]
    pub fn draw_collection(
        &mut self,
        ui: &mut egui::Ui,
        project: &mut Project,
        view: CollectionBoard<'_>,
        defaults: &mut FilterTextOptions,
    ) -> BoardOutcome {
        self.draw_collection_with_header(ui, project, view, defaults, |_, _| {})
    }

    pub fn draw_collection_with_header(
        &mut self,
        ui: &mut egui::Ui,
        project: &mut Project,
        view: CollectionBoard<'_>,
        defaults: &mut FilterTextOptions,
        header: impl FnOnce(&mut egui::Ui, &Project),
    ) -> BoardOutcome {
        let CollectionBoard {
            id,
            members,
            selected,
            secondary,
            cards,
            editable,
            arrangement,
        } = view;
        let pane = &mut self.panes[usize::from(secondary)];
        pane.prepare(&[id], cards, *defaults);
        pane.disable_live_row_resizing = self.disable_live_row_resizing;
        pane.secondary = secondary;
        pane.show_synopses = project.group_views.outline_row_presentation[usize::from(secondary)]
            .show_synopses;
        let session = self.groups.entry((id, secondary)).or_default();
        let mut outcome = BoardOutcome {
            collection: Some(CollectionInteraction {
                selected: selected.to_vec(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut commit = false;
        let mut sizing = project.group_views.card_sizing(secondary);
        ui.horizontal_wrapped(|ui| {
            header(ui, project);
            if cards {
                if corkboard_mode(ui, arrangement, editable) {
                    session.drag = None;
                }
                if corkboard_options(ui, project, secondary, *arrangement, &mut sizing) {
                    session.drag = None;
                    outcome.changed = true;
                }
                card_detail_controls(ui, &mut pane.decorations);
                group_filter_button(ui, pane);
                if *arrangement == CardArrangement::Freeform {
                    commit = ui
                        .add_enabled(
                            !pane.filter.active(),
                            egui::Button::new("Commit Card Order"),
                        )
                        .clicked();
                }
            } else {
                outline_sort_controls(ui, session, "Collection order", false);
                outline_display_controls(ui, project, pane, &mut outcome);
                group_filter_button(ui, pane);
                custom_columns::chooser(ui, project, secondary, &mut outcome);
            }
        });
        let focus_results = ui
            .push_id(("group filter", secondary), |ui| {
                filter_controls(ui, pane, project, defaults)
            })
            .inner;
        outcome.filtered = pane.filter.active();
        let mut ids = collection_matches(project, members, cards, Some(pane));
        if outcome.filtered {
            session.drag = None;
        } else if commit && project.commit_collection_board_order_at_width(id, sizing.width) {
            outcome.changed = true;
            if let Some(collection) = project
                .organization_state
                .as_ref()
                .and_then(|org| org.collection(id))
                && let scribbler::organization::CollectionKind::Standard { items } = &collection.kind
            {
                ids = items
                    .iter()
                    .copied()
                    .filter(|id| project.get(*id).is_some())
                    .collect();
            }
        }
        if !cards {
            sort_ids(&mut ids, project, session);
        }
        let arrangement = if outcome.filtered {
            CardArrangement::Linear
        } else {
            *arrangement
        };
        if let Some(interaction) = &mut outcome.collection {
            if !cards {
                session.reconcile_filter_selection(
                    &pane.filter,
                    &mut interaction.selected,
                    &ids,
                );
                if interaction.selected != selected {
                    interaction.restored_selection = Some(interaction.selected.clone());
                }
            }
            interaction.display_order = match (cards, arrangement) {
                (true, CardArrangement::LabelLanes) => {
                    let mut order = ids.clone();
                    order.sort_by_cached_key(|id| project.get(*id).and_then(|item| label_lane(project, item)));
                    order
                }
                (true, CardArrangement::Freeform) => project
                    .group_views
                    .visual_card_order_at_width(id, ids.iter().copied(), sizing.width),
                _ => ids.clone(),
            };
            interaction.reorder = (editable
                && !outcome.filtered
                && if cards {
                    arrangement == CardArrangement::Linear
                } else {
                    session.sort == Sort::Binder && !session.reverse
                })
            .then_some((id, secondary));
        }
        outcome.revealed_card = pane.reveal_card.take().filter(|id| ids.contains(id));
        outcome.container_jump = pane.container_jump.take().filter(|_| !cards);
        if cards {
            set_result_focus(&mut outcome, pane, &ids, focus_results);
        } else {
            set_outline_result_focus(&mut outcome, &pane.filter, &ids, focus_results);
        }
        if cards && ids.is_empty() {
            let message = if outcome.filtered {
                "No matching items."
            } else {
                "This collection is empty."
            };
            empty_rows(ui, message, !cards && focus_results);
        } else if !cards {
            rows(
                ui,
                project,
                flat_rows(&ids),
                secondary,
                self.compile_only_counts,
                pane,
                session,
                &mut outcome,
            );
            if ids.is_empty() {
                empty_rows(
                    ui,
                    if outcome.filtered {
                        "No matching items."
                    } else {
                        "This collection is empty."
                    },
                    focus_results,
                );
            }
        } else {
            let visible: Vec<_> = ids.iter().filter_map(|id| project.get(*id)).collect();
            match arrangement {
                CardArrangement::Linear => {
                    egui::ScrollArea::both().show(ui, |ui| {
                        ordered_cards(
                            ui,
                            &visible,
                            project,
                            pane.decorations,
                            sizing,
                            CardArrangement::Linear,
                            &mut outcome,
                        );
                    });
                }
                CardArrangement::LabelLanes => {
                    let mut lanes = BTreeMap::<Option<&str>, Vec<&Item>>::new();
                    for item in visible {
                        lanes
                            .entry(label_lane(project, item))
                            .or_default()
                            .push(item);
                    }
                    egui::ScrollArea::both().show(ui, |ui| {
                        for (label, items) in lanes {
                            ui.strong(label.unwrap_or("Unlabeled"));
                            ordered_cards(
                                ui,
                                &items,
                                project,
                                pane.decorations,
                                sizing,
                                CardArrangement::LabelLanes,
                                &mut outcome,
                            );
                        }
                    });
                }
                CardArrangement::Freeform => {
                    let cards: Vec<_> = visible
                        .into_iter()
                        .enumerate()
                        .map(|(index, item)| {
                            (
                                item,
                                project.group_views.position_at_width(
                                    id,
                                    item.id,
                                    index,
                                    sizing.width,
                                ),
                            )
                        })
                        .collect();
                    if let Some((card, position)) = freeform(
                        ui,
                        &cards,
                        project,
                        pane.decorations,
                        sizing,
                        session,
                        &mut outcome,
                    ) {
                        outcome.changed |= project.group_views.move_card_at_width(
                            id,
                            card,
                            position,
                            sizing.width,
                        );
                    }
                }
            }
        }
        if let Some((id, _)) = outcome
            .collection
            .as_ref()
            .and_then(|interaction| interaction.clicked)
        {
            pane.focused_result = Some(id);
        }
        outcome
    }

    pub fn contains_card(&self, project: &Project, group: &Item, second: bool, id: Uuid) -> bool {
        group_matches(project, group, true, &self.panes[usize::from(second)]).contains(&id)
    }

    pub(super) fn remembered_selection(&self, group: Uuid, second: bool) -> Option<Uuid> {
        let session = self.groups.get(&(group, second))?;
        session
            .anchor
            .filter(|id| session.selection.contains(id))
            .or_else(|| session.selection.first().copied())
    }

    pub fn selected_card(&self, second: bool) -> Option<Uuid> {
        self.panes[usize::from(second)].selected_card
    }

    pub fn reveal_card(&mut self, second: bool, id: Uuid) {
        self.panes[usize::from(second)].reveal_card = Some(id);
    }

    pub fn merge_selection(&self, group: Uuid, secondary: bool) -> Vec<Uuid> {
        let mut selection = self.duplicate_selection(group, secondary);
        if let Some(session) = self.groups.get(&(group, secondary)) {
            selection.sort_by_key(|id| session.merge_order.iter().position(|row| row == id));
        }
        selection
    }

    pub fn duplicate_selection(&self, group: Uuid, secondary: bool) -> Vec<Uuid> {
        self.groups
            .get(&(group, secondary))
            .map_or_else(Vec::new, |session| session.selection.clone())
    }

    pub(super) fn focus_group_item(&mut self, group: Uuid, secondary: bool, item: Uuid) {
        self.select_group_items(group, secondary, vec![item]);
        let session = self.groups.entry((group, secondary)).or_default();
        session.pre_filter_selection = None;
        self.panes[usize::from(secondary)].focus_revealed_card = true;
    }

    pub fn select_duplicates(&mut self, group: Uuid, secondary: bool, copies: Vec<Uuid>) {
        self.select_group_items(group, secondary, copies);
    }

    fn select_group_items(&mut self, group: Uuid, secondary: bool, items: Vec<Uuid>) {
        let session = self.groups.entry((group, secondary)).or_default();
        session.anchor = items.first().copied();
        session.selection = items;
        if let Some(id) = session.anchor {
            self.reveal_card(secondary, id);
        }
    }

    pub fn clear_merge_selection(&mut self, group: Uuid, secondary: bool) {
        if let Some(session) = self.groups.get_mut(&(group, secondary)) {
            session.selection.clear();
            session.anchor = None;
        }
    }

    pub fn select_merge_survivor(&mut self, group: Uuid, secondary: bool, survivor: Uuid) {
        if let Some(session) = self.groups.get_mut(&(group, secondary)) {
            session.selection = vec![survivor];
            session.anchor = Some(survivor);
        }
    }

    #[cfg(test)]
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        project: &mut Project,
        group: Uuid,
        secondary: bool,
        cards: bool,
        defaults: &mut FilterTextOptions,
    ) -> BoardOutcome {
        self.draw_with_header(ui, project, group, secondary, cards, defaults, |_, _| {})
    }

    pub fn draw_with_header(
        &mut self,
        ui: &mut egui::Ui,
        project: &mut Project,
        group: Uuid,
        secondary: bool,
        cards: bool,
        defaults: &mut FilterTextOptions,
        header: impl FnOnce(&mut egui::Ui, &Project),
    ) -> BoardOutcome {
        let pane = &mut self.panes[usize::from(secondary)];
        pane.prepare(&[group], cards, *defaults);
        pane.disable_live_row_resizing = self.disable_live_row_resizing;
        pane.secondary = secondary;
        pane.show_synopses = project.group_views.outline_row_presentation[usize::from(secondary)]
            .show_synopses;
        let session = self.groups.entry((group, secondary)).or_default();
        if cards
            && let Some(arrangement) = project.group_views.arrangement(group)
            && session.mode != arrangement
        {
            session.mode = arrangement;
            session.drag = None;
        }
        let mut commit = false;
        let mut outcome = BoardOutcome::default();
        let mut sizing = project.group_views.card_sizing(secondary);
        ui.push_id(("group controls", group, secondary), |ui| {
            ui.horizontal_wrapped(|ui| {
                header(ui, project);
                if cards {
                    if corkboard_mode(ui, &mut session.mode, true) {
                        session.drag = None;
                        outcome.changed |= project.group_views.set_arrangement(group, session.mode);
                    }
                } else {
                    outline_sort_controls(ui, session, "Binder order", true);
                    outline_display_controls(ui, project, pane, &mut outcome);
                    group_filter_button(ui, pane);
                    custom_columns::chooser(ui, project, secondary, &mut outcome);
                }
                if cards {
                    if corkboard_options(ui, project, secondary, session.mode, &mut sizing) {
                        session.drag = None;
                        outcome.changed = true;
                    }
                    card_detail_controls(ui, &mut pane.decorations);
                    group_filter_button(ui, pane);
                }
                if cards && session.mode == CardArrangement::Freeform {
                    commit = ui
                        .add_enabled(
                            !pane.filter.active(),
                            egui::Button::new("Commit Card Order"),
                        )
                        .clicked();
                }
            });
        });
        let was_filtered = pane.filter.active();
        let focus_results = ui
            .push_id(("group filter", secondary), |ui| {
                filter_controls(ui, pane, project, defaults)
            })
            .inner;
        if pane.filter.active() {
            commit = false;
            session.drag = None;
        }
        if commit {
            outcome.changed |= project.commit_group_board_order_at_width(group, sizing.width);
        }
        let Some(item) = project.get(group) else {
            return outcome;
        };
        let mut ids = group_matches(project, item, cards, pane);
        outcome.filtered = pane.filter.active();
        if !cards {
            sort_ids(&mut ids, project, session);
            if !outcome.filtered && session.sort != Sort::Binder {
                let selection: Vec<_> = ids
                    .iter()
                    .copied()
                    .filter(|id| session.selection.contains(id))
                    .collect();
                let can_file = selection.len() > 1 && selection.len() == session.selection.len();
                let file = ui
                    .add_enabled(
                        can_file,
                        egui::Button::new(tr("File Selected in Display Order")),
                    )
                    .on_hover_text(tr("Move selected siblings to the end of this group's Binder order"))
                    .clicked();
                if file {
                    outcome.changed |= file_sorted_siblings(project, group, &selection);
                    ui.ctx().request_repaint();
                }
            }
            let item = project.get(group).expect("displayed group still exists");
            let mut selection = std::mem::take(&mut session.selection);
            let restore_hierarchy = !outcome.filtered
                && session.pre_filter_selection.is_some()
                && (was_filtered || !pane.filter.open);
            if outcome.filtered {
                session.reconcile_filter_selection(&pane.filter, &mut selection, &ids);
            } else if restore_hierarchy {
                let mut candidates = Vec::new();
                descendants(item, &mut candidates);
                let available: Vec<_> = candidates.iter().map(|item| item.id).collect();
                session.reconcile_filter_selection(&pane.filter, &mut selection, &available);
                session.anchor = selection.first().copied();
            }
            session.selection = selection;
            outcome.revealed_card = pane.reveal_card.take();
            outcome.container_jump = pane.container_jump.take();
            if !outcome.filtered {
                for id in outcome
                    .revealed_card
                    .into_iter()
                    .chain(outcome.container_jump)
                    .chain(session.selection.iter().copied().filter(|_| restore_hierarchy))
                {
                    if let Some(parents) = scribbler::project_search::ancestor_path(project, id) {
                        session
                            .expanded
                            .extend(parents.into_iter().skip_while(|id| *id != group).skip(1));
                    }
                }
                if restore_hierarchy && !pane.filter.open {
                    outcome.revealed_card = outcome.revealed_card.or(session.anchor);
                }
            }
            let outline_rows = if outcome.filtered {
                flat_rows(&ids).collect()
            } else {
                let mut visible = Vec::new();
                for child in ids.iter().filter_map(|id| project.get(*id)) {
                    append_outline_rows(
                        child,
                        0,
                        &session.expanded,
                        &mut visible,
                        project,
                        session,
                    );
                }
                visible
            };
            let visible_ids: Vec<_> = outline_rows.iter().map(|row| row.id).collect();
            session.selection.retain(|id| visible_ids.contains(id));
            session.merge_order.clone_from(&visible_ids);
            outcome.group_selection = true;
            prepare_duplicate_rows(&mut outcome, session, visible_ids.clone());
            outcome.outline_group_reorder = Some(
                !outcome.filtered && session.sort == Sort::Binder && !session.reverse,
            );
            set_outline_result_focus(&mut outcome, &pane.filter, &visible_ids, focus_results);
            if std::mem::take(&mut pane.focus_revealed_card) {
                outcome.focus_result = outcome.revealed_card.filter(|id| visible_ids.contains(id));
            }
            ui.push_id(("group content", group, secondary), |ui| {
                rows(
                    ui,
                    project,
                    outline_rows,
                    secondary,
                    self.compile_only_counts,
                    pane,
                    session,
                    &mut outcome,
                )
            });
            if visible_ids.is_empty() {
                empty_rows(
                    ui,
                    if outcome.filtered {
                        "No matching items in this group."
                    } else {
                        "This group is empty."
                    },
                    focus_results,
                );
            }
            if let Some((id, open)) = outcome.disclosure.take() {
                if open {
                    session.expanded.insert(id);
                } else {
                    session.expanded.remove(&id);
                }
                ui.ctx().request_repaint();
            }
            let footer = crate::editor_lock::group_selection_footer_id(ui, secondary);
            let footer_focused = ui.data(|data| data.get_temp::<bool>(footer).unwrap_or(false));
            move_group_selection(ui, session, &mut outcome, footer_focused);
            if let Some(selection) = outcome.select_with_subgroups.take()
                && let Some(interaction) = &mut outcome.collection
            {
                if !outcome.filtered {
                    for &id in &selection {
                        if let Some(parents) = scribbler::project_search::ancestor_path(project, id) {
                            session.expanded.extend(
                                parents.into_iter().skip_while(|id| *id != group).skip(1),
                            );
                        }
                        if !interaction.display_order.contains(&id) {
                            interaction.display_order.push(id);
                        }
                    }
                }
                interaction.restored_selection = Some(selection);
                interaction.clicked = None;
                ui.ctx().request_repaint();
            }
            update_group_selection(session, &outcome);
            return outcome;
        }
        outcome.revealed_card = pane.reveal_card.take().filter(|id| ids.contains(id));
        pane.selected_card = outcome.revealed_card.or(pane.selected_card);
        outcome.selected_card = pane.selected_card;
        let order =
            match (!outcome.filtered, session.mode) {
                (true, CardArrangement::LabelLanes) => {
                    let mut order = ids.clone();
                    order.sort_by_cached_key(|id| {
                        project.get(*id).and_then(|item| label_lane(project, item))
                    });
                    order
                }
                (true, CardArrangement::Freeform) => project
                    .group_views
                    .visual_card_order_at_width(group, ids.iter().copied(), sizing.width),
                _ => ids.clone(),
            };
        session.merge_order.clone_from(&ids);
        session.selection.retain(|id| ids.contains(id));
        outcome.group_selection = true;
        outcome.collection = Some(CollectionInteraction {
            selected: session.selection.clone(),
            display_order: order,
            ..Default::default()
        });
        set_result_focus(&mut outcome, pane, &ids, focus_results);
        if std::mem::take(&mut pane.focus_revealed_card) {
            outcome.focus_result = outcome.revealed_card;
        }
        let visible: Vec<_> = ids.iter().filter_map(|id| project.get(*id)).collect();
        if visible.is_empty() {
            ui.label(if pane.filter.active() {
                "No matching items."
            } else {
                "This group is empty."
            });
            return outcome;
        }
        let mut dropped = None;
        ui.push_id(("group content", group, secondary), |ui| {
            match if pane.filter.active() {
                CardArrangement::Linear
            } else {
                session.mode
            } {
                CardArrangement::Linear => {
                    egui::ScrollArea::both().show(ui, |ui| {
                        ordered_cards(
                            ui,
                            &visible,
                            project,
                            pane.decorations,
                            sizing,
                            CardArrangement::Linear,
                            &mut outcome,
                        )
                    });
                }
                CardArrangement::LabelLanes => {
                    let mut lanes = BTreeMap::<Option<&str>, Vec<&Item>>::new();
                    for child in visible {
                        lanes
                            .entry(label_lane(project, child))
                            .or_default()
                            .push(child);
                    }
                    egui::ScrollArea::both().show(ui, |ui| {
                        for (label, children) in lanes {
                            ui.strong(label.unwrap_or("Unlabeled"));
                            ordered_cards(
                                ui,
                                &children,
                                project,
                                pane.decorations,
                                sizing,
                                CardArrangement::LabelLanes,
                                &mut outcome,
                            );
                            ui.add_space(8.0);
                        }
                    });
                }
                CardArrangement::Freeform => {
                    let cards = visible
                        .into_iter()
                        .enumerate()
                        .map(|(index, child)| {
                            (
                                child,
                                project.group_views.position_at_width(
                                    group,
                                    child.id,
                                    index,
                                    sizing.width,
                                ),
                            )
                        })
                        .collect::<Vec<_>>();
                    dropped = freeform(
                        ui,
                        &cards,
                        project,
                        pane.decorations,
                        sizing,
                        session,
                        &mut outcome,
                    );
                }
            }
        });
        if let Some((card, position)) = dropped {
            outcome.changed |=
                project
                    .group_views
                    .move_card_at_width(group, card, position, sizing.width);
        }
        update_group_selection(session, &outcome);
        if let Some(id) = outcome.opened {
            pane.focused_result = Some(id);
        }
        outcome
    }
}

fn file_sorted_siblings(project: &mut Project, group: Uuid, selection: &[Uuid]) -> bool {
    let Some(item) = project.get_mut(group) else {
        return false;
    };
    let ranks: HashMap<_, _> = selection
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    if ranks.len() != selection.len()
        || item
            .children
            .iter()
            .filter(|child| ranks.contains_key(&child.id))
            .count()
            != ranks.len()
    {
        return false;
    }
    let rank = |child: &Item| ranks.get(&child.id).map_or(0, |index| index + 1);
    if item
        .children
        .windows(2)
        .all(|pair| rank(&pair[0]) <= rank(&pair[1]))
    {
        return false;
    }
    item.children.sort_by_key(rank);
    true
}

fn move_group_selection(
    ui: &egui::Ui,
    session: &GroupSession,
    outcome: &mut BoardOutcome,
    footer_focused: bool,
) {
    let Some(interaction) = outcome.collection.as_mut().filter(|interaction| {
        (interaction.keyboard_ready || footer_focused) && interaction.clicked.is_none()
    }) else {
        return;
    };
    let Some(offset) = [(egui::Key::ArrowUp, -1), (egui::Key::ArrowDown, 1)]
        .into_iter()
        .find_map(|(key, offset)| {
            crate::script_view::consume_exact(ui, egui::Modifiers::NONE, key).then_some(offset)
        })
    else {
        return;
    };
    let order = &interaction.display_order;
    let position = session
        .anchor
        .and_then(|id| order.iter().position(|candidate| *candidate == id));
    let next = position.map_or(Some(0), |position| position.checked_add_signed(offset));
    if let Some(selected) = next.and_then(|position| order.get(position)) {
        interaction.clicked = Some((*selected, egui::Modifiers::NONE));
        ui.ctx().request_repaint();
    }
}

fn update_group_selection(session: &mut GroupSession, outcome: &BoardOutcome) {
    let Some(interaction) = &outcome.collection else {
        return;
    };
    if let Some(selection) = &interaction.restored_selection {
        session.selection.clone_from(selection);
        session.anchor = selection.first().copied();
    }
    if let Some((id, modifiers)) = interaction.clicked {
        crate::collection_editor::update_selection(
            &mut session.selection,
            &mut session.anchor,
            &interaction.display_order,
            id,
            modifiers,
        );
    }
    session
        .selection
        .retain(|id| interaction.display_order.contains(id));
    session
        .selection
        .sort_by_key(|id| interaction.display_order.iter().position(|row| row == id));
}

pub(super) fn export_ids<'a>(items: impl IntoIterator<Item = &'a Item>) -> Vec<Uuid> {
    fn append(item: &Item, seen: &mut HashSet<Uuid>, ids: &mut Vec<Uuid>) {
        if seen.insert(item.id) {
            ids.push(item.id);
            for child in &item.children {
                append(child, seen, ids);
            }
        }
    }

    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        append(item, &mut seen, &mut ids);
    }
    ids
}

pub(super) fn selection_is_all_groups(project: &Project, ids: &[Uuid]) -> bool {
    ids.iter().all(|id| {
        project.get(*id).is_some_and(|item| {
            item.kind != scribbler::project::Kind::Text || !item.children.is_empty()
        })
    })
}

fn selection_matches(
    project: &Project,
    ids: &[Uuid],
    cards: bool,
    all_groups: bool,
    pane: &FilterPane,
) -> Vec<Uuid> {
    let mut candidates = Vec::new();
    let overlaps = ids.iter().any(|id| {
        scribbler::project_search::ancestor_path(project, *id)
            .is_some_and(|parents| parents.iter().any(|parent| ids.contains(parent)))
    });
    for item in ids.iter().filter_map(|id| project.get(*id)) {
        if !all_groups || !cards {
            candidates.push(item);
        }
        if all_groups {
            if cards {
                candidates.extend(&item.children);
            } else if !overlaps {
                descendants(item, &mut candidates);
            }
        }
    }
    let mut seen = HashSet::new();
    pane.filter
        .matching_ids(candidates, project, pane.surface(cards))
        .into_iter()
        .filter(|id| seen.insert(*id))
        .collect()
}

pub(super) const MULTIPLE_SELECTION: Uuid = Uuid::nil();

fn prepare_duplicate_rows(
    outcome: &mut BoardOutcome,
    session: &GroupSession,
    order: Vec<Uuid>,
) {
    outcome.collection = Some(CollectionInteraction {
        selected: session.selection.clone(),
        display_order: order,
        ..Default::default()
    });
}

impl BoardView {
    #[cfg(test)]
    pub fn draw_selection(
        &mut self,
        ui: &mut egui::Ui,
        project: &mut Project,
        ids: &[Uuid],
        secondary: bool,
        cards: bool,
        all_groups: bool,
        defaults: &mut FilterTextOptions,
    ) -> BoardOutcome {
        self.draw_selection_with_header(
            ui, project, ids, secondary, cards, all_groups, defaults, |_, _| {},
        )
    }

    pub fn draw_selection_with_header(
        &mut self,
        ui: &mut egui::Ui,
        project: &mut Project,
        ids: &[Uuid],
        secondary: bool,
        cards: bool,
        all_groups: bool,
        defaults: &mut FilterTextOptions,
        header: impl FnOnce(&mut egui::Ui, &Project),
    ) -> BoardOutcome {
        let index = usize::from(secondary);
        let pane = &mut self.panes[index];
        pane.secondary = secondary;
        let session = self.groups.entry((MULTIPLE_SELECTION, secondary)).or_default();
        if pane.scope.as_ref().is_none_or(|(scope, _)| scope != ids) {
            *session = GroupSession::default();
        }
        pane.prepare(ids, cards, *defaults);
        pane.disable_live_row_resizing = self.disable_live_row_resizing;
        pane.show_synopses = project.group_views.outline_row_presentation[index].show_synopses;
        let mut outcome = BoardOutcome {
            group_selection: true,
            revealed_card: pane.reveal_card.take(),
            container_jump: pane.container_jump.take().filter(|_| !cards),
            ..Default::default()
        };
        let mut sizing = project.group_views.card_sizing(secondary);
        ui.push_id("multiple selection", |ui| {
            if cards {
                ui.horizontal_wrapped(|ui| {
                    header(ui, project);
                    outcome.changed |= corkboard_options(
                        ui, project, secondary, CardArrangement::Linear, &mut sizing,
                    );
                    group_filter_button(ui, pane);
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    header(ui, project);
                    outline_display_controls(ui, project, pane, &mut outcome);
                    group_filter_button(ui, pane);
                    custom_columns::chooser(ui, project, secondary, &mut outcome);
                });
            }
            let focus_results = filter_controls(ui, pane, project, defaults);
            if pane.filter.active() {
                outcome.filtered = true;
                let mut ids = selection_matches(project, ids, cards, all_groups, pane);
                if !cards {
                    sort_ids(&mut ids, project, session);
                }
                prepare_duplicate_rows(&mut outcome, session, ids.clone());
                set_result_focus(&mut outcome, pane, &ids, focus_results);
                if cards && ids.is_empty() {
                    ui.label("No matching items.");
                } else if cards {
                    let items: Vec<_> = ids.iter().filter_map(|id| project.get(*id)).collect();
                    egui::ScrollArea::both().show(ui, |ui| {
                        ordered_cards(
                            ui,
                            &items,
                            project,
                            pane.decorations,
                            sizing,
                            CardArrangement::Linear,
                            &mut outcome,
                        )
                    });
                } else {
                    rows(
                        ui,
                        project,
                        flat_rows(&ids),
                        secondary,
                        self.compile_only_counts,
                        pane,
                        session,
                        &mut outcome,
                    );
                }
                return;
            }
            if cards {
                let items: Vec<_> = ids.iter().filter_map(|id| project.get(*id)).collect();
                let order = if all_groups {
                    items.iter().flat_map(|item| item.children.iter().map(|child| child.id)).collect()
                } else {
                    ids.to_vec()
                };
                prepare_duplicate_rows(&mut outcome, session, order);
                egui::ScrollArea::both().show(ui, |ui| {
                    if all_groups {
                        for group in items {
                            ui.push_id(group.id, |ui| {
                                ui.strong(&group.title);
                                let children: Vec<_> = group.children.iter().collect();
                                ordered_cards(
                                    ui,
                                    &children,
                                    project,
                                    pane.decorations,
                                    sizing,
                                    CardArrangement::Linear,
                                    &mut outcome,
                                );
                            });
                        }
                    } else {
                        ordered_cards(
                            ui,
                            &items,
                            project,
                            pane.decorations,
                            sizing,
                            CardArrangement::Linear,
                            &mut outcome,
                        );
                    }
                });
            } else if all_groups {
                let state = ui.make_persistent_id(("selection row disclosure", ids));
                let mut expanded: HashSet<Uuid> =
                    ui.data_mut(|data| data.get_temp(state)).unwrap_or_default();
                if let Some(target) = outcome.container_jump.or(outcome.revealed_card)
                    && let Some(parents) = scribbler::project_search::ancestor_path(project, target)
                    && parents.iter().any(|id| ids.contains(id))
                {
                    expanded.extend(parents);
                    ui.data_mut(|data| data.insert_temp(state, expanded.clone()));
                }
                let mut visible = Vec::new();
                let mut sorted_ids = ids.to_vec();
                sort_ids(&mut sorted_ids, project, session);
                for id in &sorted_ids {
                    let has_selected_parent = scribbler::project_search::ancestor_path(project, *id)
                        .is_some_and(|parents| parents.iter().any(|parent| ids.contains(parent)));
                    if !has_selected_parent && let Some(item) = project.get(*id) {
                        append_outline_rows(item, 0, &expanded, &mut visible, project, session);
                    }
                }
                prepare_duplicate_rows(
                    &mut outcome,
                    session,
                    visible.iter().map(|row| row.id).collect(),
                );
                rows(
                    ui,
                    project,
                    visible,
                    secondary,
                    self.compile_only_counts,
                    pane,
                    session,
                    &mut outcome,
                );
                if let Some((id, open)) = outcome.disclosure.take() {
                    if open {
                        expanded.insert(id);
                    } else {
                        expanded.remove(&id);
                    }
                    ui.data_mut(|data| data.insert_temp(state, expanded));
                    ui.ctx().request_repaint();
                }
            } else {
                let mut ids = ids.to_vec();
                sort_ids(&mut ids, project, session);
                prepare_duplicate_rows(&mut outcome, session, ids.clone());
                rows(
                    ui,
                    project,
                    flat_rows(&ids),
                    secondary,
                    self.compile_only_counts,
                    pane,
                    session,
                    &mut outcome,
                );
            }
        });
        update_group_selection(session, &outcome);
        if let Some(id) = outcome.opened {
            pane.focused_result = Some(id);
        }
        outcome
    }
}

fn empty_rows(ui: &mut egui::Ui, message: &str, focus: bool) {
    let response = ui.add(egui::Label::new(message).sense(Sense::focusable_noninteractive()));
    if focus {
        response.request_focus();
    }
}

fn set_result_focus(outcome: &mut BoardOutcome, pane: &mut FilterPane, ids: &[Uuid], focus: bool) {
    if focus {
        outcome.focus_result = pane
            .focused_result
            .filter(|id| ids.contains(id))
            .or_else(|| ids.first().copied());
        pane.focused_result = outcome.focus_result;
    }
}

fn set_outline_result_focus(
    outcome: &mut BoardOutcome,
    filter: &GroupFilter,
    ids: &[Uuid],
    focus: bool,
) {
    let Some(first) = ids.first().copied().filter(|_| focus) else {
        return;
    };
    let interaction = outcome.collection.as_mut().expect("outline row selection");
    let selected = interaction.selected.first().copied();
    if selected.is_none() && filter.open {
        interaction.selected = vec![first];
        interaction.restored_selection = Some(interaction.selected.clone());
    }
    outcome.focus_result = Some(selected.unwrap_or(first));
}

#[cfg(all(target_os = "macos", not(test)))]
fn publish_find_query(query: &str) {
    use objc2_app_kit::{NSPasteboard, NSPasteboardNameFind, NSPasteboardTypeString};
    use objc2_foundation::NSString;

    let query = NSString::from_str(query);
    // SAFETY: These AppKit constants are immutable NSString references.
    let (name, text_type) = unsafe { (NSPasteboardNameFind, NSPasteboardTypeString) };
    let pasteboard = NSPasteboard::pasteboardWithName(name);
    pasteboard.clearContents();
    let _ = pasteboard.setString_forType(&query, text_type);
}

fn group_filter_button(ui: &mut egui::Ui, pane: &mut FilterPane) {
    if ToolbarIcon::ListFilter.action(ui, "Filter", true).clicked() {
        pane.find = true;
    }
}

fn filter_controls(
    ui: &mut egui::Ui,
    pane: &mut FilterPane,
    project: &Project,
    defaults: &mut FilterTextOptions,
) -> bool {
    let mut request_focus = std::mem::take(&mut pane.find);
    let filter = &mut pane.filter;
    if request_focus {
        filter.open = true;
    }
    if !filter.open {
        return false;
    }

    let mut focus_results = false;
    ui.horizontal_wrapped(|ui| {
        let query_id = ui.make_persistent_id("group filter query");
        let was_focused =
            ui.memory(|memory| memory.has_focus(query_id) || memory.had_focus_last_frame(query_id));
        if was_focused
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            if filter.query.is_empty() {
                filter.open = false;
                focus_results = true;
            } else {
                filter.query.clear();
                request_focus = true;
            }
        }
        if was_focused
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        {
            focus_results = true;
        }
        if !filter.open {
            return;
        }
        let query = ui.add(
            egui::TextEdit::singleline(&mut filter.query)
                .id(query_id)
                .hint_text("Filter items"),
        );
        // Synthetic edits in unit tests must leave the system Find pasteboard untouched.
        #[cfg(all(target_os = "macos", not(test)))]
        if query.changed() && !filter.query.is_empty() {
            publish_find_query(&filter.query);
        }
        if ui
            .add_enabled(!filter.query.is_empty(), egui::Button::new("Clear"))
            .clicked()
        {
            filter.query.clear();
            request_focus = true;
        }
        if request_focus {
            query.request_focus();
        }
        if ui
            .add_enabled(
                cfg!(target_os = "macos"),
                egui::Checkbox::new(&mut filter.text.regex, "RegEx"),
            )
            .changed()
        {
            defaults.regex = filter.text.regex;
        }
        if ui
            .checkbox(
                &mut filter.text.include_text_and_notes,
                "Include Text and Notes",
            )
            .changed()
        {
            defaults.include_text_and_notes = filter.text.include_text_and_notes;
        }
        ui.checkbox(&mut filter.additional, tr("Additional Criteria"));
        if ui.button(tr("Done")).clicked() {
            filter.open = false;
            focus_results = true;
        }
    });
    if filter.open && filter.additional {
        ui.horizontal_wrapped(|ui| {
            filter_choice(ui, &mut filter.draft, "Draft", "In Draft", "Outside Draft");
            filter_choice(ui, &mut filter.compile, "Compile", "Included", "Excluded");
            for (criterion, display, names) in [
                (
                    &mut filter.label,
                    "Label",
                    project
                        .metadata
                        .labels
                        .iter()
                        .map(|item| item.name.as_str())
                        .collect::<Vec<_>>(),
                ),
                (
                    &mut filter.status,
                    "Status",
                    project
                        .metadata
                        .statuses
                        .iter()
                        .map(|item| item.name.as_str())
                        .collect(),
                ),
                (
                    &mut filter.section,
                    "Section",
                    project
                        .metadata
                        .sections
                        .iter()
                        .map(|item| item.name.as_str())
                        .collect(),
                ),
                (
                    &mut filter.keyword,
                    "Keyword",
                    project
                        .organization_state
                        .iter()
                        .flat_map(|state| state.keywords())
                        .map(|item| item.name.as_str())
                        .collect(),
                ),
            ] {
                filter_choice(ui, &mut criterion.choice, display, "Is", "Is not");
                if criterion.choice != FilterChoice::Any {
                    egui::ComboBox::from_id_salt((display, "filter value"))
                        .selected_text(if criterion.value.is_empty() {
                            "Choose…"
                        } else {
                            &criterion.value
                        })
                        .show_ui(ui, |ui| {
                            for name in names {
                                ui.selectable_value(&mut criterion.value, name.to_owned(), name);
                            }
                        });
                }
            }
        });
    }
    focus_results
}

fn filter_choice(
    ui: &mut egui::Ui,
    choice: &mut FilterChoice,
    label: &str,
    include: &str,
    exclude: &str,
) {
    let display = match choice {
        FilterChoice::Any => "Any",
        FilterChoice::Include => include,
        FilterChoice::Exclude => exclude,
    };
    egui::ComboBox::from_label(label)
        .selected_text(display)
        .show_ui(ui, |ui| {
            ui.selectable_value(choice, FilterChoice::Any, "Any");
            ui.selectable_value(choice, FilterChoice::Include, include);
            ui.selectable_value(choice, FilterChoice::Exclude, exclude);
        });
}

fn corkboard_mode(ui: &mut egui::Ui, mode: &mut CardArrangement, editable: bool) -> bool {
    let label = |mode| {
        tr(match mode {
            CardArrangement::Linear => "Ordered",
            CardArrangement::LabelLanes => "Label Lanes",
            CardArrangement::Freeform => "Freeform",
        })
    };
    let before = *mode;
    crate::compact_dropdown(ui, "corkboard mode", label(before), "Corkboard Mode", |ui| {
            for choice in [
                CardArrangement::Linear,
                CardArrangement::LabelLanes,
                CardArrangement::Freeform,
            ] {
                if choice != CardArrangement::Freeform || editable {
                    ui.selectable_value(mode, choice, label(choice));
                }
            }
    });
    before != *mode
}

fn card_detail_controls(ui: &mut egui::Ui, decorations: &mut [bool; 3]) {
    crate::editor_icon_menu(ui, ToolbarIcon::Eye, "Card details", |ui| {
        for (value, label) in decorations.iter_mut().zip(["Label", "Status", "Keywords"]) {
            ui.checkbox(value, tr(label));
        }
    });
}

#[derive(Clone, Copy)]
struct OutlineRow {
    id: Uuid,
    depth: usize,
    disclosure: Option<bool>,
}

fn flat_rows(ids: &[Uuid]) -> impl Iterator<Item = OutlineRow> + '_ {
    ids.iter().map(|&id| OutlineRow {
        id,
        depth: 0,
        disclosure: None,
    })
}

fn append_outline_rows(
    item: &Item,
    depth: usize,
    expanded: &HashSet<Uuid>,
    rows: &mut Vec<OutlineRow>,
    project: &Project,
    session: &GroupSession,
) {
    let open = expanded.contains(&item.id);
    rows.push(OutlineRow {
        id: item.id,
        depth,
        disclosure: (!item.children.is_empty()).then_some(open),
    });
    if open {
        let mut children: Vec<_> = item.children.iter().map(|item| item.id).collect();
        sort_ids(&mut children, project, session);
        for child in children.into_iter().filter_map(|id| project.get(id)) {
            append_outline_rows(child, depth + 1, expanded, rows, project, session);
        }
    }
}

fn sort_heading(ui: &mut egui::Ui, session: &mut GroupSession, field: Sort, title: &str) {
    let title = tr(title);
    let direction = if session.sort == field {
        if session.reverse { " ↓" } else { " ↑" }
    } else {
        ""
    };
    if ui.small_button(format!("{title}{direction}")).clicked() {
        session.cycle_sort(field);
        ui.ctx().request_repaint();
    }
}

fn rows(
    ui: &mut egui::Ui,
    project: &mut Project,
    rows: impl IntoIterator<Item = OutlineRow>,
    secondary: bool,
    compile_only_counts: Option<bool>,
    pane: &mut FilterPane,
    session: &mut GroupSession,
    outcome: &mut BoardOutcome,
) {
    let rows: Vec<_> = rows.into_iter().collect();
    let visible_group_jump = pane
        .visible_group_jump
        .take()
        .filter(|id| rows.iter().any(|row| row.id == *id));
    outcome.container_jump = outcome.container_jump.or(visible_group_jump);
    if let Some(id) = outcome.container_jump
        && rows.iter().any(|row| row.id == id)
        && let Some(selection) = &mut outcome.collection
    {
        selection.selected = vec![id];
        selection.clicked = Some((id, egui::Modifiers::NONE));
    }

    let metadata = project.metadata.clone();
    let columns = project.group_views.outline_columns;
    let pane_index = usize::from(secondary);
    let show_title_icons = !project.group_views.outline_title_icons_hidden[pane_index];
    let numbers = (columns.title && project.group_views.outline_numbering[pane_index])
        .then(|| outline_numbers(project));
    let custom: Vec<_> = project
        .group_views
        .custom_columns(&metadata.fields, secondary)
        .into_iter()
        .filter(|column| column.visible)
        .filter_map(|column| {
            metadata
                .fields
                .iter()
                .find(|field| field.id == column.field)
                .map(|field| (column, field))
        })
        .collect();
    let count_columns = project.group_views.outline_count_columns[usize::from(secondary)];
    let show_keywords = project.group_views.outline_keywords_visible(secondary);
    let keyword_chips = project.group_views.outline_keywords[usize::from(secondary)].color_chips;
    let visibility = count_columns.visibility();
    let show_counts = visibility.into_iter().any(|visible| visible);
    let show_totals = count_columns.total_words || count_columns.total_characters;
    let mut counts = OutlineCounts::new(compile_only_counts.unwrap_or(columns.compile_only_totals));
    let presentation = project.group_views.outline_row_presentation[usize::from(secondary)];
    let synopses_enabled = presentation
        .show_synopses
        .unwrap_or(columns.synopsis && columns.show_synopsis);
    let show_synopses = columns.title && synopses_enabled;
    let fixed_rows = presentation.fixed_height;
    let defer_resize = pane.disable_live_row_resizing;
    let stored_title_width = project.group_views.outline_title_widths[pane_index];
    let mut title_width = outline_resize::TitleWidth::stored(stored_title_width);
    let mut resized_title_width = None;
    if !columns.title {
        pane.title_resize = None;
    }
    let mut fields = Vec::new();
    if columns.title {
        fields.push(OutlineTextField::Title);
    }
    fields.extend(custom.iter().filter_map(|(_, field)| {
        (field.kind == FieldKind::Text).then_some(OutlineTextField::Custom(field.id))
    }));
    let edit_id =
        ui.make_persistent_id(("outline cell edit", pane.scope.as_ref().map(|(ids, _)| ids)));
    let mut edit = pane.edit.take();
    let mut pending = outline_edit_key(
        ui, edit_id, &mut edit, &rows, &fields, show_synopses, fixed_rows,
    );
    let heading = if show_synopses {
        "Title and Synopsis"
    } else {
        "Title"
    };
    let leading_space = if pane.center_outline {
        pane.outline_width
            .map_or(0.0, |width| ((ui.available_width() - width) / 2.0).max(0.0))
    } else {
        0.0
    };
    let footer_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
    let body_height = (ui.available_height() - footer_height).max(28.0);
    let scroll = egui::ScrollArea::both().max_height(body_height);
    let mut custom_layout = None;
    let mut custom_edits = Vec::new();
    scroll.show(ui, |ui| {
        if fixed_rows {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        }
        let mut content_rect = ui.available_rect_before_wrap();
        content_rect.min.x += leading_space;
        let mut content = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
        let grid = egui::Grid::new("outline").striped(true).show(&mut content, |ui| {
            if columns.title {
                (title_width, resized_title_width) = outline_resize::title_header(
                    ui,
                    stored_title_width,
                    &mut pane.title_resize,
                    defer_resize,
                    |ui| sort_heading(ui, session, Sort::Title, heading),
                );
            }
            for (visible, heading, field) in [
                (columns.label, "Label", Some(Sort::Label)),
                (columns.status, "Status", Some(Sort::Status)),
                (show_keywords, "Keywords", None),
                (columns.section_type, "Section Type", Some(Sort::Section)),
            ] {
                if visible {
                    if let Some(field) = field {
                        sort_heading(ui, session, field, heading);
                    } else {
                        ui.strong(heading);
                    }
                }
            }
            ui.label("");
            if columns.compile_inclusion {
                ui.strong(crate::outline_compile_inclusion::LABEL);
            }
            for (index, &(column, field)) in custom.iter().enumerate() {
                if let Some(change) =
                    custom_columns::heading(ui, column, &field.name, index, custom.len())
                {
                    custom_layout = Some(change);
                }
            }
            if columns.created_date {
                sort_heading(ui, session, Sort::Created, "Created Date");
            }
            if columns.modified_date {
                sort_heading(ui, session, Sort::Modified, "Modified Date");
            }
            if columns.targets {
                for heading in [
                    "Target",
                    "Target Unit",
                    "Progress",
                    "Total Target",
                    "Total Progress",
                ] {
                    ui.strong(heading);
                }
            }
            for (visible, heading) in visibility.into_iter().zip(OutlineCountColumns::HEADINGS)
            {
                if visible {
                    ui.strong(heading);
                }
            }
            ui.end_row();
            for OutlineRow {
                id,
                depth,
                disclosure,
            } in rows.iter().copied()
            {
                let section = project.section_name(id).unwrap_or_default().to_owned();
                let keywords = show_keywords.then(|| {
                    project
                        .organization_state
                        .iter()
                        .flat_map(|organization| organization.item_keywords(id))
                        .map(|keyword| (keyword.name.clone(), keyword.display_color()))
                        .collect::<Vec<_>>()
                });
                let targets = project
                    .get(id)
                    .filter(|item| columns.targets && eligible(item))
                    .map(|item| {
                        (
                            target(project, id),
                            Counts::from_text(&item.text),
                            outline_total(project, item, columns.compile_only_totals),
                            !item.children.is_empty(),
                        )
                    });

                let row_counts = if show_counts {
                    project.get(id).map(|item| counts.values(item, show_totals))
                } else {
                    None
                };
                let mut title_response = None;
                let Some(item) = project.get_mut(id) else {
                    continue;
                };
                let disclosure_result = &mut outcome.disclosure;
                let mut disclosure_button = |ui: &mut egui::Ui| {
                    let indent = depth as f32 * 14.0;
                    let indent = if columns.title {
                        indent.min((title_width.display - 80.0).max(0.0))
                    } else {
                        indent
                    };
                    ui.add_space(indent);
                    if let Some(open) = disclosure
                        && ui
                            .small_button(if open { "▾" } else { "▸" })
                            .on_hover_text(if open {
                                "Collapse group"
                            } else {
                                "Expand group"
                            })
                            .clicked()
                    {
                        *disclosure_result = Some((id, !open));
                    }
                };
                let mut changed = false;
                if columns.title {
                    // Start a growing title cell at the top of the grid row. A
                    // centered one-line allocation offsets the wrapped synopsis
                    // before the grid knows the cell's full height.
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                        let left = ui.cursor().left();
                        disclosure_button(ui);
                        if let Some(number) = numbers.as_ref().and_then(|numbers| numbers.get(&id)) {
                            ui.label(egui::RichText::new(number).weak());
                        }
                        if show_title_icons {
                            ui.label(crate::writing_utilities::icon(item));
                        }
                        let prefix = ui.cursor().left() - left;
                        let text_width = (title_width.display - prefix).max(32.0);
                        let height_width = title_width.frozen.map(|width| (width - prefix).max(32.0));
                        ui.vertical(|ui| {
                            let key = OutlineCell {
                                item: id,
                                field: OutlineTextField::Title,
                            };
                            let title = outline_text_cell(
                                ui,
                                key,
                                TextDisplay {
                                    value: &item.title,
                                    preview: None,
                                    wrap: false,
                                    fixed: fixed_rows,
                                    width: text_width,
                                    frozen_height_width: None,
                                    defer_edit_resize: false,
                                },
                                edit_id,
                                &mut edit,
                                &mut pending,
                            );
                            title_response = Some(title);
                            let key = OutlineCell {
                                item: id,
                                field: OutlineTextField::Synopsis,
                            };
                            let synopsis_active =
                                edit.as_ref().is_some_and(|edit| edit.cell == key);
                            let synopsis = item.synopsis.as_deref().unwrap_or_default();
                            if show_synopses
                                && (fixed_rows || !synopsis.is_empty() || synopsis_active)
                            {
                                let preview = if fixed_rows && synopsis.trim().is_empty() {
                                    item.text.lines().map(str::trim).find(|line| !line.is_empty())
                                } else {
                                    None
                                };
                                outline_text_cell(
                                    ui,
                                    key,
                                    TextDisplay {
                                        value: synopsis,
                                        preview,
                                        wrap: true,
                                        fixed: fixed_rows,
                                        width: text_width,
                                        frozen_height_width: height_width,
                                        defer_edit_resize: defer_resize,
                                    },
                                    edit_id,
                                    &mut edit,
                                    &mut pending,
                                );
                            }
                        });
                    });
                }
                if columns.label {
                    changed |= crate::metadata_view::item_choice(
                        ui,
                        (id, "label"),
                        &metadata.labels,
                        &mut item.metadata.label,
                        &mut item.label,
                    );
                }
                if columns.status {
                    changed |= crate::metadata_view::item_choice(
                        ui,
                        (id, "status"),
                        &metadata.statuses,
                        &mut item.metadata.status,
                        &mut item.status,
                    );
                }
                if let Some(keywords) = keywords {
                    outline_keyword_cell(ui, &keywords, keyword_chips);
                }
                if changed {
                    item.mark_modified();
                    outcome.changed = true;
                }
                if columns.section_type {
                    ui.label(section);
                }
                let response = if let Some(collection) = &outcome.collection {
                    ui.horizontal(|ui| {
                        if !columns.title {
                            disclosure_button(ui);
                        }
                        if outcome.group_selection && ui.link(tr("Open")).clicked() {
                            outcome.opened = Some(id);
                        }
                        ui.add(
                            egui::Button::selectable(
                                collection.selected.contains(&id),
                                tr("Select"),
                            )
                            .sense(Sense::click_and_drag()),
                        )
                    })
                    .inner
                } else if columns.title {
                    ui.link(tr("Open"))
                } else {
                    ui.horizontal(|ui| {
                        disclosure_button(ui);
                        ui.link(tr("Open"))
                    })
                    .inner
                };
                if outcome.collection.is_none() && response.clicked() {
                    outcome.opened = Some(id);
                }
                if columns.compile_inclusion
                    && let Some(included) = crate::outline_compile_inclusion::checkbox(ui, item)
                {
                    let ids = if ui.input(|input| input.modifiers.alt) {
                        let selection = outcome.collection.as_ref().map_or(&[][..], |interaction| {
                            interaction.selected.as_slice()
                        });
                        let selected_only = selection.len() > 1 && selection.contains(&id);
                        rows.iter()
                            .map(|row| row.id)
                            .filter(|id| !selected_only || selection.contains(id))
                            .collect()
                    } else {
                        vec![id]
                    };
                    outcome.compile_inclusion = Some(crate::outline_compile_inclusion::Request {
                        ids,
                        included,
                    });
                }
                for &(column, field) in &custom {
                    custom_columns::cell_width(ui, column.width, |ui| {
                        ui.push_id((id, field.id), |ui| {
                            if field.kind == FieldKind::Text {
                                let value = match item.metadata.custom.get(&field.id) {
                                    Some(FieldValue::Text(text)) => text,
                                    _ => "",
                                };
                                let key = OutlineCell {
                                    item: id,
                                    field: OutlineTextField::Custom(field.id),
                                };
                                outline_text_cell(
                                    ui,
                                    key,
                                    TextDisplay {
                                        value,
                                        preview: None,
                                        wrap: field.text_display.wraps,
                                        fixed: fixed_rows,
                                        width: ui.available_width(),
                                        frozen_height_width: None,
                                        defer_edit_resize: false,
                                    },
                                    edit_id,
                                    &mut edit,
                                    &mut pending,
                                );
                            } else if let Some(value) = custom_columns::typed_cell(ui, field, item) {
                                custom_edits.push((id, field, value));
                            }
                        });
                    });
                }
                if columns.created_date {
                    ui.label(
                        item.created_at
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_default(),
                    );
                }
                if columns.modified_date {
                    ui.label(
                        item.modified_at
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_default(),
                    );
                }
                if let Some((target, counts, total, branch)) = targets {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(target.goal.to_string())
                            .on_hover_text("Edit target quantity")
                            .clicked()
                        {
                            outcome.target_edit = Some(OutlineTargetEdit::Quantity(id));
                        }
                        if ui
                            .small_button(tr("Settings…"))
                            .on_hover_text(tr("Document target settings"))
                            .clicked()
                        {
                            outcome.target_edit = Some(OutlineTargetEdit::Settings(id));
                        }
                    });
                    let mut unit = target.unit;
                    egui::ComboBox::from_id_salt(("target unit", id))
                        .selected_text(unit.label())
                        .show_ui(ui, |ui| {
                            for option in
                                [DocumentTargetUnit::Words, DocumentTargetUnit::Characters]
                            {
                                ui.selectable_value(&mut unit, option, option.label());
                            }
                        });
                    if unit != target.unit {
                        outcome.target_edit = Some(OutlineTargetEdit::Unit(id, unit));
                    }
                    let own = ratio(
                        target.unit.count(counts).into(),
                        target.goal.into(),
                        !branch || target.show_overrun,
                    );
                    let cumulative =
                        ratio(total.count, total.goal, !branch || target.show_overrun);
                    ui.label(format!("{:.0}%", 100.0 * own));
                    ui.label(format!("{} {}", total.goal, tr(total.unit.label())));
                    ui.label(format!("{:.0}%", 100.0 * cumulative));
                } else if columns.targets {
                    for _ in 0..5 {
                        ui.label("");
                    }
                }
                if let Some(values) = row_counts {
                    for (visible, value) in visibility.into_iter().zip(values) {
                        if visible {
                            ui.label(value.to_string());
                        }
                    }
                }
                if response.has_focus()
                    && let Some(direction) = crate::outline_group_jump::shortcut(ui)
                    && let Some(target) = crate::outline_group_jump::destination(
                        project,
                        rows.iter().map(|row| row.id),
                        id,
                        direction,
                        pane.include_containers_in_group_jumps,
                    )
                {
                    pane.visible_group_jump = Some(target);
                    ui.ctx().request_repaint();
                }
                if let Some(title) = title_response {
                    title.context_menu(|ui| {
                        if let Some(selection) = copyholder_context_selection(
                            ui, id, project, outcome.collection.as_ref(),
                        ) {
                            outcome.copyholder_selection = Some(selection);
                        }
                        if show_synopses && ui.button("Edit Synopsis").clicked() {
                            let cell = OutlineCell {
                                item: id,
                                field: OutlineTextField::Synopsis,
                            };
                            if let Some(previous) = edit.replace(OutlineEdit::begin(cell)) {
                                pending = Some(previous);
                            }
                            ui.close();
                        }
                    });
                }
                if let Some(item) = project.get(id) {
                    structure_action(ui, &response, item, project, outcome);
                }
                ui.end_row();
            }
        });
        ui.advance_cursor_after_rect(content.min_rect());
        let width = grid.response.rect.width();
        if pane.outline_width.replace(width) != Some(width) && pane.center_outline {
            ui.ctx().request_repaint();
        }
    });
    if let Some(width) = resized_title_width {
        project.group_views.outline_title_widths[pane_index] = Some(width);
        outcome.changed = true;
    }
    if let Some(change) = custom_layout {
        outcome.changed |= custom_columns::apply_layout(project, secondary, change);
    }
    for (id, field, value) in custom_edits {
        if let Some(item) = project.get_mut(id)
            && item.metadata.set(field, value)
        {
            item.mark_modified();
            outcome.changed = true;
            outcome.custom_metadata_changed = true;
        }
    }
    apply_outline_edit(project, pending, outcome);
    pane.edit = edit;
    ui.label(crate::ui_language::item_count(rows.len()));
}

fn outline_sort_controls(ui: &mut egui::Ui, session: &mut GroupSession, default: &str, refresh: bool) {
    let label = |sort: Sort| tr(if sort == Sort::Binder { default } else { sort.label() });
    crate::compact_dropdown(ui, "outline sort", label(session.sort), "Sort", |ui| {
        for sort in [Sort::Binder, Sort::Title, Sort::Label, Sort::Status] {
            ui.selectable_value(&mut session.sort, sort, label(sort));
        }
    });
    ui.checkbox(&mut session.reverse, tr("Reverse"));
    if refresh && ui.button(tr("Refresh")).clicked() {
        ui.ctx().request_repaint();
    }
}

fn outline_display_controls(
    ui: &mut egui::Ui,
    project: &mut Project,
    pane: &mut FilterPane,
    outcome: &mut BoardOutcome,
) {
    let pane_index = usize::from(pane.secondary);
    let columns = project.group_views.outline_columns;
    let mut show_title_icons = !project.group_views.outline_title_icons_hidden[pane_index];
    let mut presentation = project.group_views.outline_row_presentation[pane_index];
    crate::editor_icon_menu(ui, ToolbarIcon::Eye, "Outline Display Options", |ui| {
        let mut visible = presentation.show_synopses.unwrap_or(columns.synopsis && columns.show_synopsis);
        if ui.checkbox(&mut visible, tr("Show Synopses")).changed() {
            presentation.show_synopses = Some(visible);
        }
        ui.checkbox(&mut presentation.fixed_height, tr("Fixed Row Height"));
        if ui
            .add_enabled(
                columns.title,
                egui::Checkbox::new(&mut show_title_icons, "Show Title Icons"),
            )
            .changed()
        {
            project.group_views.outline_title_icons_hidden[pane_index] = !show_title_icons;
            outcome.changed = true;
        }
        ui.checkbox(&mut pane.center_outline, tr("Center Outliner"));
        outcome.changed |= ui
            .checkbox(&mut project.group_views.outline_numbering[pane_index], tr("Title Numbering"))
            .changed();
    });
    let saved = &mut project.group_views.outline_row_presentation[pane_index];
    if *saved != presentation {
        *saved = presentation;
        pane.show_synopses = presentation.show_synopses;
        outcome.changed = true;
        ui.ctx().request_repaint();
    }
}

impl BoardView {
    pub(super) fn finish_outline_edit(&mut self, project: &mut Project, secondary: bool) -> BoardOutcome {
        let mut outcome = BoardOutcome::default();
        let pending = self.panes[usize::from(secondary)].edit.take()
            .filter(|edit| !edit.request_focus);
        apply_outline_edit(project, pending, &mut outcome);
        outcome
    }
}

fn apply_outline_edit(project: &mut Project, pending: Option<OutlineEdit>, outcome: &mut BoardOutcome) {
    let metadata = &project.metadata;
    let custom = pending.as_ref().and_then(|edit| match edit.cell.field {
        OutlineTextField::Custom(id) => metadata.fields.iter().find(|field| field.id == id).cloned(),
        _ => None,
    });
    if let Some(OutlineEdit { cell, draft, .. }) = pending
        && let Some(item) = project.get_mut(cell.item)
    {
        match cell.field {
            OutlineTextField::Title if item.title != draft => {
                item.title = draft;
                item.mark_modified();
                outcome.changed = true;
            }
            OutlineTextField::Synopsis => {
                let value = (!draft.is_empty()).then_some(draft);
                if item.synopsis != value {
                    item.synopsis = value;
                    item.mark_synopsis_modified();
                    outcome.changed = true;
                }
            }
            OutlineTextField::Custom(id) => {
                if let Some(field) = custom.as_ref().filter(|field| field.id == id)
                    && item.metadata.set(
                        field,
                        (!draft.is_empty()).then_some(FieldValue::Text(draft)),
                    )
                {
                    item.mark_modified();
                    outcome.changed = true;
                    outcome.custom_metadata_changed = true;
                }
            }
            _ => {}
        }
    }
}

fn outline_numbers(project: &Project) -> HashMap<Uuid, String> {
    fn visit(items: &[Item], parent: &str, numbers: &mut HashMap<Uuid, String>) {
        for (index, item) in items.iter().enumerate() {
            let number = format!("{parent}{}", index + 1);
            if !item.children.is_empty() {
                visit(&item.children, &format!("{number}."), numbers);
            }
            numbers.insert(item.id, number);
        }
    }

    let mut numbers = HashMap::new();
    for root in &project.items {
        visit(&root.children, "", &mut numbers);
    }
    numbers
}

#[cfg(test)]
#[test]
fn onum_numbers_follow_draft_hierarchy_without_editing_titles() {
    use scribbler::project::Kind;

    let mut project = Project::new("Numbering Test");
    let mut draft = Item::new("Draft", Kind::Draft);
    let mut first = Item::new("First", Kind::Folder);
    first.children.extend([
        Item::new("Child A", Kind::Text),
        Item::new("Child B", Kind::Text),
    ]);
    draft.children.extend([first, Item::new("Second", Kind::Folder)]);
    project.items = vec![draft];
    project.group_views.outline_numbering[0] = true;
    let stored = serde_json::to_value(&project).unwrap();
    let mut reopened: Project = serde_json::from_value(stored).unwrap();
    assert_eq!(reopened.group_views.outline_numbering, [true, false]);
    let numbers = outline_numbers(&reopened);
    let [first, second] = reopened.items[0].children.as_slice() else {
        panic!("expected two parents");
    };
    assert_eq!(numbers[&first.id], "1");
    assert_eq!(numbers[&first.children[0].id], "1.1");
    assert_eq!(numbers[&first.children[1].id], "1.2");
    assert_eq!(numbers[&second.id], "2");
    reopened.group_views.outline_numbering[0] = false;
    assert_eq!(reopened.items, project.items);
}

fn outline_keyword_cell(ui: &mut egui::Ui, keywords: &[(String, [u8; 3])], chips: bool) {
    if keywords.is_empty() {
        ui.label("");
        return;
    }
    if chips {
        ui.horizontal(|ui| {
            for (name, [red, green, blue]) in keywords {
                let size = egui::Vec2::splat(11.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, name)
                });
                response.on_hover_text(name);
                ui.painter()
                    .rect_filled(rect, 2.0, Color32::from_rgb(*red, *green, *blue));
            }
        });
    } else {
        let mut text = egui::text::LayoutJob::default();
        let style = egui::TextFormat::simple(
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        );
        for (index, (name, [red, green, blue])) in keywords.iter().enumerate() {
            if index != 0 {
                text.append(", ", 0.0, style.clone());
            }
            let underline = egui::Stroke::new(1.0_f32, Color32::from_rgb(*red, *green, *blue));
            text.append(
                name,
                0.0,
                egui::TextFormat {
                    underline,
                    ..style.clone()
                },
            );
        }
        ui.label(text);
    }
}

fn keyword_names(project: &Project, id: Uuid) -> String {
    project
        .organization_state
        .iter()
        .flat_map(|state| state.item_keywords(id))
        .map(|keyword| keyword.name.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

fn corkboard_options(
    ui: &mut egui::Ui,
    project: &mut Project,
    secondary: bool,
    arrangement: CardArrangement,
    sizing: &mut CardSizing,
) -> bool {
    let zoom_target = editor_zoom::pane(ui, secondary, false);
    for command in editor_zoom::take_commands(ui, zoom_target) {
        if !sizing.automatic_fit(arrangement) {
            match command {
                editor_zoom::Command::In => sizing.zoom(true),
                editor_zoom::Command::Out => sizing.zoom(false),
                _ => {}
            }
        }
    }
    let label = tr("Corkboard Options");
    let button = egui::Button::new("").min_size(egui::vec2(26.0, 0.0));
    let (response, _) = egui::containers::menu::MenuButton::from_button(button)
        .config(
            egui::containers::menu::MenuConfig::new()
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
        )
        .ui(ui, |ui| {
            let mut width = f64::from(sizing.width);
            if ui
                .add_enabled(
                    !sizing.automatic_fit(arrangement),
                    egui::Slider::new(
                        &mut width,
                        f64::from(MIN_CARD_WIDTH)..=f64::from(MAX_CARD_WIDTH),
                    )
                    .text("Card Size")
                    .custom_formatter(|value, _| value.round().to_string()),
                )
                .changed()
            {
                sizing.width = width.round() as u32;
            }
            let previous_ratio = sizing.ratio;
            let mut stop = previous_ratio.stop();
            if ui
                .add(
                    egui::Slider::new(&mut stop, 0..=CardRatio::ALL.len() - 1)
                        .text("Ratio")
                        .smart_aim(false)
                        .custom_formatter(|value, _| {
                            let ratio = CardRatio::ALL[value as usize];
                            if previous_ratio == CardRatio::Legacy && ratio == CardRatio::SixByFour
                            {
                                previous_ratio.label().into()
                            } else {
                                ratio.label().into()
                            }
                        })
                        .custom_parser(|value| {
                            CardRatio::ALL
                                .iter()
                                .position(|ratio| ratio.label() == value)
                                .map(|i| i as f64)
                        }),
                )
                .changed()
            {
                sizing.ratio = CardRatio::ALL[stop];
            }
            ui.add_enabled_ui(arrangement != CardArrangement::Freeform, |ui| {
                ui.add(
                    egui::Slider::new(&mut sizing.cards_across, 0..=12)
                        .text("Cards Across")
                        .custom_formatter(|value, _| {
                            if value == 0.0 {
                                "Auto".into()
                            } else {
                                value.to_string()
                            }
                        }),
                );
                ui.add_enabled(
                    arrangement == CardArrangement::Linear && sizing.cards_across > 0,
                    egui::Checkbox::new(&mut sizing.fit_editor, "Size to Fit Editor"),
                );
                ui.add(egui::Slider::new(&mut sizing.spacing, 0..=48).text("Spacing"));
            });
        });
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    ToolbarIcon::Gear.paint(ui, &response);
    response.on_hover_text(label);
    let manual = !sizing.automatic_fit(arrangement);
    editor_zoom::register_corkboard(
        ui,
        zoom_target,
        manual && sizing.width < MAX_CARD_WIDTH,
        manual && sizing.width > MIN_CARD_WIDTH,
    );
    project.group_views.set_card_sizing(secondary, *sizing)
}

fn ordered_cards(
    ui: &mut egui::Ui,
    items: &[&Item],
    project: &Project,
    decorations: [bool; 3],
    sizing: CardSizing,
    arrangement: CardArrangement,
    outcome: &mut BoardOutcome,
) {
    let spacing = sizing.spacing as f32;
    let available = ui.available_width();
    let columns = if sizing.cards_across == 0 {
        (((available + spacing) / (sizing.width as f32 + spacing)).floor() as usize).clamp(1, 12)
    } else {
        sizing.cards_across as usize
    };
    let width = if sizing.automatic_fit(arrangement) {
        ((available - spacing * (columns - 1) as f32) / columns as f32)
            .round()
            .max(1.0) as u32
    } else {
        sizing.width
    };
    let size = egui::vec2(width as f32, sizing.ratio.height(width) as f32);
    for row in items.chunks(columns) {
        let row_width = (size.x + spacing) * row.len() as f32 - spacing;
        let (row_rect, _) = ui.allocate_exact_size(egui::vec2(row_width, size.y), Sense::hover());
        for (index, item) in row.iter().enumerate() {
            let origin = row_rect.min + egui::vec2(index as f32 * (size.x + spacing), 0.0);
            let rect = Rect::from_min_size(origin, size);
            let mut card = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(item.id)
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            card.set_clip_rect(card.clip_rect().intersect(rect));
            let frame = egui::Frame::group(card.style());
            let inner_size = size - frame.total_margin().sum();
            frame.show(&mut card, |ui| {
                ui.set_min_size(inner_size);
                let response = if let Some(collection) = &outcome.collection {
                    ui.add(
                        egui::Button::selectable(
                            collection.selected.contains(&item.id),
                            egui::RichText::new(&item.title).strong(),
                        )
                        .sense(Sense::click_and_drag()),
                    )
                } else if outcome.selected_card == Some(item.id) {
                    ui.add(egui::Button::selectable(
                        true,
                        egui::RichText::new(&item.title).strong(),
                    ))
                } else {
                    ui.link(egui::RichText::new(&item.title).strong())
                };
                if outcome.collection.is_none() && response.clicked() {
                    outcome.opened = Some(item.id);
                }
                if outcome.revealed_card == Some(item.id) {
                    response.scroll_to_me(Some(egui::Align::Center));
                }
                structure_action(ui, &response, item, project, outcome);
                if outcome.group_selection && ui.link(tr("Open")).clicked() {
                    outcome.opened = Some(item.id);
                }
                if let Some(image) = crate::media_view::card_thumbnail(ui, item) {
                    ui.add(
                        egui::Image::new((image.id(), image.size_vec2()))
                            .shrink_to_fit()
                            .max_height(60.0)
                            .max_width(ui.available_width()),
                    );
                    return;
                }
                if let Some(synopsis) = card_summary(item) {
                    ui.label(egui::RichText::new(synopsis).small());
                }
                let detail = card_detail(project, item, decorations);
                if !detail.is_empty() {
                    ui.small(detail);
                }
            });
        }
        ui.add_space(spacing - ui.spacing().item_spacing.y);
    }
}

fn card_detail(project: &Project, item: &Item, [label, status, keywords]: [bool; 3]) -> String {
    let keywords = keywords.then(|| keyword_names(project, item.id));
    [
        label.then(|| project.metadata.label_name(item)).flatten(),
        status.then(|| project.metadata.status_name(item)).flatten(),
        keywords.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|text| !text.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

fn freeform(
    ui: &mut egui::Ui,
    cards: &[(&Item, CardPosition)],
    project: &Project,
    decorations: [bool; 3],
    sizing: CardSizing,
    session: &mut GroupSession,
    outcome: &mut BoardOutcome,
) -> Option<(Uuid, CardPosition)> {
    let mut dropped = None;
    let size = egui::vec2(
        sizing.width as f32,
        sizing.ratio.height(sizing.width) as f32,
    );
    let filtered = outcome.filtered;
    egui::ScrollArea::both().show(ui, |ui| {
        let origin = ui.cursor().min;
        let (press, release, pointer, down, cancelled) = ui.input(|input| {
            let mut press = None;
            let mut release = None;
            for event in &input.events {
                if let egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    ..
                } = event
                {
                    if *pressed {
                        press = Some(*pos);
                        release = None;
                    } else {
                        release = Some(*pos);
                    }
                }
            }
            (
                press,
                release,
                input.pointer.latest_pos(),
                input.pointer.primary_down(),
                !input.focused || input.key_pressed(egui::Key::Escape),
            )
        });
        if filtered || cancelled || (!down && release.is_none()) {
            session.drag = None;
        } else if let Some(press) = press {
            session.drag = cards.iter().rev().find_map(|(card, start)| {
                let card_origin = origin + egui::vec2(start.x as f32, start.y as f32);
                (ui.is_enabled()
                    && ui.clip_rect().contains(press)
                    && ui.ctx().layer_id_at(press) == Some(ui.layer_id())
                    && Rect::from_min_size(card_origin, size).contains(press))
                .then(|| Drag {
                    card: card.id,
                    start: *start,
                    grab: press - origin,
                    offset: None,
                })
            });
        }
        if let Some(drag) = session.drag.as_mut()
            && let Some(position) = release.or(pointer)
        {
            let offset = position - origin - drag.grab;
            let threshold = ui.ctx().options(|options| options.input_options.max_click_dist);
            if drag.offset.is_some() || offset.length() > threshold {
                drag.offset = Some(offset);
            }
            if release.is_some() {
                let position = drag.position();
                if position != drag.start {
                    dropped = Some((drag.card, position));
                }
                session.drag = None;
            }
        }
        let pointer_card = session.drag.as_ref().map(|drag| drag.card);
        let ordered = cards
            .iter()
            .filter(|(card, _)| Some(card.id) != pointer_card)
            .chain(
                cards
                    .iter()
                    .filter(|(card, _)| Some(card.id) == pointer_card),
            );
        let mut max = origin + egui::vec2(ui.available_width().min(500.0), 210.0);
        for (item, stored) in ordered {
            let prior = session
                .drag
                .as_ref()
                .filter(|drag| drag.card == item.id)
                .map(Drag::position)
                .or_else(|| dropped.filter(|(card, _)| *card == item.id).map(|(_, pos)| pos))
                .unwrap_or(*stored);
            let rect =
                Rect::from_min_size(origin + egui::vec2(prior.x as f32, prior.y as f32), size);
            let sense = if filtered {
                Sense::click()
            } else {
                Sense::click_and_drag()
            };
            let response = ui.interact(rect, ui.make_persistent_id(item.id), sense);
            if response.clicked() {
                response.request_focus();
            }
            structure_action(ui, &response, item, project, outcome);
            if response.double_clicked() {
                outcome.opened = Some(item.id);
            }
            if outcome.revealed_card == Some(item.id) {
                ui.scroll_to_rect(rect, Some(egui::Align::Center));
            }
            max = max.max(rect.max + egui::vec2(8.0, 8.0));
            if ui.is_rect_visible(rect) {
                paint_card(
                    ui,
                    rect,
                    item,
                    &card_detail(project, item, decorations),
                    response.hovered()
                        || outcome.selected_card == Some(item.id)
                        || outcome
                            .collection
                            .as_ref()
                            .is_some_and(|collection| collection.selected.contains(&item.id)),
                );
            }
        }
        ui.allocate_rect(Rect::from_min_max(origin, max), Sense::hover());
    });
    dropped
}

fn copyholder_context_selection(
    ui: &mut egui::Ui,
    item: Uuid,
    project: &Project,
    interaction: Option<&CollectionInteraction>,
) -> Option<Vec<Uuid>> {
    let selection = interaction
        .filter(|interaction| interaction.selected.contains(&item))
        .map_or_else(
            || vec![item],
            |interaction| {
                interaction.display_order.iter().copied()
                    .filter(|id| interaction.selected.contains(id))
                    .collect()
            },
        );
    crate::copyholders::selection_context_menu(
        ui,
        crate::copyholders::selection_target(project, &selection).is_some(),
    ).then_some(selection)
}

fn structure_action(
    ui: &egui::Ui,
    response: &egui::Response,
    item: &Item,
    project: &Project,
    outcome: &mut BoardOutcome,
) {
    if outcome.revealed_card == Some(item.id) || outcome.container_jump == Some(item.id) {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    if outcome.focus_result == Some(item.id) || outcome.container_jump == Some(item.id) {
        response.request_focus();
    }
    if let Some(collection) = &mut outcome.collection {
        if response.clicked() || response.secondary_clicked() {
            let button = if response.secondary_clicked() {
                egui::PointerButton::Secondary
            } else {
                egui::PointerButton::Primary
            };
            let modifiers = crate::click_modifiers(response, button);
            if !response.secondary_clicked() || !collection.selected.contains(&item.id) {
                collection.clicked = Some((item.id, modifiers));
            }
            response.request_focus();
        }
        collection.keyboard_ready |= response.has_focus();
        if response.double_clicked() {
            outcome.opened = Some(item.id);
        }
        if let Some(scope) = collection.reorder {
            response.dnd_set_drag_payload(CollectionDrag {
                scope,
                item: item.id,
            });
            if let Some(payload) = response.dnd_release_payload::<CollectionDrag>()
                && payload.scope == scope
                && payload.item != item.id
            {
                collection.rearranged = Some((payload.item, item.id));
            }
        }
    }
    let selection = outcome.collection.as_ref()
        .filter(|interaction| interaction.selected.contains(&item.id))
        .map_or(std::slice::from_ref(&item.id), |interaction| interaction.selected.as_slice());
    if let Some(reorder) = outcome.outline_group_reorder {
        crate::binder_drag(
            ui,
            response,
            item,
            selection,
            (false, reorder),
            None,
            &mut outcome.action,
        );
        if reorder && response.has_focus() {
            for (key, offset) in [(egui::Key::ArrowUp, -1), (egui::Key::ArrowDown, 1)] {
                if ui.input_mut(|input| {
                    input.consume_key(egui::Modifiers::CTRL | egui::Modifiers::COMMAND, key)
                }) {
                    outcome.action = Some(crate::TreeAction::MoveByKeyboard(item.id, offset));
                }
            }
        }
    }
    let enabled = project.can_duplicate_items(selection);
    if crate::duplicate_shortcut(ui, response, item) {
        outcome.action = Some(crate::TreeAction::Duplicate(item.id, true));
    }
    response.context_menu(|ui| {
        if let Some(selection) = copyholder_context_selection(
            ui, item.id, project, outcome.collection.as_ref(),
        ) {
            outcome.copyholder_selection = Some(selection);
        }
        if outcome.outline_group_reorder == Some(true) {
            for (label, offset) in [("Move Up", -1), ("Move Down", 1)] {
                if ui.button(label).clicked() {
                    outcome.action = Some(crate::TreeAction::Move(item.id, offset));
                    ui.close();
                }
            }
        }
        if let Some(full) = crate::duplicate_menu(ui, enabled) {
            outcome.action = Some(crate::TreeAction::Duplicate(item.id, full));
        }
        if outcome.group_selection && !outcome.filtered
            && let Some(action) = crate::item_structure_menu(ui, item)
        {
            outcome.action = Some(action);
        }
        if outcome.outline_group_reorder.is_some() {
            let expanded = export_ids(selection.iter().filter_map(|id| project.get(*id)));
            let expanded: Vec<_> = expanded
                .into_iter()
                .filter(|id| {
                    !outcome.filtered
                        || outcome.collection.as_ref()
                            .is_some_and(|view| view.display_order.contains(id))
                })
                .collect();
            if ui.add_enabled(
                expanded.len() > selection.len(),
                egui::Button::new("Select with Subgroups"),
            ).clicked() {
                outcome.select_with_subgroups = Some(expanded);
                ui.close();
            }
        }
        let counts = selected_text_counts(project, selection);
        ui.separator();
        ui.add_enabled(
            false,
            egui::Button::new(format!("{} words, {} characters", counts.words, counts.characters)),
        );
    });
    if outcome.filtered || !outcome.group_selection {
        return;
    }
    if let Some(action) = crate::item_structure_shortcut(ui, response, item) {
        outcome.action = Some(action);
    }
}

fn selected_text_counts(project: &Project, selection: &[Uuid]) -> scribbler::progress::Counts {
    use scribbler::progress::Counts;

    let mut seen = HashSet::new();
    selection.iter()
        .filter(|id| seen.insert(**id))
        .filter_map(|id| project.get(*id))
        .map(|item| Counts::from_text(&item.text))
        .fold(Counts::default(), |total, item| Counts {
            words: total.words.saturating_add(item.words),
            characters: total.characters.saturating_add(item.characters),
        })
}

#[cfg(test)]
#[test]
fn group_selection_counts_only_explicit_items_once() {
    use scribbler::{progress::Counts, project::Kind};

    let mut project = Project::new("Group Selection Counts");
    let mut parent = Item::new("Parent", Kind::Folder);
    parent.text = "oak".into();
    let mut child = Item::new("Child", Kind::Text);
    child.text = "elm".into();
    let mut sibling = Item::new("Sibling", Kind::Text);
    sibling.text = "ash".into();
    let selected = [parent.id, sibling.id];
    parent.children.push(child);
    project.items[0].children = vec![parent, sibling];
    assert_eq!(selected_text_counts(&project, &selected), Counts { words: 2, characters: 6 });
    let mut expanded = export_ids(selected.iter().filter_map(|id| project.get(*id)));
    expanded.push(selected[0]);
    assert_eq!(selected_text_counts(&project, &expanded), Counts { words: 3, characters: 9 });
}

fn paint_card(ui: &egui::Ui, rect: Rect, item: &Item, detail: &str, hovered: bool) {
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let visuals = ui.visuals();
    let widgets = if hovered {
        &visuals.widgets.hovered
    } else {
        &visuals.widgets.inactive
    };
    painter.rect(
        rect,
        6.0,
        widgets.bg_fill,
        widgets.bg_stroke,
        StrokeKind::Inside,
    );
    painter.text(
        rect.min + egui::vec2(12.0, 10.0),
        Align2::LEFT_TOP,
        &item.title,
        FontId::proportional(15.0),
        visuals.text_color(),
    );
    if let Some(image) = crate::media_view::card_thumbnail(ui, item) {
        let available = rect.size() - egui::vec2(24.0, 44.0);
        let natural = image.size_vec2();
        let scale = (available.x / natural.x)
            .min(available.y / natural.y)
            .min(1.0);
        painter.image(
            image.id(),
            Rect::from_min_size(rect.min + egui::vec2(12.0, 36.0), natural * scale),
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        return;
    }
    if let Some(summary) = card_summary(item) {
        let galley = painter.layout(
            summary,
            FontId::proportional(12.0),
            visuals.weak_text_color(),
            rect.width() - 24.0,
        );
        painter.galley(
            rect.min + egui::vec2(12.0, 36.0),
            galley,
            Color32::PLACEHOLDER,
        );
    }
    if !detail.is_empty() {
        painter.text(
            rect.left_bottom() + egui::vec2(12.0, -8.0),
            Align2::LEFT_BOTTOM,
            detail,
            FontId::proportional(12.0),
            visuals.weak_text_color(),
        );
    }
}

fn card_summary(item: &Item) -> Option<String> {
    item.synopsis
        .as_deref()
        .or_else(|| item.text.lines().next())
        .map(|text| {
            let mut chars = text.chars();
            let mut summary = chars.by_ref().take(150).collect::<String>();
            if chars.next().is_some() {
                summary.push('…');
            }
            summary
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::project::Kind;

    #[test]
    fn ddm_t01_outline_and_cards_use_display_order_and_keep_view() {
        use crate::{document_duplicate::{Origin, tests::{fixture, titles, add_prior_edit}}, TreeAction};
        for cards in [false, true] {
            for full in [false, true] {
                let (mut workspace, draft, ids) = fixture(&["A", "Keep", "B", "C"]);
                workspace.open_in_pane(Some(draft), false);
                add_prior_edit(&mut workspace);
                workspace.board.groups.insert(
                    (draft, false),
                    GroupSession {
                        mode: CardArrangement::Freeform,
                        sort: Sort::Title,
                        reverse: true,
                        ..Default::default()
                    },
                );
                workspace
                    .project
                    .group_views
                    .move_card(draft, ids[2], CardPosition::new(0, 0));
                workspace
                    .project
                    .group_views
                    .move_card(draft, ids[0], CardPosition::new(0, 360));
                let ctx = egui::Context::default();
                let mut outcome = None;
                let _ = ctx.run_ui(Default::default(), |ui| {
                    outcome = Some(workspace.board.draw(ui, &mut workspace.project, draft, false, cards,
                        &mut workspace.preferences.group_filter_defaults));
                });
                let mut outcome = outcome.unwrap();
                for (id, modifiers) in [(ids[0], egui::Modifiers::NONE), (ids[2], egui::Modifiers::COMMAND)] {
                    outcome.collection.as_mut().unwrap().clicked = Some((id, modifiers));
                    update_group_selection(workspace.board.groups.get_mut(&(draft, false)).unwrap(), &outcome);
                }
                let ordered = workspace.board.duplicate_selection(draft, false);
                assert_eq!(ordered, [ids[2], ids[0]]);
                workspace.request_document_duplication(ordered, full, Origin::Group { id: draft, secondary: false });
                let copies = if full { ["B-1", "A-1"] } else { ["B", "A"] };
                assert_eq!(titles(&workspace.project, draft), ["A", copies[0], copies[1], "Keep", "B", "C"]);
                let rows = &workspace.project.get(draft).unwrap().children;
                assert_eq!(workspace.board.duplicate_selection(draft, false), [rows[1].id, rows[2].id]);
                assert_eq!(workspace.selected, Some(draft));
                assert!(!workspace.can_replay_binder_history(false));
                workspace.apply_tree_action(TreeAction::BinderHistory { redo: false });
                assert_eq!(titles(&workspace.project, draft), ["A", copies[0], copies[1], "Keep", "B", "C"]);
            }
        }
    }

    #[test]
    fn dm_t01_group_outline_display_order_and_freeform_binder_order() {
        use crate::document_merge::tests::{documents, run, saved};
        for cards in [false, true] {
            let (mut workspace, draft, ids) = documents(&["first", "unrelated", "last"]);
            let [a, unrelated, b] = ids.as_slice() else {
                unreachable!()
            };
            workspace.open_in_pane(Some(draft), false);
            let ctx = egui::Context::default();
            workspace.board.groups.insert(
                (draft, false),
                GroupSession {
                    mode: CardArrangement::Freeform,
                    sort: Sort::Title,
                    reverse: true,
                    ..Default::default()
                },
            );
            workspace
                .project
                .group_views
                .move_card(draft, *a, CardPosition::new(320, 240));
            workspace
                .project
                .group_views
                .move_card(draft, *b, CardPosition::new(0, 0));
            let path = saved(&mut workspace);
            let mut outcome = None;
            let _ = ctx.run_ui(Default::default(), |ui| {
                outcome = Some(workspace.board.draw(
                    ui,
                    &mut workspace.project,
                    draft,
                    false,
                    cards,
                    &mut workspace.preferences.group_filter_defaults,
                ));
            });
            let mut outcome = outcome.unwrap();
            for (index, id) in [*b, *a].into_iter().enumerate() {
                outcome.collection.as_mut().unwrap().clicked = Some((
                    id,
                    if index == 0 {
                        egui::Modifiers::NONE
                    } else {
                        egui::Modifiers::COMMAND
                    },
                ));
                update_group_selection(
                    workspace.board.groups.get_mut(&(draft, false)).unwrap(),
                    &outcome,
                );
            }
            let (ordered, source) = workspace.active_merge_selection();
            let (survivor, consumed, body) = if cards {
                (*a, *b, "first\n\nlast")
            } else {
                (*b, *a, "last\n\nfirst")
            };
            assert_eq!(ordered, [survivor, consumed]);
            workspace.request_document_merge(ordered, source);
            run(&mut workspace, &ctx, Default::default());
            assert_eq!(workspace.problem, None);
            assert_eq!(workspace.board.merge_selection(draft, false), [survivor]);
            let reopened = Project::read(&path).unwrap();
            assert_eq!(reopened.get(survivor).unwrap().text, body);
            assert!(crate::document_merge::tests::in_trash(&reopened, consumed));
            assert_eq!(reopened.get(*unrelated).unwrap().text, "unrelated");
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn group_export_uses_filtered_root_order_and_binder_child_order() {
        let mut project = Project::new("Project");
        let root = &mut project.items[0];
        let mut alpha = Item::new("Keep Alpha", Kind::Folder);
        alpha.children.push(Item::new("Zulu", Kind::Text));
        alpha.children.push(Item::new("Alpha", Kind::Text));
        let beta = Item::new("Keep Beta", Kind::Text);
        let expected = [
            beta.id,
            alpha.id,
            alpha.children[0].id,
            alpha.children[1].id,
        ];
        root.children = vec![alpha, Item::new("Omit", Kind::Text), beta];
        let mut board = BoardView::default();
        board.groups.insert(
            (root.id, true),
            GroupSession {
                sort: Sort::Title,
                reverse: true,
                ..Default::default()
            },
        );
        let root = &project.items[0];
        board.panes[1].prepare(&[root.id], false, Default::default());
        board.panes[1].filter.open = true;
        board.panes[1].filter.query = "Keep".into();
        assert_eq!(board.group_export_ids(&project, root, true), expected);
        assert_eq!(board.group_export_ids(&project, root, false).len(), 5);
    }

    #[test]
    fn group_filter_board_uses_direct_children_and_outline_uses_descendants() {
        let mut project = Project::new("Scope");
        let group = &mut project.items[0];
        let direct = Item::new("Match Child", Kind::Text);
        let mut folder = Item::new("Folder", Kind::Folder);
        let grandchild = Item::new("Match Grandchild", Kind::Text);
        let (direct_id, grandchild_id) = (direct.id, grandchild.id);
        folder.children.push(grandchild);
        group.children = vec![direct, folder];
        project.items[1]
            .children
            .push(Item::new("Match Outside", Kind::Text));
        let pane = FilterPane {
            filter: GroupFilter {
                open: true,
                query: "Match".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            group_matches(&project, &project.items[0], true, &pane),
            [direct_id]
        );
        assert_eq!(
            group_matches(&project, &project.items[0], false, &pane),
            [direct_id, grandchild_id],
        );
    }

    #[test]
    fn collection_outline_sort_and_board_filter_leave_stored_order_and_layout_intact() {
        use scribbler::organization::CollectionKind;

        let ctx = egui::Context::default();
        let mut project = Project::new("Collection display");
        let [c, a, b, outside] =
            ["C", "A", "B", "A outside"].map(|title| Item::new(title, Kind::Text));
        let members = [c.id, a.id, b.id];
        project.items[0].children = vec![c, a, b, outside];
        let id = project
            .organization_state
            .get_or_insert_with(Default::default)
            .create_collection(
                "Order",
                CollectionKind::Standard {
                    items: members.to_vec(),
                },
            );
        let mut board = BoardView::default();
        let mut arrangement = CardArrangement::Freeform;
        board.groups.entry((id, false)).or_default().sort = Sort::Title;
        let mut draw = |board: &mut BoardView, cards| {
            let mut observed = None;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                observed = Some(board.draw_collection(
                    ui,
                    &mut project,
                    CollectionBoard {
                        id,
                        members: &members,
                        selected: &[],
                        secondary: false,
                        cards,
                        editable: true,
                        arrangement: &mut arrangement,
                    },
                    &mut FilterTextOptions::default(),
                ));
            });
            observed.unwrap()
        };
        let outcome = draw(&mut board, false);
        assert_eq!(
            outcome.collection.unwrap().display_order,
            [members[1], members[2], members[0]]
        );

        board.panes[0].prepare(&[id], true, FilterTextOptions::default());
        board.panes[0].filter.query = "A".into();
        board.request_find(false);
        let outcome = draw(&mut board, true);
        assert!(outcome.filtered);
        assert_eq!(outcome.collection.unwrap().display_order, [members[1]]);
        board.panes[0].filter.open = false;
        let outcome = draw(&mut board, true);
        assert!(!outcome.filtered);
        assert_eq!(outcome.collection.unwrap().display_order, members);
        assert_eq!(arrangement, CardArrangement::Freeform);
        assert_eq!(
            project
                .organization_state
                .unwrap()
                .collection(id)
                .unwrap()
                .kind,
            CollectionKind::Standard {
                items: members.to_vec()
            },
        );
    }

    #[test]
    fn group_filter_keeps_queries_per_split_and_seeds_new_editors() {
        let ctx = egui::Context::default();
        let mut project = Project::new("Split");
        let group = project.items[0].id;
        let mut board = BoardView::default();
        let mut defaults = FilterTextOptions::default();
        board.panes[0].prepare(&[group], false, defaults);
        board.panes[0].filter.query = "first".into();
        board.panes[0].filter.additional = true;
        board.panes[0].filter.open = true;
        defaults.include_text_and_notes = true;
        board.panes[1].prepare(&[group], false, defaults);
        board.panes[1].filter.query = "second".into();
        assert!(!board.panes[0].filter.text.include_text_and_notes);
        assert!(board.panes[1].filter.text.include_text_and_notes);

        board.panes[0].prepare(&[group], true, defaults);
        assert!(!board.panes[0].filter.open);
        board.request_find(false);
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            board.draw(ui, &mut project, group, false, true, &mut defaults);
        });
        assert!(board.panes[0].filter.open);
        assert!(board.panes[0].filter.additional);
        assert_eq!(board.panes[0].filter.query, "first");
        assert_eq!(board.panes[1].filter.query, "second");

        board.close_split();
        defaults.include_text_and_notes = false;
        board.panes[1].prepare(&[group], false, defaults);
        assert!(board.panes[1].filter.query.is_empty());
        assert!(!board.panes[1].filter.text.include_text_and_notes);
    }

    #[test]
    fn clicking_and_editing_one_split_filter_preserves_the_other_query() {
        let ctx = egui::Context::default();
        let mut project = Project::new("Split filters");
        let group = project.items[0].id;
        let vista = Item::new("Vista", Kind::Text);
        let alpha = Item::new("  Älpha ( witness", Kind::Text);
        let (vista_id, alpha_id) = (vista.id, alpha.id);
        project.items[0].children = vec![vista, alpha];
        let mut board = BoardView::default();
        board.panes[0].filter.query = "^Vista$".into();
        board.panes[1].filter.query = "Second".into();
        let mut defaults = FilterTextOptions {
            regex: true,
            ..Default::default()
        };
        let mut draw = |board: &mut BoardView, events| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.columns(2, |panes| {
                        board.draw(
                            &mut panes[0],
                            &mut project,
                            group,
                            false,
                            true,
                            &mut defaults,
                        );
                        board.draw(
                            &mut panes[1],
                            &mut project,
                            group,
                            true,
                            false,
                            &mut defaults,
                        );
                    });
                },
            );
            ctx.memory(|memory| memory.focused())
        };

        board.request_find(false);
        let left = draw(&mut board, Vec::new()).unwrap();
        board.request_find(true);
        let right = draw(&mut board, Vec::new()).unwrap();
        assert_ne!(left, right);

        board.request_find(false);
        assert_eq!(draw(&mut board, Vec::new()), Some(left));
        let pos = ctx.read_response(right).unwrap().rect.center();
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(
            &mut board,
            vec![egui::Event::PointerMoved(pos), click(true)],
        );
        assert_eq!(draw(&mut board, vec![click(false)]), Some(right));

        let query = "  Älpha (";
        draw(
            &mut board,
            vec![
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
                egui::Event::Paste(query.into()),
            ],
        );
        assert_eq!(board.panes[0].filter.query, "^Vista$");
        assert_eq!(board.panes[1].filter.query, query);
        assert!(board.panes.iter().all(|pane| pane.filter.open));
        let group = project.get(group).unwrap();
        assert_eq!(
            group_matches(&project, group, true, &board.panes[0]),
            [vista_id]
        );
        assert_eq!(
            group_matches(&project, group, false, &board.panes[1]),
            [alpha_id]
        );
    }

    #[test]
    fn group_filter_keyboard_transfers_focus_and_escape_clears_then_closes() {
        let ctx = egui::Context::default();
        let mut project = Project::new("Keyboard");
        let group = project.items[0].id;
        let child = Item::new("Keyboard target", Kind::Text);
        let child_id = child.id;
        project.items[0].children = vec![child];
        let mut board = BoardView::default();
        board.panes[0].filter.query = "Keyboard".into();
        board.request_find(false);
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut draw = |board: &mut BoardView, events| {
            let mut observed = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    observed = Some(board.draw(
                        ui,
                        &mut project,
                        group,
                        false,
                        false,
                        &mut FilterTextOptions::default(),
                    ));
                },
            );
            observed.unwrap()
        };
        draw(&mut board, Vec::new());
        let entered = draw(&mut board, vec![key(egui::Key::Enter)]);
        assert_eq!(entered.focus_result, Some(child_id));
        assert_eq!(entered.opened, None);
        board.request_find(false);
        draw(&mut board, Vec::new());
        draw(&mut board, vec![key(egui::Key::Escape)]);
        assert!(board.panes[0].filter.open);
        assert!(board.panes[0].filter.query.is_empty());
        draw(&mut board, vec![key(egui::Key::Escape)]);
        assert!(!board.panes[0].filter.open);
    }

    #[test]
    fn selection_rows_reveal_only_open_groups() {
        let mut root = Item::new("Root", scribbler::project::Kind::Folder);
        let mut nested = Item::new("Nested", scribbler::project::Kind::Folder);
        let leaf = Item::new("Leaf", scribbler::project::Kind::Text);
        let leaf_id = leaf.id;
        nested.children.push(leaf);
        let nested_id = nested.id;
        root.children.push(nested);

        let root_id = root.id;
        let mut project = Project::new("Outline");
        project.items.push(root);
        let root = project.get(root_id).unwrap();
        let session = GroupSession::default();
        let mut expanded = HashSet::from([nested_id]);
        let mut visible = Vec::new();
        append_outline_rows(root, 0, &expanded, &mut visible, &project, &session);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].disclosure, Some(false));

        expanded.insert(root.id);
        visible.clear();
        append_outline_rows(root, 0, &expanded, &mut visible, &project, &session);
        assert_eq!(
            visible
                .iter()
                .map(|row| (row.id, row.depth))
                .collect::<Vec<_>>(),
            [(root.id, 0), (nested_id, 1), (leaf_id, 2)]
        );
        assert_eq!(visible[2].disclosure, None);
    }

    #[test]
    fn dragging_freeform_card_updates_position_on_release() {
        let ctx = egui::Context::default();
        let item = Item::new("Card", Kind::Text);
        let project = Project::new("Test");
        let initial = CardPosition::new(0, 0);
        let mut session = GroupSession::default();
        let mut anchor = egui::Pos2::ZERO;
        let mut frame = |events| {
            let mut dropped = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    anchor = ui.cursor().min + egui::vec2(35.0, 35.0);
                    dropped = freeform(
                        ui,
                        &[(&item, initial)],
                        &project,
                        [false; 3],
                        CardSizing::default(),
                        &mut session,
                        &mut BoardOutcome::default(),
                    );
                },
            );
            (anchor, dropped)
        };
        let (from, _) = frame(Vec::new());
        let to = from + egui::vec2(100.0, 55.0);
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let press = || vec![egui::Event::PointerMoved(from), pointer(from, true)];
        assert!(frame(press()).1.is_none());
        assert!(frame(vec![egui::Event::PointerMoved(to)]).1.is_none());
        assert!(frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]).1.is_none());
        assert!(frame(vec![pointer(to, false)]).1.is_none());

        assert!(frame(press()).1.is_none());
        assert!(frame(vec![egui::Event::PointerMoved(to)]).1.is_none());
        assert_eq!(
            frame(vec![pointer(to, false)]).1,
            Some((item.id, CardPosition::new(100, 55)))
        );

        assert_eq!(
            frame(vec![
                egui::Event::PointerMoved(from),
                pointer(from, true),
                egui::Event::PointerMoved(to),
                pointer(to, false),
            ]).1,
            Some((item.id, CardPosition::new(100, 55)))
        );
    }
}

#[cfg(test)]
mod outliner_filter_tests;

#[cfg(test)]
mod card_sizing_tests;
