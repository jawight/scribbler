use std::{borrow::Cow, ops::Range};

use eframe::egui::{self, Color32, Id, Label, Stroke, Ui, text::LayoutJob};
use scribbler::{
    project::{Item, Kind, Project, Snapshot},
    rich_text::RichText,
};
use uuid::Uuid;

use super::Workspace;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Granularity {
    Paragraph,
    Clause,
    Word,
}

const GRANULARITIES: [Granularity; 3] = [
    Granularity::Paragraph,
    Granularity::Clause,
    Granularity::Word,
];

impl Granularity {
    fn units(self, text: &str) -> Vec<&str> {
        match self {
            Self::Paragraph => text.split_inclusive('\n').collect(),
            Self::Clause => text
                .split_inclusive([',', ';', ':', '.', '!', '?'])
                .collect(),
            Self::Word => {
                let mut units = Vec::new();
                let mut start = 0;
                let mut previous = None;
                for (at, ch) in text.char_indices() {
                    let class = if ch.is_alphanumeric()
                        || ch == '_'
                        || unicode_normalization::char::is_combining_mark(ch)
                    {
                        0
                    } else if ch.is_whitespace() {
                        1
                    } else {
                        2
                    };
                    if previous.is_some_and(|previous| previous != class) {
                        units.push(&text[start..at]);
                        start = at;
                    }
                    previous = Some(class);
                }
                if !text.is_empty() {
                    units.push(&text[start..]);
                }
                units
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Same,
    Removed,
    Added,
}

#[derive(Default)]
struct Difference {
    text: String,
    spans: Vec<(Mark, Range<usize>)>,
    changes: Vec<Range<usize>>,
}

impl Difference {
    fn new(earlier: &str, later: &str, levels: &[Granularity]) -> Self {
        let mut diff = Self::default();
        diff.refine(earlier, later, levels);
        diff
    }

    fn push(&mut self, mark: Mark, text: &str) {
        if text.is_empty() {
            return;
        }
        let range = self.text.len()..self.text.len() + text.len();
        self.text.push_str(text);
        if mark != Mark::Same {
            if let Some(change) = self
                .changes
                .last_mut()
                .filter(|last| last.end == range.start)
            {
                change.end = range.end;
            } else {
                self.changes.push(range.clone());
            }
        }
        if let Some((_, last)) = self.spans.last_mut().filter(|(last, _)| *last == mark) {
            last.end = range.end;
        } else {
            self.spans.push((mark, range));
        }
    }

    fn refine(&mut self, earlier: &str, later: &str, levels: &[Granularity]) {
        if earlier == later {
            self.push(Mark::Same, earlier);
            return;
        }
        let Some((&level, finer)) = levels
            .split_first()
            .filter(|_| !earlier.is_empty() && !later.is_empty())
        else {
            self.push(Mark::Removed, earlier);
            self.push(Mark::Added, later);
            return;
        };
        let mut earlier_units = level.units(earlier);
        let mut later_units = level.units(later);
        let prefix = earlier_units
            .iter()
            .zip(&later_units)
            .take_while(|(a, b)| a == b)
            .count();
        if prefix > 0 {
            let bytes = earlier_units[..prefix].iter().map(|unit| unit.len()).sum();
            self.push(Mark::Same, &earlier[..bytes]);
            earlier_units.drain(..prefix);
            later_units.drain(..prefix);
        }
        let suffix = earlier_units
            .iter()
            .rev()
            .zip(later_units.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let suffix_bytes: usize = earlier_units[earlier_units.len() - suffix..]
            .iter()
            .map(|unit| unit.len())
            .sum();
        earlier_units.truncate(earlier_units.len() - suffix);
        later_units.truncate(later_units.len() - suffix);

        let mut from = (0, 0);
        for (left, right) in matches(&earlier_units, &later_units) {
            self.refine(
                &earlier_units[from.0..left].concat(),
                &later_units[from.1..right].concat(),
                finer,
            );
            self.push(Mark::Same, earlier_units[left]);
            from = (left + 1, right + 1);
        }
        self.refine(
            &earlier_units[from.0..].concat(),
            &later_units[from.1..].concat(),
            finer,
        );
        self.push(Mark::Same, &earlier[earlier.len() - suffix_bytes..]);
    }
}

fn matches(earlier: &[&str], later: &[&str]) -> Vec<(usize, usize)> {
    if earlier.is_empty() || later.is_empty() {
        return Vec::new();
    }
    let width = later.len() + 1;
    let cells = (earlier.len() + 1).saturating_mul(width);
    if cells > 1_000_000 {
        return ordered_unique_matches(earlier, later);
    }
    // Reconstruct a longest common subsequence, retaining complete matching units.
    let mut lengths = vec![0_u32; cells];
    for (left, a) in earlier.iter().enumerate().rev() {
        for (right, b) in later.iter().enumerate().rev() {
            let cell = left * width + right;
            lengths[cell] = if a == b {
                lengths[cell + width + 1] + 1
            } else {
                lengths[cell + 1].max(lengths[cell + width])
            };
        }
    }
    let mut pairs = Vec::new();
    let (mut left, mut right) = (0, 0);
    while left < earlier.len() && right < later.len() {
        let cell = left * width + right;
        if earlier[left] == later[right] {
            pairs.push((left, right));
            left += 1;
            right += 1;
        } else if lengths[cell + width] >= lengths[cell + 1] {
            left += 1;
        } else {
            right += 1;
        }
    }
    pairs
}

fn ordered_unique_matches(earlier: &[&str], later: &[&str]) -> Vec<(usize, usize)> {
    use std::collections::HashMap;
    fn positions<'a>(units: &[&'a str]) -> HashMap<&'a str, Option<usize>> {
        let mut positions = HashMap::new();
        for (index, &unit) in units.iter().enumerate() {
            positions
                .entry(unit)
                .and_modify(|value| *value = None)
                .or_insert(Some(index));
        }
        positions
    }
    // Bound memory on long documents. Use shared unique units as ordered anchors.
    let earlier_positions = positions(earlier);
    let later_positions = positions(later);
    let mut candidates = Vec::new();
    let mut tails: Vec<(usize, usize)> = Vec::new();
    for (left, unit) in earlier.iter().enumerate() {
        if earlier_positions[unit].is_none() {
            continue;
        }
        let Some(&Some(right)) = later_positions.get(unit) else {
            continue;
        };
        let length = tails.partition_point(|&(end, _)| end < right);
        let predecessor = length.checked_sub(1).map(|index| tails[index].1);
        let candidate = (right, candidates.len());
        candidates.push(((left, right), predecessor));
        if length == tails.len() {
            tails.push(candidate);
        } else {
            tails[length] = candidate;
        }
    }
    let mut pairs = Vec::new();
    let mut next = tails.last().map(|&(_, index)| index);
    while let Some(index) = next {
        let (pair, predecessor) = candidates[index];
        pairs.push(pair);
        next = predecessor;
    }
    pairs.reverse();
    pairs
}

fn comparison_text<'a>(text: &'a str, rich: Option<&RichText>) -> Cow<'a, str> {
    let mut result = Cow::Borrowed(text);
    for note in rich.into_iter().flat_map(RichText::annotations) {
        if note.kind.is_inline() || note.body.is_empty() {
            continue;
        }
        let result = result.to_mut();
        result.push_str(
            if note.kind == scribbler::rich_text::AnnotationKind::Comment {
                "\n\nComment: "
            } else {
                "\n\nFootnote: "
            },
        );
        result.push_str(&note.body);
    }
    result
}

