use crate::{
    metadata::{FieldDefinition, FieldValue},
    organization::CardArrangement,
    progress::Counts,
    project::{Item, ItemTimestamp, Kind, Project},
    regex_search::{Bounds, Pattern},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

mod card_sizing;
pub use card_sizing::{CardRatio, CardSizing, MAX_CARD_WIDTH, MIN_CARD_WIDTH};

/// The presentation a container can remember independently of either editor.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupViewMode {
    Document,
    Scrivenings,
    Corkboard,
    Outline,
}

/// View dimensions used by projects that stored integer pixel coordinates.
pub const CARD_SIZE: [u32; 2] = [180, 100];
const CARD_STEP_X: u32 = 196;
const CARD_STEP_Y: u32 = 130;
const LEGACY_CARD_STEP_Y: u32 = 116;
const MAX_CARD_UNITS: f64 = 2_000.0;
const MAX_COORDINATE: u32 = 200_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CardPosition {
    pub x: u32,
    pub y: u32,
}

impl CardPosition {
    pub fn new(x: u32, y: u32) -> Self {
        Self {
            x: x.min(MAX_COORDINATE),
            y: y.min(MAX_COORDINATE),
        }
    }

    fn default_for_index(index: usize, step_y: u32) -> Self {
        let row = u32::try_from(index / 3).unwrap_or(u32::MAX);
        Self::new(index as u32 % 3 * CARD_STEP_X, row.saturating_mul(step_y))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SavedCardPosition {
    x: f64,
    y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<ItemTimestamp>,
}

impl SavedCardPosition {
    pub fn new(x: f64, y: f64, timestamp: Option<ItemTimestamp>) -> Option<Self> {
        (x.abs() <= MAX_CARD_UNITS && y.abs() <= MAX_CARD_UNITS).then_some(Self { x, y, timestamp })
    }

    pub fn coordinates(&self) -> [f64; 2] {
        [self.x, self.y]
    }

    fn at_width(&self, width: u32) -> CardPosition {
        CardPosition {
            x: (self.x * f64::from(width)).round() as u32,
            y: (self.y * f64::from(width)).round() as u32,
        }
    }
}

impl PartialEq for SavedCardPosition {
    fn eq(&self, other: &Self) -> bool {
        self.x.to_bits() == other.x.to_bits()
            && self.y.to_bits() == other.y.to_bits()
            && self.timestamp == other.timestamp
    }
}

impl Eq for SavedCardPosition {}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct GroupViews {
    #[serde(default)]
    positions: BTreeMap<Uuid, BTreeMap<Uuid, CardPosition>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    saved_positions: BTreeMap<Uuid, BTreeMap<Uuid, SavedCardPosition>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    arrangements: BTreeMap<Uuid, CardArrangement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    card_sizing: Option<[CardSizing; 2]>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    legacy_grid: bool,
    #[serde(default, skip_serializing_if = "OutlineColumns::is_default")]
    pub outline_columns: OutlineColumns,
    #[serde(default, skip_serializing_if = "outline_title_icons_all_visible")]
    pub outline_title_icons_hidden: [bool; 2],
    #[serde(default, skip_serializing_if = "OutlineCountColumns::are_hidden")]
    pub outline_count_columns: [OutlineCountColumns; 2],
    #[serde(default, skip_serializing_if = "OutlineCustomColumn::unset")]
    pub outline_custom_columns: [Option<Vec<OutlineCustomColumn>>; 2],
    #[serde(default, skip_serializing_if = "OutlineRowPresentation::are_default")]
    pub outline_row_presentation: [OutlineRowPresentation; 2],
    #[serde(default, skip_serializing_if = "outline_title_widths_unset")]
    pub outline_title_widths: [Option<u16>; 2],
    #[serde(default, skip_serializing_if = "OutlineKeywordColumn::are_default")]
    pub outline_keywords: [OutlineKeywordColumn; 2],
    #[serde(default, skip_serializing_if = "outline_numbering_hidden")]
    pub outline_numbering: [bool; 2],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binder_label_colors: bool,
}

fn outline_title_icons_all_visible(hidden: &[bool; 2]) -> bool {
    *hidden == [false; 2]
}

fn outline_title_widths_unset(widths: &[Option<u16>; 2]) -> bool {
    widths.iter().all(Option::is_none)
}

fn outline_numbering_hidden(numbering: &[bool; 2]) -> bool {
    *numbering == [false; 2]
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct OutlineColumns {
    pub title: bool,
    pub synopsis: bool,
    pub show_synopsis: bool,
    pub label: bool,
    pub status: bool,
    pub keywords: bool,
    pub custom: bool,
    pub created_date: bool,
    pub modified_date: bool,
    pub targets: bool,
    pub compile_only_totals: bool,
    pub compile_inclusion: bool,
    pub section_type: bool,
}

impl Default for OutlineColumns {
    fn default() -> Self {
        Self {
            title: true,
            synopsis: true,
            show_synopsis: true,
            label: true,
            status: true,
            keywords: false,
            custom: false,
            created_date: false,
            modified_date: false,
            targets: true,
            compile_only_totals: false,
            compile_inclusion: false,
            section_type: true,
        }
    }
}

impl OutlineColumns {
    pub fn has_visible_columns(self) -> bool {
        [
            self.title,
            self.label,
            self.status,
            self.keywords,
            self.section_type,
            self.compile_inclusion,
            self.created_date,
            self.modified_date,
            self.targets,
        ]
        .into_iter()
        .any(|visible| visible)
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct OutlineKeywordColumn {
    pub visible: Option<bool>,
    pub color_chips: bool,
}

impl Default for OutlineKeywordColumn {
    fn default() -> Self {
        Self {
            visible: None,
            color_chips: true,
        }
    }
}

impl OutlineKeywordColumn {
    fn are_default(panes: &[Self; 2]) -> bool {
        *panes == [Self::default(); 2]
    }
}

impl GroupViews {
    pub fn outline_keywords_visible(&self, secondary: bool) -> bool {
        self.outline_keywords[usize::from(secondary)]
            .visible
            .unwrap_or(self.outline_columns.keywords)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct OutlineRowPresentation {
    pub fixed_height: bool,
    pub show_synopses: Option<bool>,
}

impl OutlineRowPresentation {
    fn are_default(panes: &[Self; 2]) -> bool {
        *panes == [Self::default(); 2]
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct OutlineCustomColumn {
    pub field: Uuid,
    pub width: u16,
    pub visible: bool,
}

impl OutlineCustomColumn {
    pub const MIN_WIDTH: u16 = 64;
    pub const MAX_WIDTH: u16 = 640;

    pub fn new(field: Uuid) -> Self {
        Self {
            field,
            width: 128,
            visible: true,
        }
    }

    fn unset(columns: &[Option<Vec<Self>>; 2]) -> bool {
        columns.iter().all(Option::is_none)
    }
}

impl GroupViews {
    pub fn custom_columns(
        &self,
        fields: &[FieldDefinition],
        secondary: bool,
    ) -> Vec<OutlineCustomColumn> {
        match &self.outline_custom_columns[usize::from(secondary)] {
            Some(columns) => columns
                .iter()
                .copied()
                .filter(|column| fields.iter().any(|field| field.id == column.field))
                .collect(),
            None if self.outline_columns.custom => fields
                .iter()
                .map(|field| OutlineCustomColumn::new(field.id))
                .collect(),
            None => Vec::new(),
        }
    }

    pub fn migrate_custom_columns(&mut self, fields: &[FieldDefinition]) {
        if self.outline_columns.custom {
            for columns in &mut self.outline_custom_columns {
                columns.get_or_insert_with(|| {
                    fields
                        .iter()
                        .map(|field| OutlineCustomColumn::new(field.id))
                        .collect()
                });
            }
            self.outline_columns.custom = false;
        }
    }

    pub fn reconcile_custom_columns(&mut self, fields: &[FieldDefinition]) {
        for (index, columns) in self.outline_custom_columns.iter_mut().enumerate() {
            if let Some(columns) = columns {
                let before = columns.len();
                columns.retain(|column| fields.iter().any(|field| field.id == column.field));
                let standard = OutlineColumns {
                    keywords: self.outline_keywords[index]
                        .visible
                        .unwrap_or(self.outline_columns.keywords),
                    ..self.outline_columns
                };
                if columns.len() != before
                    && !standard.has_visible_columns()
                    && !self.outline_count_columns[index]
                        .visibility()
                        .into_iter()
                        .any(|visible| visible)
                    && !columns.iter().any(|column| column.visible)
                {
                    self.outline_columns.title = true;
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct OutlineCountColumns {
    pub words: bool,
    pub characters: bool,
    pub total_words: bool,
    pub total_characters: bool,
}

impl OutlineCountColumns {
    pub const HEADINGS: [&str; 4] = ["Words", "Characters", "Total Words", "Total Characters"];

    pub fn visibility(self) -> [bool; 4] {
        [
            self.words,
            self.characters,
            self.total_words,
            self.total_characters,
        ]
    }

    pub fn are_hidden(columns: &[Self; 2]) -> bool {
        *columns == [Self::default(); 2]
    }
}

/// Shared Outliner grid and export counts. A row's displayed total differs from
/// its contribution to its parent only when Compile-only counts exclude a leaf.
pub struct OutlineCounts {
    compile_only: bool,
    contributions: HashMap<Uuid, Counts>,
}

impl OutlineCounts {
    pub fn new(compile_only: bool) -> Self {
        Self {
            compile_only,
            contributions: HashMap::new(),
        }
    }

    pub fn values(&mut self, item: &Item, include_totals: bool) -> [i64; 4] {
        let local = Counts::from_text(&item.text);
        let total = if include_totals && !item.children.is_empty() {
            self.contribution(item, local)
        } else {
            local
        };
        [local.words, local.characters, total.words, total.characters]
    }

    fn contribution(&mut self, item: &Item, local: Counts) -> Counts {
        if let Some(total) = self.contributions.get(&item.id) {
            return *total;
        }
        let mut total = if !self.compile_only || item.included {
            local
        } else {
            Counts::default()
        };
        for child in &item.children {
            let child_total = self.contribution(child, Counts::from_text(&child.text));
            total.words = total.words.saturating_add(child_total.words);
            total.characters = total.characters.saturating_add(child_total.characters);
        }
        self.contributions.insert(item.id, total);
        total
    }
}

fn scale_card_distance(distance: u32, width: u32) -> u32 {
    (f64::from(distance) * f64::from(width) / f64::from(CARD_SIZE[0])).round() as u32
}

impl GroupViews {
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
            && self.saved_positions.is_empty()
            && self.arrangements.is_empty()
            && self.card_sizing.is_none()
            && !self.legacy_grid
            && self.outline_columns.is_default()
            && outline_title_icons_all_visible(&self.outline_title_icons_hidden)
            && OutlineCountColumns::are_hidden(&self.outline_count_columns)
            && OutlineCustomColumn::unset(&self.outline_custom_columns)
            && OutlineRowPresentation::are_default(&self.outline_row_presentation)
            && outline_title_widths_unset(&self.outline_title_widths)
            && OutlineKeywordColumn::are_default(&self.outline_keywords)
            && outline_numbering_hidden(&self.outline_numbering)
            && !self.binder_label_colors
    }

    pub fn position(&self, group: Uuid, card: Uuid, index: usize) -> CardPosition {
        self.position_at_width(group, card, index, CARD_SIZE[0])
    }

    pub fn position_at_width(
        &self,
        group: Uuid,
        card: Uuid,
        index: usize,
        width: u32,
    ) -> CardPosition {
        if let Some(position) = self.saved_position(group, card) {
            return position.at_width(width);
        }
        let baseline = self
            .legacy_position(group, card)
            .unwrap_or_else(|| CardPosition::default_for_index(index, self.card_step_y()));
        CardPosition {
            x: scale_card_distance(baseline.x, width),
            y: scale_card_distance(baseline.y, width),
        }
    }

    fn legacy_position(&self, board: Uuid, card: Uuid) -> Option<CardPosition> {
        self.positions
            .get(&board)?
            .get(&card)
            .map(|position| CardPosition::new(position.x, position.y))
    }

    fn card_step_y(&self) -> u32 {
        if self.legacy_grid { LEGACY_CARD_STEP_Y } else { CARD_STEP_Y }
    }

    pub(crate) fn migrate_card_sizing(&mut self) {
        if self.card_sizing.is_none() && self.positions.values().any(|cards| !cards.is_empty()) {
            self.card_sizing = Some([CardSizing::legacy(); 2]);
            self.legacy_grid = true;
        }
    }

    pub fn card_sizing(&self, secondary: bool) -> CardSizing {
        self.card_sizing.unwrap_or_default()[usize::from(secondary)].bounded()
    }

    pub fn set_card_sizing(&mut self, secondary: bool, sizing: CardSizing) -> bool {
        let sizing = sizing.bounded();
        if self.card_sizing(secondary) == sizing {
            return false;
        }
        self.card_sizing.get_or_insert_with(Default::default)[usize::from(secondary)] = sizing;
        true
    }

    pub fn saved_position(&self, board: Uuid, card: Uuid) -> Option<&SavedCardPosition> {
        self.saved_positions.get(&board)?.get(&card)
    }

    pub(crate) fn set_saved_positions(
        &mut self,
        board: Uuid,
        positions: BTreeMap<Uuid, SavedCardPosition>,
    ) {
        if !positions.is_empty() {
            self.saved_positions.insert(board, positions);
        }
    }

    pub fn arrangement(&self, group: Uuid) -> Option<CardArrangement> {
        self.arrangements.get(&group).copied()
    }

    pub fn set_arrangement(&mut self, group: Uuid, arrangement: CardArrangement) -> bool {
        self.arrangements.insert(group, arrangement) != Some(arrangement)
    }

    /// Moves a card using coordinates at the historical 180-point reference width.
    pub fn move_card(&mut self, group: Uuid, card: Uuid, position: CardPosition) -> bool {
        self.move_card_at_width(
            group,
            card,
            CardPosition::new(position.x, position.y),
            CARD_SIZE[0],
        )
    }

    pub fn move_card_at_width(
        &mut self,
        group: Uuid,
        card: Uuid,
        position: CardPosition,
        width: u32,
    ) -> bool {
        let scale = f64::from(width);
        let Some(moved) = SavedCardPosition::new(
            f64::from(position.x) / scale,
            f64::from(position.y) / scale,
            None,
        ) else {
            return false;
        };
        if self
            .saved_position(group, card)
            .is_some_and(|prior| prior.at_width(width) == position)
        {
            return false;
        }
        if let Some(positions) = self.positions.get_mut(&group) {
            positions.remove(&card);
        }
        self.saved_positions
            .entry(group)
            .or_default()
            .insert(card, moved);
        true
    }

    fn preserve_fallback_positions(
        &mut self,
        board: Uuid,
        positions: Vec<(Uuid, CardPosition)>,
        width: u32,
    ) {
        for (card, position) in positions {
            if self.saved_position(board, card).is_none()
                && self.legacy_position(board, card).is_none()
            {
                self.move_card_at_width(board, card, position, width);
            }
        }
    }

    pub fn visual_card_order(
        &self,
        group: Uuid,
        cards: impl IntoIterator<Item = Uuid>,
    ) -> Vec<Uuid> {
        self.visual_card_order_at_width(group, cards, CARD_SIZE[0])
    }

    pub fn visual_card_order_at_width(
        &self,
        group: Uuid,
        cards: impl IntoIterator<Item = Uuid>,
        width: u32,
    ) -> Vec<Uuid> {
        self.ordered_positions(group, cards, width)
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    pub(crate) fn remap(&mut self, old: &[Item], new: &[Item]) {
        let mut mapped = Self::default();
        for (source, destination) in old.iter().zip(new) {
            mapped.copy_positions_from(self, source, destination);
        }
        self.positions = mapped.positions;
        self.saved_positions = mapped.saved_positions;
        self.arrangements = mapped.arrangements;
    }

    pub(crate) fn copy_positions_from(&mut self, from: &Self, source: &Item, destination: &Item) {
        if let Some(arrangement) = from.arrangement(source.id) {
            self.set_arrangement(destination.id, arrangement);
        }
        self.copy_board_positions(
            from,
            source.id,
            destination.id,
            source.children.iter().zip(&destination.children).map(|(old, new)| (old.id, new.id)),
        );
        for (old, new) in source.children.iter().zip(&destination.children) {
            self.copy_positions_from(from, old, new);
        }
    }

    pub(crate) fn copy_board_positions(
        &mut self,
        source: &Self,
        old_board: Uuid,
        new_board: Uuid,
        cards: impl IntoIterator<Item = (Uuid, Uuid)>,
    ) {
        for (old, new) in cards {
            if let Some(position) = source.saved_position(old_board, old) {
                self.saved_positions
                    .entry(new_board)
                    .or_default()
                    .insert(new, position.clone());
            } else if let Some(position) = source.positions.get(&old_board).and_then(|cards| cards.get(&old)) {
                self.move_card_at_width(new_board, new, *position, CARD_SIZE[0]);
            }
        }
    }

    pub(crate) fn extend_positions(&mut self, copied: Self) {
        self.positions.extend(copied.positions);
        self.saved_positions.extend(copied.saved_positions);
        self.arrangements.extend(copied.arrangements);
    }

    fn ordered_positions(
        &self,
        group: Uuid,
        cards: impl IntoIterator<Item = Uuid>,
        width: u32,
    ) -> Vec<(Uuid, CardPosition)> {
        let mut positions = cards
            .into_iter()
            .enumerate()
            .map(|(index, id)| (id, self.position_at_width(group, id, index, width)))
            .collect::<Vec<_>>();
        let row_height = scale_card_distance(LEGACY_CARD_STEP_Y, width).max(1);
        positions.sort_by_key(|(_, position)| (position.y / row_height, position.x, position.y));
        positions
    }
}

impl Project {
    /// Commits the board's left-to-right order within visual rows.
    pub fn commit_group_board_order(&mut self, group: Uuid) -> bool {
        self.commit_group_board_order_at_width(group, CARD_SIZE[0])
    }

    pub fn commit_group_board_order_at_width(&mut self, group: Uuid, width: u32) -> bool {
        let Some(item) = self.get(group) else {
            return false;
        };
        let positions = self.group_views.ordered_positions(
            group,
            item.children.iter().map(|item| item.id),
            width,
        );
        if item
            .children
            .iter()
            .map(|child| child.id)
            .eq(positions.iter().map(|(id, _)| *id))
        {
            return false;
        }
        let ranks: BTreeMap<_, _> = positions
            .iter()
            .enumerate()
            .map(|(index, (id, _))| (*id, index))
            .collect();
        self.get_mut(group)
            .expect("board group still exists")
            .children
            .sort_by_key(|child| ranks[&child.id]);
        // Save even the original grid placements so new Binder order never
        // changes the coordinates of undragged cards.
        self.group_views
            .preserve_fallback_positions(group, positions, width);
        true
    }

    pub fn commit_collection_board_order(&mut self, collection: Uuid) -> bool {
        self.commit_collection_board_order_at_width(collection, CARD_SIZE[0])
    }

    pub fn commit_collection_board_order_at_width(&mut self, collection: Uuid, width: u32) -> bool {
        use crate::organization::CollectionKind;
        let Some(organization) = self.organization_state.as_mut() else {
            return false;
        };
        let Some(CollectionKind::Standard { items }) = organization
            .collection(collection)
            .map(|collection| &collection.kind)
        else {
            return false;
        };
        let positions =
            self.group_views
                .ordered_positions(collection, items.iter().copied(), width);
        let order = positions.iter().map(|(id, _)| *id).collect();
        let changed = organization
            .reorder_collection(collection, order)
            .unwrap_or(false);
        if changed {
            self.group_views
                .preserve_fallback_positions(collection, positions, width);
        }
        changed
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct FilterTextOptions {
    pub regex: bool,
    pub include_text_and_notes: bool,
}

#[derive(Clone, Copy)]
pub enum FilterSurface {
    Outline,
    OutlinePane {
        synopses: Option<bool>,
        secondary: bool,
    },
    Board {
        label: bool,
        status: bool,
        keywords: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FilterChoice {
    #[default]
    Any,
    Include,
    Exclude,
}

impl FilterChoice {
    fn accepts(self, occurs: bool) -> bool {
        match self {
            Self::Any => true,
            Self::Include => occurs,
            Self::Exclude => !occurs,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct MetadataCriterion {
    pub choice: FilterChoice,
    pub value: String,
}

impl MetadataCriterion {
    fn accepts(&self, value: Option<&str>) -> bool {
        self.value.is_empty() || self.choice.accepts(value == Some(self.value.as_str()))
    }
}

#[derive(Clone, Debug, Default)]
pub struct GroupFilter {
    pub open: bool,
    pub query: String,
    pub text: FilterTextOptions,
    pub additional: bool,
    pub draft: FilterChoice,
    pub compile: FilterChoice,
    pub label: MetadataCriterion,
    pub status: MetadataCriterion,
    pub section: MetadataCriterion,
    pub keyword: MetadataCriterion,
}

impl GroupFilter {
    pub fn active(&self) -> bool {
        self.open && (!self.query.is_empty() || self.additional)
    }

    pub fn matching_ids<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a Item>,
        project: &Project,
        surface: FilterSurface,
    ) -> Vec<Uuid> {
        let columns = project.group_views.outline_columns;
        let visible_custom = match surface {
            FilterSurface::Outline => project
                .group_views
                .custom_columns(&project.metadata.fields, false),
            FilterSurface::OutlinePane { secondary, .. } => {
                project.group_views.custom_columns(&project.metadata.fields, secondary)
            }
            FilterSurface::Board { .. } => Vec::new(),
        };
        let active = self.active();
        let pattern = (active && self.text.regex && !self.query.is_empty())
            .then(|| Pattern::new(&self.query, false))
            .flatten();
        let literal = self.query.to_lowercase();
        let matches = |value: &str| {
            !value.is_empty()
                && pattern.as_ref().map_or_else(
                    || value.to_lowercase().contains(&literal),
                    |pattern| {
                        pattern
                            .matches(value, 0..value.len(), Bounds::Scoped, "")
                            .first()
                            .is_some_and(|hit| !hit.range.is_empty())
                    },
                )
        };
        let draft = project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)
            .map(|item| item.id);
        let mut seen = std::collections::HashSet::new();
        candidates
            .into_iter()
            .filter(|item| seen.insert(item.id))
            .filter(|item| {
                if !active {
                    return true;
                }
                if !matches!(item.kind, Kind::Folder | Kind::Text) {
                    return false;
                }
                let metadata = &project.metadata;
                let label = metadata.label_name(item);
                let status = metadata.status_name(item);
                let keywords = || {
                    project
                        .organization_state
                        .iter()
                        .flat_map(|state| state.item_keywords(item.id))
                        .map(|keyword| keyword.name.as_str())
                };
                if self.additional {
                    let in_draft = self.draft != FilterChoice::Any
                        && draft.is_some_and(|root| {
                            crate::project_search::ancestor_path(project, item.id)
                                .is_some_and(|parents| parents.contains(&root))
                        });
                    if !self.draft.accepts(in_draft)
                        || !self.compile.accepts(item.included)
                        || !self.label.accepts(label)
                        || !self.status.accepts(status)
                        || !self.section.accepts(project.section_name(item.id))
                        || (!self.keyword.value.is_empty()
                            && !self
                                .keyword
                                .choice
                                .accepts(keywords().any(|name| name == self.keyword.value)))
                    {
                        return false;
                    }
                }
                if self.query.is_empty() {
                    return true;
                }
                let (title, synopsis, label_visible, status_visible, keyword_visible) =
                    match surface {
                        FilterSurface::Outline | FilterSurface::OutlinePane { .. } => (
                            columns.title,
                            match surface {
                                FilterSurface::OutlinePane {
                                    synopses: Some(visible),
                                    ..
                                } => visible,
                                _ => columns.synopsis && columns.show_synopsis,
                            },
                            columns.label,
                            columns.status,
                            project.group_views.outline_keywords_visible(matches!(
                                surface,
                                FilterSurface::OutlinePane { secondary: true, .. }
                            )),
                        ),
                        FilterSurface::Board {
                            label,
                            status,
                            keywords,
                        } => (
                            true,
                            true,
                            label || columns.label,
                            status || columns.status,
                            keywords || columns.keywords,
                        ),
                    };
                (title && matches(&item.title))
                    || (synopsis && item.synopsis.as_deref().is_some_and(matches))
                    || (label_visible && label.is_some_and(matches))
                    || (status_visible && status.is_some_and(matches))
                    || (keyword_visible && matches(&keywords().collect::<Vec<_>>().join(",")))
                    || visible_custom
                        .iter()
                        .filter(|column| column.visible)
                        .any(|column| {
                            metadata
                                .fields
                                .iter()
                                .find(|field| field.id == column.field)
                                .and_then(|field| custom_display(item, field))
                                .is_some_and(matches)
                        })
                    || (self.text.include_text_and_notes
                        && (matches(&item.text) || item.notes.as_deref().is_some_and(matches)))
            })
            .map(|item| item.id)
            .collect()
    }
}

pub fn custom_display<'a>(
    item: &'a Item,
    field: &'a crate::metadata::FieldDefinition,
) -> Option<&'a str> {
    match item.metadata.custom.get(&field.id)? {
        FieldValue::Text(value) | FieldValue::Date(value) => Some(value),
        FieldValue::List(id) => field
            .options
            .iter()
            .find(|item| item.id == *id)
            .map(|item| item.name.as_str()),
        FieldValue::Checkbox(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Kind;

    #[test]
    fn deleting_the_last_custom_column_checks_keywords_in_that_pane() {
        let custom = FieldDefinition::new("Custom", crate::metadata::FieldKind::Text);
        let witness = OutlineCustomColumn::new(custom.id);
        let mut views = GroupViews {
            outline_columns: OutlineColumns {
                title: false,
                label: false,
                status: false,
                keywords: true,
                section_type: false,
                targets: false,
                ..Default::default()
            },
            outline_custom_columns: [Some(vec![witness]), Some(vec![witness])],
            ..Default::default()
        };
        views.outline_keywords[0].visible = Some(false);
        views.reconcile_custom_columns(&[]);
        assert!(views.outline_columns.title);

        views.outline_columns.title = false;
        views.outline_custom_columns = [None, Some(vec![witness])];
        views.reconcile_custom_columns(&[]);
        assert!(!views.outline_columns.title);
    }

    #[test]
    fn outline_date_visibility_defaults_to_hidden_and_survives_reopen() {
        let legacy: GroupViews = serde_json::from_str(r#"{"positions":{}}"#).unwrap();
        assert!(legacy.is_empty());
        assert_eq!(legacy.outline_columns, OutlineColumns::default());

        let mut project = Project::new("Outliner");
        project.group_views.outline_columns.modified_date = true;
        let reopened: Project =
            serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        assert_eq!(
            reopened.group_views.outline_columns,
            project.group_views.outline_columns
        );
    }

    #[test]
    fn moved_board_card_survives_reopen_and_commit_preserves_all_coordinates() {
        let mut project = Project::new("Board");
        let group = project.items[0].id;
        let first = project.items[0].children[0].id;
        let second = Item::new("Second", Kind::Text);
        let second_id = second.id;
        assert!(project.insert(second, group, None));
        let moved = CardPosition::new(235, 181);
        assert!(project.group_views.move_card(group, first, moved));
        assert_eq!(project.items[0].children[0].id, first);
        let second_position = project.group_views.position(group, second_id, 1);
        let mut reopened: Project =
            serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        assert_eq!(reopened.group_views.position(group, first, 0), moved);
        assert_eq!(
            reopened.group_views.position(Uuid::new_v4(), first, 0),
            CardPosition::new(0, 0)
        );
        assert!(reopened.commit_group_board_order(group));
        assert_eq!(reopened.items[0].children[0].id, second_id);
        assert_eq!(
            reopened.group_views.position(group, second_id, 0),
            second_position
        );
        assert_eq!(reopened.group_views.position(group, first, 1), moved);
    }

    #[test]
    fn template_copy_transfers_board_positions_to_independent_group_and_card_ids() {
        let mut original = Project::new("Original");
        let old_group = original.items[0].id;
        let old_card = original.items[0].children[0].id;
        let position = CardPosition::new(90, 150);
        original
            .group_views
            .move_card(old_group, old_card, position);

        let mut copy = Project::from_template("Copy", &original);
        let new_group = copy.items[0].id;
        let new_card = copy.items[0].children[0].id;
        assert_ne!(old_group, new_group);
        assert_ne!(old_card, new_card);
        assert_eq!(copy.group_views.position(new_group, new_card, 0), position);
        assert_eq!(
            copy.group_views.position(old_group, old_card, 0),
            CardPosition::new(0, 0)
        );
        copy.group_views
            .move_card(new_group, new_card, CardPosition::new(23, 77));
        assert_eq!(
            original.group_views.position(old_group, old_card, 0),
            position
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn group_filter_regex_uses_anchors_first_match_and_literal_fallback() {
        let mut project = Project::new("Group filter");
        let items = ["Alpha (draft)", "word ALPHA", "Beta", "alpha\nbeta"]
            .map(|title| Item::new(title, Kind::Text));
        let [first, second, _, multiline] = items.each_ref().map(|item| item.id);
        project.items[0].children = items.into();
        let mut filter = GroupFilter {
            open: true,
            text: FilterTextOptions {
                regex: true,
                ..Default::default()
            },
            ..Default::default()
        };
        for (query, expected) in [
            ("^alpha", vec![first, multiline]),
            ("(?=alpha)", vec![]),
            ("alpha|(?=beta)", vec![first, second, multiline]),
            ("(?=alpha)|alpha", vec![]),
            ("^beta", vec![project.items[0].children[2].id, multiline]),
            ("alpha.beta", vec![]),
            ("(", vec![first]),
        ] {
            filter.query = query.into();
            assert_eq!(
                filter.matching_ids(&project.items[0].children, &project, FilterSurface::Outline),
                expected,
                "Query {query:?}",
            );
        }
        filter.query = "^alpha".into();
        filter.text.regex = false;
        assert!(
            filter
                .matching_ids(&project.items[0].children, &project, FilterSurface::Outline)
                .is_empty()
        );
    }

    #[test]
    fn group_filter_intersects_criteria_and_respects_field_visibility() {
        use crate::metadata::{Choice, FieldDefinition, FieldKind};

        let mut project = Project::new("Fields");
        let section = Choice::new("Chapter");
        let section_id = section.id;
        project.metadata.sections.push(section);
        let field = FieldDefinition::new("Reference", FieldKind::Text);
        let mut item = Item::new("First", Kind::Text);
        let item_id = item.id;
        item.included = true;
        item.metadata.section = Some(section_id);
        item.metadata
            .set(&field, Some(FieldValue::Text("qa-415".into())));
        item.notes = Some("some notes".into());
        project.metadata.fields.push(field);
        project.items[0].children = vec![item];
        let organization = project
            .organization_state
            .get_or_insert_with(Default::default);
        for name in ["qa", "415"] {
            let keyword = organization.create_keyword(name);
            organization.assign_keyword(item_id, keyword).unwrap();
        }

        let matches = |project: &Project, filter: &GroupFilter, surface| {
            filter.matching_ids(&project.items[0].children, project, surface)
        };
        let mut filter = GroupFilter {
            open: true,
            query: "qa-415".into(),
            ..Default::default()
        };
        assert!(matches(&project, &filter, FilterSurface::Outline).is_empty());
        project.group_views.outline_columns.custom = true;
        assert_eq!(
            matches(&project, &filter, FilterSurface::Outline),
            [item_id]
        );

        let board = FilterSurface::Board {
            label: false,
            status: false,
            keywords: true,
        };
        assert!(matches(&project, &filter, board).is_empty());
        filter.query = "qa,415".into();
        assert_eq!(matches(&project, &filter, board), [item_id]);
        assert!(matches(&project, &filter, FilterSurface::Outline).is_empty());
        project.group_views.outline_columns.keywords = true;
        assert_eq!(
            matches(&project, &filter, FilterSurface::Outline),
            [item_id]
        );

        filter.query = "some notes".into();
        assert!(matches(&project, &filter, board).is_empty());
        filter.text.include_text_and_notes = true;
        filter.additional = true;
        filter.compile = FilterChoice::Include;
        filter.draft = FilterChoice::Include;
        filter.section = MetadataCriterion {
            choice: FilterChoice::Include,
            value: "Chapter".into(),
        };
        assert_eq!(matches(&project, &filter, board), [item_id]);
        filter.compile = FilterChoice::Exclude;
        assert!(matches(&project, &filter, board).is_empty());
        filter.query.clear();
        assert!(filter.active());
        filter.compile = FilterChoice::Any;
        assert_eq!(matches(&project, &filter, board), [item_id]);
    }

    #[test]
    fn closing_the_group_filter_restores_original_rows() {
        let mut project = Project::new("Group filter");
        let first = Item::new("A", Kind::Text);
        let mut second = Item::new("B", Kind::Text);
        second.synopsis = Some("Alpha".into());
        let expected = [first.id, second.id];
        project.items[0].children = vec![first, second];
        let mut filter = GroupFilter {
            open: true,
            query: "alpha".into(),
            ..Default::default()
        };
        let matches = |filter: &GroupFilter| {
            filter.matching_ids(&project.items[0].children, &project, FilterSurface::Outline)
        };
        assert!(filter.active());
        assert_eq!(matches(&filter), [expected[1]]);
        filter.open = false;
        assert!(!filter.active());
        assert_eq!(matches(&filter), expected);
        filter.open = true;
        assert_eq!(matches(&filter), [expected[1]]);
    }
}