struct Comparison {
    earlier: String,
    later: String,
    title: String,
    difference: Difference,
    selected: Option<usize>,
    reveal: bool,
}

impl Comparison {
    fn navigate(&mut self, forward: bool) {
        let count = self.difference.changes.len();
        if count > 0 {
            self.selected = Some(match (self.selected, forward) {
                (None, true) => 0,
                (Some(index), true) => (index + 1) % count,
                (Some(index), false) if index > 0 => index - 1,
                _ => count - 1,
            });
            self.reveal = true;
        }
    }

    fn preview(&mut self, ui: &mut Ui) {
        let selected = self.selected.map(|index| &self.difference.changes[index]);
        let mut job = LayoutJob::default();
        job.wrap.max_width = ui.available_width();
        let dark = ui.visuals().dark_mode;
        let added = if dark {
            Color32::LIGHT_GREEN
        } else {
            Color32::DARK_GREEN
        };
        let removed = if dark {
            Color32::LIGHT_RED
        } else {
            Color32::DARK_RED
        };
        for (mark, range) in &self.difference.spans {
            let mut format = egui::TextFormat::simple(
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            );
            match mark {
                Mark::Same => {}
                Mark::Removed => {
                    format.color = removed;
                    format.strikethrough = Stroke::new(1.0_f32, removed);
                }
                Mark::Added => {
                    format.color = added;
                    format.underline = Stroke::new(1.0_f32, added);
                }
            }
            if selected.is_some_and(|selected| selected.contains(&range.start)) {
                format.background = ui.visuals().selection.bg_fill;
                format.color = ui.visuals().selection.stroke.color;
            }
            job.append(&self.difference.text[range.clone()], 0.0, format);
        }
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let response = ui.add(Label::new(galley.clone()).selectable(true));
        if std::mem::take(&mut self.reveal)
            && let Some(selected) = selected
        {
            let start = self.difference.text[..selected.start].chars().count();
            let end = self.difference.text[..selected.end].chars().count();
            let start = galley.pos_from_cursor(egui::text::CCursor::new(start));
            let end = galley.pos_from_cursor(egui::text::CCursor::new(end));
            let rect = start.union(end).translate(response.rect.min.to_vec2());
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
    }
}

fn enabled_levels(levels: [bool; 3]) -> Vec<Granularity> {
    GRANULARITIES
        .into_iter()
        .zip(if levels.contains(&true) {
            levels
        } else {
            [true, false, false]
        })
        .filter_map(|(level, enabled)| enabled.then_some(level))
        .collect()
}

fn change_navigation(ui: &mut Ui, comparison: &mut Comparison) {
    ui.horizontal_wrapped(|ui| {
        if ui.button("Previous Change").clicked() {
            comparison.navigate(false);
        }
        if ui.button("Next Change").clicked() {
            comparison.navigate(true);
        }
    });
}

#[derive(Clone, Copy)]
pub(super) struct SnapshotDrag {
    pub project: Uuid,
    pub owner: Uuid,
    pub version: Uuid,
}

impl SnapshotDrag {
    pub(super) fn released(response: &egui::Response, project: &Project) -> Option<(Self, bool)> {
        // Taking a payload clears it even when its type differs.
        if !egui::DragAndDrop::has_payload_of_type::<Self>(&response.ctx) {
            return None;
        }
        let drag = *response.dnd_release_payload::<Self>()?;
        (drag.project == project.id)
            .then(|| (drag, response.ctx.input(|input| input.modifiers.alt)))
    }
}

pub(super) fn snapshot_title(snapshot: &Snapshot) -> &str {
    if snapshot.title.is_empty() {
        "Untitled Snapshot"
    } else {
        &snapshot.title
    }
}

#[derive(Default)]
pub(super) struct HistoricalPreview {
    comparison: Option<Comparison>,
    levels: Option<[bool; 3]>,
}

impl HistoricalPreview {
    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        live: Option<&Item>,
        levels: [bool; 3],
    ) {
        if let Some(live) = live {
            let later = comparison_text(&live.text, live.rich_text.as_ref());
            if self.levels != Some(levels)
                || self
                    .comparison
                    .as_ref()
                    .is_none_or(|comparison| comparison.later != later)
            {
                let earlier =
                    comparison_text(&snapshot.text, snapshot.rich_text.as_ref()).into_owned();
                let difference = Difference::new(&earlier, &later, &enabled_levels(levels));
                self.comparison = Some(Comparison {
                    earlier,
                    later: later.into_owned(),
                    title: String::new(),
                    difference,
                    selected: None,
                    reveal: false,
                });
                self.levels = Some(levels);
            }
            if let Some(comparison) = self
                .comparison
                .as_mut()
                .filter(|comparison| !comparison.difference.changes.is_empty())
            {
                change_navigation(ui, comparison);
                egui::ScrollArea::vertical()
                    .id_salt("historical comparison")
                    .animated(false)
                    .show(ui, |ui| comparison.preview(ui));
                return;
            }
        }
        egui::ScrollArea::vertical()
            .id_salt("historical original")
            .show(ui, |ui| {
                let job = super::rich_view::document_layout(
                    ui,
                    &snapshot.text,
                    snapshot.rich_text.as_ref(),
                    ui.available_width(),
                );
                ui.add(Label::new(job).selectable(true));
                if let Some(rich) = &snapshot.rich_text
                    && rich.annotations().iter().any(|note| !note.kind.is_inline())
                {
                    ui.collapsing("Annotations", |ui| {
                        for note in rich
                            .annotations()
                            .iter()
                            .filter(|note| !note.kind.is_inline())
                        {
                            let kind = if note.kind == scribbler::rich_text::AnnotationKind::Comment
                            {
                                "Comment"
                            } else {
                                "Footnote"
                            };
                            let anchor = snapshot.text.get(note.range.clone()).unwrap_or_default();
                            ui.push_id(note.id, |ui| {
                                ui.collapsing(format!("{kind} · {anchor}"), |ui| {
                                    ui.add(Label::new(&note.body).selectable(true));
                                });
                            });
                        }
                    });
                }
            });
    }
}

#[derive(Default)]
pub(super) struct InspectorSnapshots {
    document: Option<Uuid>,
    selected: Vec<Uuid>,
    comparison: Option<Comparison>,
    levels: Option<[bool; 3]>,
    oldest_first: bool,
    copyholder: Option<(Option<Uuid>, bool)>,
    rollback: Option<Uuid>,
    error: Option<String>,
}

impl InspectorSnapshots {
    pub(super) fn target(&mut self, document: Option<Uuid>) {
        if self.document != document {
            self.document = document;
            self.selected.clear();
            self.comparison = None;
            self.rollback = None;
            self.error = None;
        }
    }

    pub(super) fn select(&mut self, selection: Vec<Uuid>) {
        if self.selected != selection {
            self.selected = selection;
            self.comparison = None;
        }
    }

    fn can_compare(&self) -> bool {
        matches!(self.selected.len(), 1 | 2)
    }

    fn can_rollback(&self) -> bool {
        self.selected.len() == 1
    }

    fn recompute(&mut self) {
        let levels = self.levels.get_or_insert([true; 3]);
        if !levels.contains(&true) {
            levels[0] = true;
        }
        let enabled = enabled_levels(*levels);
        if let Some(comparison) = &mut self.comparison {
            comparison.difference =
                Difference::new(&comparison.earlier, &comparison.later, &enabled);
            comparison.selected = None;
            comparison.reveal = false;
        }
    }

    pub(super) fn sync_levels(&mut self, levels: Option<[bool; 3]>) {
        if self.levels.unwrap_or([true; 3]) != levels.unwrap_or([true; 3]) {
            self.levels = levels;
            if self.comparison.is_some() {
                self.recompute();
            }
        }
    }

    pub(super) fn levels(&self) -> Option<[bool; 3]> {
        self.levels.filter(|levels| *levels != [true; 3])
    }

    pub(super) fn compare(&mut self, item: &Item) {
        if !self.can_compare() {
            return;
        }
        // Preserve storage order for captures without distinct timestamps.
        let mut snapshots: Vec<_> = item
            .text_snapshots
            .iter()
            .filter(|snapshot| self.selected.contains(&snapshot.id))
            .collect();
        snapshots.sort_by_key(|snapshot| snapshot.captured_at_unix);
        let mut snapshots = snapshots.into_iter();
        let Some(earlier) = snapshots.next() else {
            self.error = Some("The selected snapshot is unavailable.".into());
            return;
        };
        let later = snapshots.next();
        if self.selected.len() == 2 && later.is_none() {
            self.error = Some("A selected snapshot is unavailable.".into());
            return;
        }
        let (later_text, later_rich, later_title) = later.map_or(
            (item.text.as_str(), item.rich_text.as_ref(), "Current text"),
            |snapshot| {
                (
                    snapshot.text.as_str(),
                    snapshot.rich_text.as_ref(),
                    snapshot.title.as_str(),
                )
            },
        );
        self.comparison = Some(Comparison {
            earlier: comparison_text(&earlier.text, earlier.rich_text.as_ref()).into_owned(),
            later: comparison_text(later_text, later_rich).into_owned(),
            title: format!("{} vs. {}", earlier.title, later_title),
            difference: Difference::default(),
            selected: None,
            reveal: false,
        });
        self.recompute();
    }

    fn rows(&mut self, ui: &mut Ui, project: Uuid, owner: Uuid, snapshots: &[&Snapshot]) {
        let mut focus_rows = crate::inspector_keyboard::Rows::default();
        let mut selection = self.selected.clone();
        selection.retain(|id| snapshots.iter().any(|snapshot| snapshot.id == *id));
        for (index, snapshot) in snapshots.iter().enumerate() {
            let row = ui
                .push_id(snapshot.id, |ui| {
                    ui.add(
                        egui::Button::selectable(
                            selection.contains(&snapshot.id),
                            snapshot_title(snapshot),
                        )
                        .sense(egui::Sense::click_and_drag()),
                    )
                })
                .inner;
            focus_rows.push(&row, selection.contains(&snapshot.id));
            if row.clicked() {
                let modifiers = ui.input(|input| input.modifiers);
                if modifiers.shift
                    && let Some(anchor) = selection.last()
                    && let Some(anchor) =
                        snapshots.iter().position(|snapshot| snapshot.id == *anchor)
                {
                    selection = snapshots[anchor.min(index)..=anchor.max(index)]
                        .iter()
                        .map(|snapshot| snapshot.id)
                        .collect();
                } else if modifiers.command || modifiers.ctrl {
                    if selection.contains(&snapshot.id) {
                        selection.retain(|id| *id != snapshot.id);
                    } else {
                        selection.push(snapshot.id);
                    }
                } else {
                    selection = vec![snapshot.id];
                }
            }
            let selected = if selection.contains(&snapshot.id) {
                Self::first_displayed(snapshots, &selection)
            } else {
                Some(snapshot.id)
            };
            if let Some(version) = selected {
                row.dnd_set_drag_payload(SnapshotDrag {
                    project,
                    owner,
                    version,
                });
            }
            row.context_menu(|ui| self.copyholder_commands(ui, Some(snapshot.id)));
        }
        focus_rows.finish(ui, crate::inspector_keyboard::Section::Snapshots, owner, "No snapshots.");
        self.select(selection);
    }

    fn first_displayed(snapshots: &[&Snapshot], selection: &[Uuid]) -> Option<Uuid> {
        snapshots
            .iter()
            .find(|snapshot| selection.contains(&snapshot.id))
            .map(|snapshot| snapshot.id)
    }

    fn copyholder_commands(&mut self, ui: &mut Ui, resolved: Option<Uuid>) {
        for (compare, label) in [
            (false, "View on Copyholder"),
            (true, "View Changes on Copyholder"),
        ] {
            if ui
                .add_enabled(resolved.is_some(), egui::Button::new(label))
                .clicked()
            {
                self.copyholder = Some((resolved, compare));
                ui.close();
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui, project: Uuid, item: &mut Item) -> bool {
        if !matches!(item.kind, Kind::Text | Kind::Folder) {
            ui.label("Select a text document to take a snapshot.");
            return false;
        }
        let captured = ui
            .add_enabled(
                item.kind == Kind::Text || !item.text.is_empty(),
                egui::Button::new("Take Snapshot"),
            )
            .clicked();
        if captured {
            item.text_snapshots.push(item.snapshot(&item.title));
        }
        if item.text_snapshots.len() > 1 {
            egui::ComboBox::from_id_salt("snapshot order")
                .selected_text(if self.oldest_first {
                    "Oldest First"
                } else {
                    "Newest First"
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.oldest_first, false, "Newest First");
                    ui.selectable_value(&mut self.oldest_first, true, "Oldest First");
                });
        }
        let mut snapshots: Vec<_> = item.text_snapshots.iter().collect();
        snapshots.sort_by_key(|snapshot| snapshot.captured_at_unix);
        if !self.oldest_first {
            snapshots.reverse();
        }
        egui::ScrollArea::vertical()
            .id_salt("snapshot history")
            .max_height((ui.available_height() * 0.30).max(64.0))
            .show(ui, |ui| self.rows(ui, project, item.id, &snapshots));
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.can_compare(), egui::Button::new("Compare"))
                .clicked()
            {
                self.compare(item);
            }
            ui.menu_button("Copyholder", |ui| {
                self.copyholder_commands(ui, Self::first_displayed(&snapshots, &self.selected));
            });
            self.original_button(ui);
            if ui
                .add_enabled(self.can_rollback(), egui::Button::new("Roll Back…"))
                .clicked()
            {
                self.rollback = self.selected.first().copied();
            }
        });
        if !self.comparison_preview(ui)
            && let Some(snapshot) = self.selected.last().and_then(|id| {
                item.text_snapshots
                    .iter()
                    .find(|snapshot| snapshot.id == *id)
            })
        {
            original_preview(ui, snapshot);
        }
        captured
    }

    pub(super) fn original_button(&mut self, ui: &mut Ui) {
        if self.comparison.is_some() && ui.button("Original").clicked() {
            self.comparison = None;
        }
    }

    pub(super) fn take_error(&mut self) -> Option<String> {
        self.error.take()
    }

    pub(super) fn comparison_preview(&mut self, ui: &mut Ui) -> bool {
        if self.comparison.is_some() {
            let changed = ui
                .horizontal_wrapped(|ui| {
                    let levels = self.levels.get_or_insert([true; 3]);
                    let mut changed = false;
                    for (enabled, label) in levels.iter_mut().zip(["Paragraph", "Clause", "Word"]) {
                        changed |= ui.checkbox(enabled, label).changed();
                    }
                    changed
                })
                .inner;
            if changed {
                self.recompute();
            }
        }
        if let Some(comparison) = &mut self.comparison {
            ui.label(&comparison.title);
            if comparison.difference.changes.is_empty() {
                ui.label("No textual changes.");
            } else {
                change_navigation(ui, comparison);
            }
            egui::ScrollArea::vertical()
                .id_salt("snapshot comparison")
                .animated(false)
                .show(ui, |ui| comparison.preview(ui));
            return true;
        }
        false
    }
}

pub(super) fn original_preview(ui: &mut Ui, snapshot: &Snapshot) {
    let job = super::rich_view::document_layout(
        ui,
        &snapshot.text,
        snapshot.rich_text.as_ref(),
        ui.available_width(),
    );
    egui::ScrollArea::vertical()
        .id_salt("snapshot original")
        .show(ui, |ui| ui.add(Label::new(job)));
}

#[derive(Clone, Copy)]
pub(super) enum Rollback {
    Backup,
    Restore,
    Cancel,
}

pub(super) fn rollback_prompt(ctx: &egui::Context) -> Option<Rollback> {
    let modal = egui::Modal::new(Id::new("snapshot rollback")).show(ctx, |ui| {
        ui.heading("Roll Back");
        ui.label("Make a snapshot of the current text before restoring the selected snapshot?");
        ui.horizontal(|ui| {
            if ui.button("Yes").clicked() {
                Some(Rollback::Backup)
            } else if ui.button("No").clicked() {
                Some(Rollback::Restore)
            } else if ui.button("Cancel").clicked() {
                Some(Rollback::Cancel)
            } else {
                None
            }
        })
        .inner
    });
    modal
        .inner
        .or_else(|| modal.should_close().then_some(Rollback::Cancel))
}

impl Workspace {
    pub(super) fn inspector_snapshots(&mut self, ui: &mut Ui, id: Uuid) {
        let project = self.project.id;
        self.snapshot_inspector
            .sync_levels(self.project.snapshot_comparison_levels);
        let changed = self
            .project
            .get_mut(id)
            .is_some_and(|item| self.snapshot_inspector.draw(ui, project, item));
        let levels = self.snapshot_inspector.levels();
        if changed || self.project.snapshot_comparison_levels != levels {
            self.project.snapshot_comparison_levels = levels;
            self.edited();
        }
        if let Some((version, compare)) = self.snapshot_inspector.copyholder.take() {
            let secondary = self.inspector_pane.unwrap_or(self.active_secondary);
            self.open_inspector_copyholder_snapshot(id, version, compare, secondary);
        }
    }

    pub(super) fn snapshot_prompts(&mut self, ctx: &egui::Context) {
        if let (Some(document), Some(snapshot)) = (
            self.snapshot_inspector.document,
            self.snapshot_inspector.rollback,
        ) && let Some(decision) = rollback_prompt(ctx)
        {
            self.snapshot_inspector.rollback = None;
            self.rollback_snapshot(ctx, document, snapshot, decision);
        }
        if let Some(error) = &self.snapshot_inspector.error {
            let modal = egui::Modal::new(Id::new("snapshot error")).show(ctx, |ui| {
                ui.heading("Snapshot Unavailable");
                ui.label(error);
                ui.button("OK").clicked()
            });
            if modal.inner || modal.should_close() {
                self.snapshot_inspector.error = None;
            }
        }
    }

    pub(super) fn rollback_snapshot(
        &mut self,
        ctx: &egui::Context,
        document: Uuid,
        snapshot: Uuid,
        decision: Rollback,
    ) {
        if matches!(decision, Rollback::Cancel) {
            return;
        }
        let Some(item) = self
            .project
            .get_mut(document)
            .filter(|item| matches!(item.kind, Kind::Text | Kind::Folder))
        else {
            return;
        };
        let Some(saved) = item
            .text_snapshots
            .iter()
            .find(|saved| saved.id == snapshot)
            .cloned()
        else {
            self.snapshot_inspector.error = Some("The selected snapshot is unavailable.".into());
            return;
        };
        if matches!(decision, Rollback::Backup) {
            item.text_snapshots.push(item.snapshot("Before Roll Back"));
        }
        item.text = saved.text;
        item.rich_text = saved.rich_text;
        item.script = saved.script;
        item.mark_body_modified();
        self.snapshot_inspector.comparison = None;

        self.shared_text_history.clear_document(document);
        self.find.regex_undo.clear_document(document);
        self.rich_editor.clear_document_history(document);
        let bodies =
            [false, true].map(|secondary| super::scrivenings::body_id(document, secondary));
        for body in bodies
            .into_iter()
            .chain(self.reference_panels.editor_body_ids(document))
            .chain(self.copyholders.editor_body_ids(document))
        {
            if let Some(mut state) = egui::TextEdit::load_state(ctx, body) {
                state.clear_undoer();
                state.cursor.set_char_range(None);
                state.store(ctx, body);
            }
        }
        self.edited();
    }
}

#[cfg(test)]
mod tests;
