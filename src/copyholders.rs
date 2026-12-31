use crate::ui_language::tr;
use eframe::egui::{self, Id, Panel, ViewportId};
use scribbler::{
    preferences::{
        CopyholderPlacement as Placement, CopyholderSession, OpenCopyholder,
        OpenExternalCopyholder, OpenSnapshotCopyholder,
    },
    project::{Project, Snapshot},
};
use uuid::Uuid;
#[cfg(test)]
use scribbler::project::Kind;

pub(crate) mod external;
#[cfg(test)]
mod external_tests;
mod item_picker;
#[cfg(test)]
mod selection_open_tests;
#[cfg(test)]
mod snapshot_tests;
use external::ExternalPreview;
use item_picker::picker_item;
pub(super) use external::{BookmarkDrag, bookmark_url};

use super::{
    Workspace, beep,
    media_view::MediaViewer,
    pane_view::{History, Location},
    project_windows::{NativePointer, NativeRelease, NativeReleaseWatch},
    reference_panels,
    snapshot_comparison::{HistoricalPreview, SnapshotDrag, snapshot_title},
};

pub(super) struct SelectionOpen {
    project: Uuid,
    secondary: bool,
    selection: Vec<Uuid>,
    retain_copyholder_focus: bool,
    manuscript_focus: Option<Id>,
}

pub(super) fn selection_target(project: &Project, selection: &[Uuid]) -> Option<Uuid> {
    if selection
        .iter()
        .any(|&id| project.get(id).is_some_and(|item| item.kind.is_root()))
    {
        return None;
    }
    selection
        .iter()
        .copied()
        .find(|&id| {
            project.get(id).is_some() || crate::collection_editor::is_collection(project, id)
        })
        .filter(|&id| picker_item(project, id).is_some())
}

pub(super) fn selection_context_menu(ui: &mut egui::Ui, enabled: bool) -> bool {
    ui.menu_button("Open", |ui| selection_open_button(ui, enabled))
        .inner
        .unwrap_or_default()
}

fn selection_open_button(ui: &mut egui::Ui, enabled: bool) -> bool {
    if ui
        .add_enabled(enabled, egui::Button::new("in Copyholder"))
        .clicked()
    {
        ui.close();
        true
    } else {
        false
    }
}

impl Workspace {
    fn copyholder_sidebar_selection(&self) -> Vec<Uuid> {
        if let Some((_, selected)) = self.sidebar_duplicate_selection() {
            return selected;
        }
        if self.sidebar_navigation_is_collection() {
            return Vec::new();
        }
        if let Some(revealed) = self.binder_reveal_selection {
            return vec![revealed];
        }
        let selected = if self.detached_binder_anchor.is_some()
            || !self.detached_binder_selection.is_empty()
        {
            &self.detached_binder_selection
        } else if self.binder_selection.is_empty() && self.binder_anchor.is_some() {
            return self.selected.into_iter().collect();
        } else {
            &self.binder_selection
        };
        self.sidebar_navigation_order()
            .into_iter()
            .filter(|id| selected.contains(id))
            .collect()
    }

    fn copyholder_menu_source(&self, ctx: &egui::Context) -> SelectionOpen {
        let copyholder = self.copyholders.menu_navigation_focus(ctx);
        let secondary = copyholder.unwrap_or(self.active_secondary) && self.secondary.is_some();
        let in_editor =
            copyholder == Some(secondary) || self.opml_focused_editor == Some(secondary);
        let selection = if in_editor {
            self.group_navigation_selection(secondary)
                .or_else(|| {
                    self.scrivenings_sessions[usize::from(secondary)]
                        .current
                        .map(|id| vec![id])
                })
                .unwrap_or_else(|| {
                    self.pane_location(secondary)
                        .map_or_else(Vec::new, |location| vec![location.primary])
                })
        } else {
            self.copyholder_sidebar_selection()
        };
        SelectionOpen {
            project: self.project.id,
            secondary,
            selection,
            retain_copyholder_focus: copyholder == Some(secondary),
            manuscript_focus: if in_editor && copyholder.is_none() {
                self.navigation_focus.editor_focus_for_menu()
            } else {
                None
            },
        }
    }

    pub(super) fn open_selection_copyholder_menu(&mut self, ui: &mut egui::Ui) {
        let request = self.copyholder_menu_source(ui.ctx());
        let enabled = selection_target(&self.project, &request.selection).is_some();
        if selection_open_button(ui, enabled) {
            self.pending_copyholder_open = Some(request);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn queue_binder_copyholder(&mut self, clicked: Uuid) {
        let mut selection = self.copyholder_sidebar_selection();
        if !selection.contains(&clicked) {
            selection = vec![clicked];
        }
        self.queue_copyholder_context(
            self.active_secondary && self.secondary.is_some(),
            Some(selection),
        );
    }

    pub(super) fn queue_copyholder_context(&mut self, secondary: bool, selection: Option<Vec<Uuid>>) {
        if let Some(selection) = selection {
            self.pending_copyholder_open = Some(SelectionOpen {
                project: self.project.id,
                secondary,
                selection,
                retain_copyholder_focus: false,
                manuscript_focus: None,
            });
        }
    }

    pub(super) fn finish_selection_copyholder(&mut self, ctx: &egui::Context) {
        self.finish_selection_copyholder_with_feedback(ctx, beep);
    }

    fn finish_selection_copyholder_with_feedback(
        &mut self,
        ctx: &egui::Context,
        feedback: impl FnOnce(),
    ) {
        let Some(request) = self.pending_copyholder_open.take() else {
            return;
        };
        let split = self.secondary.is_some();
        if request.project != self.project.id || (request.secondary && !split) {
            return;
        }
        let Some(item) = selection_target(&self.project, &request.selection) else {
            feedback();
            return;
        };
        // Replacement changes the body widget ID, so deliver focus after the new widget renders.
        let retain_copyholder_focus = request.retain_copyholder_focus
            || self.copyholders.navigation_focus(ctx) == Some(request.secondary);
        self.copyholders
            .load(request.secondary, item, split, self.stacked);
        if retain_copyholder_focus {
            if let Some(dock) = &mut self.copyholders.panes[usize::from(request.secondary)] {
                dock.focus_after_navigation = true;
            }
        } else if let Some(focus) = request.manuscript_focus {
            ctx.memory_mut(|memory| memory.request_focus(focus));
        }
        ctx.request_repaint();
    }
}

#[derive(Default)]
pub(super) struct Copyholders {
    panes: [Option<Copyholder>; 2],
    editor_snapshots: [Option<(HistoricalSnapshot, HistoricalPreview)>; 2],
    preferred: [Option<Placement>; 2],
    closed: [Option<OpenCopyholder>; 2],
    closed_navigation: [CopyholderNavigation; 2],
    drag: Option<ReferenceDrag>,
    hit: Option<DragHit>,
    bookmark_missing: bool,
}

struct Copyholder {
    target: Target,
    external: ExternalPreview,
    historical: HistoricalPreview,
    instance: Uuid,
    placement: Placement,
    divider: Option<(Placement, u32)>,
    media: MediaViewer,
    navigation: CopyholderNavigation,
    focus_after_navigation: bool,
}

#[derive(Default)]
struct CopyholderNavigation {
    history: History,
    recent: Vec<Uuid>,
}

#[derive(PartialEq, Eq)]
enum Target {
    Binder(Uuid),
    External(String),
    Snapshot(Box<HistoricalSnapshot>),
}

impl Copyholder {
    fn new(
        target: Target,
        placement: Placement,
        divider: Option<u32>,
        navigation: CopyholderNavigation,
    ) -> Self {
        let mut dock = Self {
            target,
            external: ExternalPreview::default(),
            historical: HistoricalPreview::default(),
            instance: Uuid::new_v4(),
            placement,
            divider: divider.map(|points| (placement, points)),
            media: MediaViewer::default(),
            navigation,
            focus_after_navigation: false,
        };
        dock.remember_current();
        dock
    }

    fn remember_current(&mut self) {
        if let Some(item) = self.item() {
            let recent = &mut self.navigation.recent;
            recent.retain(|&prior| prior != item);
            recent.insert(0, item);
        }
    }

    fn item(&self) -> Option<Uuid> {
        match self.target {
            Target::Binder(item) => Some(item),
            Target::External(_) | Target::Snapshot(_) => None,
        }
    }

    fn divider_points(&self, placement: Placement) -> Option<u32> {
        self.divider
            .filter(|(side, _)| *side == placement)
            .map(|(_, points)| points)
    }

    fn snapshot(&self, placement: Placement) -> Option<OpenCopyholder> {
        Some(OpenCopyholder {
            item: self.item()?,
            placement,
            divider_points: self.divider_points(placement),
        })
    }

    fn location(&self) -> Option<Location> {
        self.item().map(|primary| Location {
            ordinary_selection: false,
            content: None,
            primary,
            selection: Vec::new(),
        })
    }

    fn replace(&mut self, target: Target) {
        if self.target != target {
            let current = self.location();
            self.navigation.history.record(current);
        }
        self.show(target);
    }

    fn show(&mut self, target: Target) {
        if self.target != target || matches!(target, Target::External(_)) {
            self.target = target;
            self.external = ExternalPreview::default();
            self.historical = HistoricalPreview::default();
            self.media.clear();
        }
        self.remember_current();
    }

    fn navigate_to(&mut self, project: &Project, item: Uuid) -> Option<Id> {
        picker_item(project, item)?;
        self.replace(Target::Binder(item));
        self.focus_after_navigation = true;
        Some(Id::new(("copyholder", self.instance)).with("navigation"))
    }

    fn step_history(&mut self, project: &Project, forward: bool) -> Option<Id> {
        let current = self.location();
        let location = self.navigation.history.step(current, forward, |item| {
            picker_item(project, item).is_some()
        })?;
        self.show(Target::Binder(location.primary));
        Some(Id::new(("copyholder", self.instance)).with("navigation"))
    }

    fn place(&mut self, placement: Placement) {
        if self.placement != placement {
            self.placement = placement;
            self.divider = None;
        }
    }
}

#[derive(PartialEq, Eq)]
struct HistoricalSnapshot {
    owner: Uuid,
    saved: Snapshot,
    compare: bool,
}

impl HistoricalSnapshot {
    fn resolve(project: &Project, owner: Uuid, version: Uuid, compare: bool) -> Option<Self> {
        let saved = project
            .get(owner)?
            .text_snapshots
            .iter()
            .find(|saved| saved.id == version)?;
        Some(Self {
            owner,
            saved: saved.clone(),
            compare,
        })
    }

    fn restore(project: &Project, open: &OpenSnapshotCopyholder) -> Option<Self> {
        let owner = open.owner;
        let compare = open.compare;
        let mut saved = if let Some(cached) = &open.cached {
            cached.clone()
        } else if let Some(resolved) = Self::resolve(project, owner, open.version, compare) {
            resolved.saved
        } else {
            project.get(owner)?;
            let mut empty = Snapshot::new(&open.title, String::new());
            empty.id = open.version;
            empty
        };
        saved.title.clone_from(&open.title);
        Some(Self {
            owner,
            saved,
            compare,
        })
    }

    fn draw(&self, ui: &mut egui::Ui, project: &Project, preview: &mut HistoricalPreview) {
        let live = self.compare.then(|| project.get(self.owner)).flatten();
        preview.draw(
            ui,
            &self.saved,
            live,
            project.snapshot_comparison_levels.unwrap_or([true; 3]),
        );
    }
}

struct ReferenceDrag {
    owner: ViewportId,
    source: ViewportId,
    item: Uuid,
    release: NativeReleaseWatch,
}

struct DragHit {
    item: Uuid,
    position: egui::Pos2,
    released: bool,
}

impl Copyholders {
    pub(super) fn editor_body_ids(&self, id: Uuid) -> impl Iterator<Item = Id> + '_ {
        self.panes
            .iter()
            .flatten()
            .filter(move |dock| dock.item() == Some(id))
            .map(move |dock| Id::new(("copyholder", dock.instance)).with(id))
    }

    pub(super) fn navigation_item(&self, second: bool) -> Option<Uuid> {
        self.panes[usize::from(second)].as_ref()?.item()
    }

    pub(super) fn navigation_focus(&self, ctx: &egui::Context) -> Option<bool> {
        let focused = ctx.memory(|memory| memory.focused())?;
        [false, true].into_iter().find(|&second| {
            self.panes[usize::from(second)].as_ref().is_some_and(|dock| {
                let id = Id::new(("copyholder", dock.instance));
                focused == id.with("navigation")
                    || dock.item().is_some_and(|item| focused == id.with(item))
            })
        })
    }

    fn navigation_focus_key(ctx: &egui::Context) -> Id {
        Id::new(("copyholder navigation focus", ctx.viewport_id()))
    }

    pub(super) fn remember_navigation_focus(&self, ctx: &egui::Context, focused: Option<bool>) {
        let key = Self::navigation_focus_key(ctx);
        if let Some(second) = focused {
            ctx.data_mut(|data| data.insert_temp(key, second));
        } else if !egui::Popup::is_any_open(ctx)
            && !ctx.input(|input| input.pointer.any_down() || input.pointer.any_released())
        {
            ctx.data_mut(|data| data.remove::<bool>(key));
        }
    }

    pub(super) fn menu_navigation_focus(&self, ctx: &egui::Context) -> Option<bool> {
        self.navigation_focus(ctx)
            .or_else(|| ctx.data(|data| data.get_temp::<bool>(Self::navigation_focus_key(ctx))))
            .filter(|second| self.panes[usize::from(*second)].is_some())
    }

    pub(super) fn history_clear_menu(&mut self, ui: &mut egui::Ui, second: bool) {
        if let Some(dock) = &mut self.panes[usize::from(second)] {
            dock.navigation.history.clear_menu(ui);
        }
    }

    pub(super) fn step_history(
        &mut self,
        project: &Project,
        second: bool,
        forward: bool,
    ) -> Option<Id> {
        self.panes[usize::from(second)]
            .as_mut()?
            .step_history(project, forward)
    }

    pub(super) fn has_history(&self, secondary: bool, forward: bool) -> bool {
        self.panes[usize::from(secondary)]
            .as_ref()
            .is_some_and(|dock| !dock.navigation.history.trail(forward).is_empty())
    }

    pub(super) fn navigate_to(&mut self, project: &Project, second: bool, item: Uuid) -> Option<Id> {
        self.panes[usize::from(second)]
            .as_mut()?
            .navigate_to(project, item)
    }

    pub(super) fn start_drag(&mut self, owner: ViewportId, source: &egui::Context, item: Uuid) {
        self.drag = NativeReleaseWatch::start(source, owner).map(|release| ReferenceDrag {
            owner,
            source: source.viewport_id(),
            item,
            release,
        });
        if self.drag.is_some() {
            source.request_repaint_of(owner);
        }
    }

    pub(super) fn prepare_frame(
        &mut self,
        ctx: &egui::Context,
        project: &Project,
        panels: &reference_panels::ReferencePanels,
        enabled: bool,
    ) {
        #[cfg(target_os = "macos")]
        external::macos::begin(ctx);
        self.hit = None;
        for index in 0..self.panes.len() {
            if self.remove_unavailable(project, index) {
                ctx.request_repaint();
            }
        }
        let Some(drag) = self.drag.take() else { return };
        if !enabled
            || drag.owner != ctx.viewport_id()
            || !panels.contains(drag.source, drag.item)
            || !reference_panels::eligible(project, drag.item)
        {
            return;
        }
        match drag.release.take_release() {
            #[cfg(target_os = "macos")]
            Some(NativeRelease::At(release)) => {
                self.hit = release.position_in_owner(ctx).map(|position| DragHit {
                    item: drag.item,
                    position,
                    released: true,
                });
            }
            Some(NativeRelease::Canceled) => {}
            None => {
                if let Some(pointer) = NativePointer::read().filter(|pointer| pointer.down) {
                    if pointer.option {
                        self.hit = pointer.position_in_owner(ctx).map(|position| DragHit {
                            item: drag.item,
                            position,
                            released: false,
                        });
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(16));
                }
                self.drag = Some(drag);
            }
        }
    }

    pub(super) fn editor_header(
        &mut self,
        ui: &egui::Ui,
        header: egui::Rect,
        secondary: bool,
        split: bool,
        stacked: bool,
    ) {
        let Some(hit) = self
            .hit
            .as_ref()
            .filter(|hit| ui.is_enabled() && header.contains(hit.position))
        else {
            return;
        };
        if hit.released {
            self.load(secondary, hit.item, split, stacked);
            self.hit = None;
            ui.ctx().request_repaint();
        } else {
            ui.painter().rect_stroke(
                header,
                3.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
    }

    pub(super) fn load(&mut self, secondary: bool, item: Uuid, split: bool, stacked: bool) {
        self.load_target(secondary, Target::Binder(item), split, stacked);
    }

    fn load_target(&mut self, secondary: bool, target: Target, split: bool, stacked: bool) {
        let index = usize::from(secondary);
        let previous = self.closed[index].take();
        if let Some(dock) = &mut self.panes[index] {
            dock.replace(target);
        } else {
            let placement =
                self.preferred[index].unwrap_or_else(|| Placement::default_for(split, stacked));
            let mut navigation = std::mem::take(&mut self.closed_navigation[index]);
            if let Some(previous) = previous.filter(|open| Target::Binder(open.item) != target) {
                navigation.history.record(Some(Location {
                    primary: previous.item,
                    selection: Vec::new(),
                    ordinary_selection: false,
                    content: None,
                }));
            }
            self.panes[index] = Some(Copyholder::new(target, placement, None, navigation));
        }
    }

    pub(super) fn discard_secondary(&mut self) {
        self.detach(1);
        self.editor_snapshots[1] = None;
    }

    fn detach(&mut self, index: usize) -> Option<Copyholder> {
        let mut dock = self.panes[index].take()?;
        self.closed_navigation[index] = std::mem::take(&mut dock.navigation);
        Some(dock)
    }

    fn remove_unavailable(&mut self, project: &Project, index: usize) -> bool {
        if self.panes[index]
            .as_ref()
            .and_then(Copyholder::item)
            .is_some_and(|item| picker_item(project, item).is_none())
        {
            self.detach(index);
            true
        } else {
            false
        }
    }

    fn close(&mut self, index: usize) {
        if let Some(dock) = self.detach(index) {
            let placement = dock.divider.map_or(dock.placement, |(side, _)| side);
            self.closed[index] = dock.snapshot(placement);
        }
    }

    fn reopen(&mut self, project: &Project, index: usize) -> bool {
        let Some(open) =
            self.closed[index].filter(|open| picker_item(project, open.item).is_some())
        else {
            return false;
        };
        self.closed[index] = None;
        let mut dock = Copyholder::new(
            Target::Binder(open.item),
            open.placement,
            open.divider_points,
            std::mem::take(&mut self.closed_navigation[index]),
        );
        dock.placement = self.preferred[index].unwrap_or(dock.placement);
        self.panes[index] = Some(dock);
        true
    }

    fn command_target(&self, active_secondary: bool) -> Option<usize> {
        let active = usize::from(active_secondary);
        [active, 1 - active]
            .into_iter()
            .find(|&index| self.panes[index].is_some())
    }

    pub(super) fn session(
        &self,
        project: &Project,
        secondary_editor: Option<Uuid>,
        stacked: bool,
    ) -> CopyholderSession {
        let placement = |dock: &Copyholder| {
            dock.placement
                .for_layout(secondary_editor.is_some(), stacked)
        };
        let open = self.panes.each_ref().map(|pane| {
            let dock = pane.as_ref()?;
            dock.snapshot(placement(dock))
                .filter(|open| picker_item(project, open.item).is_some())
        });
        let external = self.panes.each_ref().map(|pane| {
            let dock = pane.as_ref()?;
            let Target::External(url) = &dock.target else {
                return None;
            };
            let placement = placement(dock);
            Some(OpenExternalCopyholder {
                url: url.clone(),
                placement,
                divider_points: dock.divider_points(placement),
            })
        });
        let snapshots = self.panes.each_ref().map(|pane| {
            let dock = pane.as_ref()?;
            let Target::Snapshot(snapshot) = &dock.target else {
                return None;
            };
            let placement = placement(dock);
            Some(OpenSnapshotCopyholder {
                owner: snapshot.owner,
                version: snapshot.saved.id,
                title: snapshot.saved.title.clone(),
                compare: snapshot.compare,
                placement,
                divider_points: dock.divider_points(placement),
                cached: Some(snapshot.saved.clone()),
            })
        });
        let secondary_editor = secondary_editor.filter(|_| {
            open.iter().any(Option::is_some)
                || external.iter().any(Option::is_some)
                || snapshots.iter().any(Option::is_some)
        });
        CopyholderSession {
            open,
            external,
            snapshots,
            preferred: self.preferred,
            secondary_editor,
            stacked: secondary_editor.is_some() && stacked,
        }
    }

    pub(super) fn restore(&mut self, project: &Project, session: CopyholderSession) {
        self.preferred = session.preferred;
        self.closed = Default::default();
        self.closed_navigation = Default::default();
        self.panes = std::array::from_fn(|index| {
            if let Some(open) = session.open[index] {
                if picker_item(project, open.item).is_none() {
                    return None;
                }
                let mut dock = Copyholder::new(
                    Target::Binder(open.item),
                    open.placement,
                    open.divider_points,
                    Default::default(),
                );
                dock.placement = self.preferred[index].unwrap_or(dock.placement);
                Some(dock)
            } else if let Some(open) = &session.external[index] {
                Some(Copyholder::new(
                    Target::External(open.url.clone()),
                    open.placement,
                    open.divider_points,
                    Default::default(),
                ))
            } else {
                let open = session.snapshots[index].as_ref()?;
                let snapshot = HistoricalSnapshot::restore(project, open)?;
                Some(Copyholder::new(
                    Target::Snapshot(Box::new(snapshot)),
                    open.placement,
                    open.divider_points,
                    Default::default(),
                ))
            }
        });
    }

    pub(super) fn showing_editor_snapshot(&self, secondary: bool) -> bool {
        self.editor_snapshots[usize::from(secondary)].is_some()
    }

    pub(super) fn clear_editor_snapshot(&mut self, secondary: bool) {
        self.editor_snapshots[usize::from(secondary)] = None;
    }

    pub(super) fn is_open(&self, second: bool) -> bool {
        self.panes[usize::from(second)].is_some()
    }

    pub(super) fn displays(&self, item: Uuid) -> bool {
        self.panes
            .iter()
            .flatten()
            .any(|dock| dock.item() == Some(item))
    }

    pub(super) fn playback_seconds(&self, secondary: bool) -> Option<f64> {
        self.panes[usize::from(secondary)]
            .as_ref()?
            .media
            .playback_seconds(false)
    }

    pub(super) fn invalidate_media(&mut self, id: Uuid) {
        for dock in self.panes.iter_mut().flatten() {
            dock.media.reset_item(id);
        }
    }
}

pub(super) fn bookmark_commands(split: bool) -> &'static [(bool, &'static str)] {
    if split {
        &[
            (false, "View on Current Editor’s Copyholder"),
            (true, "View on Other Editor’s Copyholder"),
        ]
    } else {
        &[(false, "View on Copyholder")]
    }
}

impl Workspace {
    pub(super) fn snapshot_document_menu(&mut self, ui: &mut egui::Ui, secondary: bool) {
        let index = usize::from(secondary);
        let document = self.copyholders.editor_snapshots[index]
            .as_ref()
            .map(|(snapshot, _)| snapshot.owner)
            .or_else(|| {
                self.pane_location(secondary)
                    .map(|location| location.primary)
            });
        let Some(item) = document.and_then(|owner| self.project.get(owner)) else {
            return;
        };
        let owner = item.id;
        let mut choice = None;
        for (copyholder, label) in [
            (true, "View Snapshot on Copyholder"),
            (false, "View Snapshot in Other Editor"),
        ] {
            ui.menu_button(label, |ui| {
                if item.text_snapshots.is_empty() {
                    ui.add_enabled(false, egui::Button::new(tr("No Snapshots")));
                }
                for saved in item.text_snapshots.iter().rev() {
                    if ui
                        .button(format!("{} · {}", item.title, snapshot_title(saved)))
                        .clicked()
                    {
                        choice =
                            Some((saved.id, copyholder, ui.input(|input| input.modifiers.alt)));
                        ui.close();
                    }
                }
            });
        }
        if let Some((version, copyholder, compare)) = choice {
            if copyholder {
                self.open_inspector_copyholder_snapshot(owner, Some(version), compare, secondary);
            } else {
                self.open_main_snapshot(owner, version, compare, !secondary);
            }
        }
    }

    pub(super) fn open_inspector_copyholder_snapshot(
        &mut self,
        owner: Uuid,
        version: Option<Uuid>,
        compare: bool,
        secondary: bool,
    ) {
        let Some(snapshot) = version.and_then(|version| {
            HistoricalSnapshot::resolve(&self.project, owner, version, compare)
        }) else {
            beep();
            return;
        };
        self.copyholders.load_target(
            secondary,
            Target::Snapshot(Box::new(snapshot)),
            self.secondary.is_some(),
            self.stacked,
        );
    }

    pub(super) fn open_main_snapshot(
        &mut self,
        owner: Uuid,
        version: Uuid,
        compare: bool,
        secondary: bool,
    ) {
        let Some(snapshot) = HistoricalSnapshot::resolve(&self.project, owner, version, compare)
        else {
            beep();
            return;
        };
        if secondary && self.secondary.is_none() {
            self.open_in_pane(Some(owner), true);
        }
        self.copyholders.editor_snapshots[usize::from(secondary)] =
            Some((snapshot, HistoricalPreview::default()));
    }

    pub(super) fn draw_main_snapshot(&mut self, ui: &mut egui::Ui, secondary: bool) -> bool {
        let index = usize::from(secondary);
        let Some((snapshot, preview)) = &mut self.copyholders.editor_snapshots[index] else {
            return false;
        };
        let close = ui
            .horizontal(|ui| {
                ui.label("📸").on_hover_text(tr("Snapshot"));
                ui.label(snapshot_title(&snapshot.saved));
                ui.button(tr("Close Snapshot")).clicked()
            })
            .inner;
        if close {
            self.copyholders.clear_editor_snapshot(secondary);
            return false;
        }
        snapshot.draw(ui, &self.project, preview);
        true
    }

    pub(super) fn open_copyholder_bookmark(&mut self, rows: &[Uuid], secondary: bool) {
        let [bookmark] = rows else {
            beep();
            return;
        };
        let Some(url) = self
            .project
            .organization_state
            .as_ref()
            .and_then(|organization| organization.bookmark_target(*bookmark).ok())
            .and_then(|target| match target {
                scribbler::organization::ReferenceTarget::External(address) => bookmark_url(address),
                _ => None,
            })
        else {
            self.copyholders.bookmark_missing = true;
            return;
        };
        self.copyholders.load_target(
            secondary,
            Target::External(url.into()),
            self.secondary.is_some(),
            self.stacked,
        );
    }

    pub(super) fn copyholder_bookmark_alert(&mut self, ctx: &egui::Context) {
        if self.copyholders.bookmark_missing {
            let response =
                egui::Modal::new(Id::new("copyholder bookmark missing")).show(ctx, |ui| {
                    ui.heading("Bookmark not found.");
                    ui.label("The linked file could not be found.");
                    ui.button("OK").clicked()
                });
            self.copyholders.bookmark_missing = !response.inner && !response.should_close();
        }
    }

    pub(super) fn copyholder_menu(&mut self, ui: &mut egui::Ui) {
        let target = self.copyholders.command_target(self.active_secondary);
        let split = self.secondary.is_some();
        ui.add_enabled_ui(target.is_some(), |ui| {
            ui.menu_button("Copyholder Position", |ui| {
                if let Some(index) = target
                    && let Some(dock) = &mut self.copyholders.panes[index]
                    && placement_menu(ui, dock, split, self.stacked)
                {
                    self.copyholders.preferred[index] = Some(dock.placement);
                }
            });
            if ui.button("Close Copyholder").clicked()
                && let Some(index) = target
            {
                self.copyholders.close(index);
                ui.close();
            }
        });

        for index in 0..if split { 2 } else { 1 } {
            let Some(open) = self.copyholders.closed[index] else {
                continue;
            };
            let Some(item) = picker_item(&self.project, open.item) else {
                continue;
            };
            let location = if split {
                match (index, self.stacked) {
                    (0, true) => "Top Editor",
                    (1, true) => "Bottom Editor",
                    (0, false) => "Left Editor",
                    _ => "Right Editor",
                }
            } else {
                "Editor"
            };
            let label = format!("Reopen {} in {location} Copyholder", item.title);
            if ui.button(label).clicked() {
                if !self.copyholders.reopen(&self.project, index) {
                    beep();
                }
                ui.close();
            }
        }
    }

    pub(super) fn draw_copyholder(&mut self, ui: &mut egui::Ui, secondary: bool) {
        let index = usize::from(secondary);
        self.copyholders.remove_unavailable(&self.project, index);
        let Some(mut dock) = self.copyholders.panes[index].take() else {
            return;
        };
        let host = self
            .pane_location(secondary)
            .filter(|location| {
                location.selection.is_empty() && self.flat_selection(secondary).is_none()
            })
            .map(|location| location.primary);
        let mut line_numbers = self.project.editor_line_numbers.copyholders[index];
        let mut typewriter = self.project.editor_typewriter.copyholders[index];
        let id = Id::new(("copyholder", dock.instance));
        let split = self.secondary.is_some();
        let requested = dock.placement;
        let placement = requested.for_layout(split, self.stacked);
        let panel_id = id.with(placement.label());
        let (panel, available) = match placement {
            Placement::Left => (Panel::left(panel_id), ui.available_width()),
            Placement::Right => (Panel::right(panel_id), ui.available_width()),
            Placement::Above => (Panel::top(panel_id), ui.available_height()),
            Placement::Below => (Panel::bottom(panel_id), ui.available_height()),
        };
        let available = available.max(0.0);
        let minimum = 100.0_f32.min(available / 2.0);
        let response = panel
            .resizable(true)
            .default_size(
                dock.divider
                    .filter(|(side, _)| *side == placement)
                    .map_or(available / 2.0, |(_, points)| points as f32),
            )
            .size_range(minimum..=(available - minimum))
            .show_inside(ui, |ui| {
                ui.take_available_space();
                let mut contents = ui.new_child(egui::UiBuilder::new().id_salt("contents"));
                let ui = &mut contents;
                let header = ui.horizontal(|ui| {
                    let mut header_hit_area = ui.available_rect_before_wrap();
                    header_hit_area.max.y = header_hit_area.min.y + ui.spacing().interact_size.y;
                    let header_hit =
                        ui.interact(header_hit_area, id.with("item picker"), egui::Sense::CLICK);
                    let close = ui
                        .small_button("×")
                        .on_hover_text("Close Copyholder")
                        .clicked();
                    for (forward, label, icon) in [
                        (false, "Back ⌘[", "‹"),
                        (true, "Forward ⌘]", "›"),
                    ] {
                        if ui
                            .add_enabled(
                                !dock.navigation.history.trail(forward).is_empty(),
                                egui::Button::new(icon),
                            )
                            .on_hover_text(label)
                            .clicked()
                            && let Some(focus) = dock.step_history(&self.project, forward)
                        {
                            ui.memory_mut(|memory| memory.request_focus(focus));
                            ui.ctx().request_repaint();
                        }
                    }
                    ui.menu_button("Copyholder", |ui| {
                        dock.navigation.history.clear_menu(ui);
                        ui.separator();
                        if placement_menu(ui, &mut dock, split, self.stacked) {
                            self.copyholders.preferred[index] = Some(dock.placement);
                        }
                        #[cfg(target_os = "macos")]
                        dock.external.web_commands(ui);
                        if let Some(item) = dock.item().and_then(|id| self.project.get(id)) {
                            ui.separator();
                            super::line_numbering::commands(
                                ui,
                                &mut line_numbers,
                                reference_panels::editable(item),
                            );
                        }
                    });
                    match &dock.target {
                        Target::Binder(id) => {
                            let title = self.project.get(*id).map_or("", |item| item.title.as_str());
                            ui.add(egui::Label::new(title).truncate().selectable(false));
                        }
                        Target::External(url) => external::title(ui, url),
                        Target::Snapshot(snapshot) => {
                            ui.label("📸").on_hover_text(tr("Snapshot"));
                            ui.add(
                                egui::Label::new(snapshot_title(&snapshot.saved))
                                    .truncate()
                                    .selectable(false),
                            );
                        }
                    }
                    (close, header_hit)
                });
                let (close, header_hit) = header.inner;
                if close {
                    return true;
                }
                if dock.has_picker_choices(&self.project, host) {
                    header_hit.context_menu(|ui| dock.item_picker_menu(ui, &self.project, host));
                }
                let header_rect = egui::Rect::from_min_max(
                    header.response.rect.min,
                    egui::pos2(ui.max_rect().right(), header.response.rect.bottom()),
                );
                let navigation = ui.interact(
                    header_rect,
                    id.with("navigation"),
                    egui::Sense::focusable_noninteractive(),
                );
                if navigation.enabled() {
                    self.navigation_focus.targets.copyholder(navigation.id, secondary);
                }
                if navigation.has_focus() {
                    ui.painter().rect_stroke(
                        header_rect, 3.0, ui.visuals().selection.stroke,
                        egui::StrokeKind::Inside,
                    );
                }
                let snapshot_hit =
                    ui.interact(header_rect, id.with("snapshot drop"), egui::Sense::hover());
                if let Some((drag, compare)) = SnapshotDrag::released(&snapshot_hit, &self.project)
                    && let Some(snapshot) = HistoricalSnapshot::resolve(
                        &self.project,
                        drag.owner,
                        drag.version,
                        compare,
                    )
                {
                    dock.replace(Target::Snapshot(Box::new(snapshot)));
                    ui.ctx().request_repaint();
                } else if let Some(target) =
                    external::drop_target(ui, header_rect, &self.project, dock.instance)
                {
                    self.copyholders.closed[index] = None;
                    dock.replace(target);
                }
                ui.separator();
                let item_id = match &dock.target {
                    Target::Binder(item) => *item,
                    Target::Snapshot(snapshot) => {
                        snapshot.draw(ui, &self.project, &mut dock.historical);
                        return false;
                    }
                    Target::External(address) => {
                        let zoom = super::editor_zoom::copyholder(ui, index);
                        dock.external.draw(
                            ui,
                            address,
                            &mut dock.media,
                            dock.instance,
                            zoom,
                            self.preferences.allow_limited_copyholder_web_navigation,
                        );
                        return false;
                    }
                };
                let item = self.project.get(item_id).expect("copyholder item exists");
                if reference_panels::editable(item) {
                    dock.media.leave_pane(false);
                    let body = id.with(item_id);
                    if ui.is_enabled() {
                        self.navigation_focus.targets.copyholder(body, secondary);
                    }
                    if navigation.has_focus() {
                        ui.memory_mut(|memory| memory.request_focus(body));
                    }
                    if let Some(use_title) = Self::split_shortcut(ui, body)
                        && let Some(selection) = self.split_selection(ui, item_id, body)
                        && let Some((next, title_selection_end)) =
                            self.split_document(ui, item_id, selection, use_title)
                    {
                        // This dock is temporarily outside the workspace's dock list.
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), body) {
                            state.clear_undoer();
                            state.store(ui.ctx(), body);
                        }
                        dock.replace(Target::Binder(next));
                        if use_title && let Some(item) = self.project.get(next) {
                            super::find_view::select_and_scroll(
                                ui.ctx(),
                                id.with(next),
                                &item.text,
                                0..title_selection_end,
                                true,
                            );
                        }
                        ui.ctx().request_repaint();
                        return false;
                    }
                    let focused = ui.memory(|memory| memory.has_focus(body))
                        || crate::rich_view::table_structure::has_focus(ui, body);
                    self.draw_reference_body(
                        ui,
                        item_id,
                        body,
                        false,
                        focused,
                        super::ReferenceBodyView::Copyholder(index, line_numbers, &mut typewriter),
                    );
                } else if !item.text.is_empty()
                    || !dock.media.draw_in(
                        ui,
                        item,
                        false,
                        super::editor_zoom::copyholder(ui, index),
                    )
                {
                    dock.media.leave_pane(false);
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        super::editor_zoom::selectable_text(
                            ui,
                            super::editor_zoom::copyholder(ui, index),
                            &item.text,
                        );
                    });
                }
                false
            });
        if requested == dock.placement {
            let size = response.response.rect.size();
            let points = match placement {
                Placement::Left | Placement::Right => size.x,
                Placement::Above | Placement::Below => size.y,
            };
            if points.is_finite() && points > 0.0 {
                dock.divider = Some((placement, points.round() as u32));
            }
        }
        if self.project.editor_line_numbers.copyholders[index] != line_numbers {
            self.project.editor_line_numbers.copyholders[index] = line_numbers;
            self.edited();
        }
        if self.project.editor_typewriter.copyholders[index] != typewriter {
            self.project.editor_typewriter.copyholders[index] = typewriter;
            self.edited();
        }
        if std::mem::take(&mut dock.focus_after_navigation) && !response.inner {
            let focus = dock
                .item()
                .filter(|&item| self.project.get(item).is_some_and(reference_panels::editable))
                .map_or_else(|| id.with("navigation"), |item| id.with(item));
            ui.memory_mut(|memory| memory.request_focus(focus));
            ui.ctx().request_repaint();
        }
        self.copyholders.panes[index] = Some(dock);
        if response.inner {
            self.copyholders.close(index);
        }
    }
}

fn placement_menu(ui: &mut egui::Ui, dock: &mut Copyholder, split: bool, stacked: bool) -> bool {
    let current = dock.placement.for_layout(split, stacked);
    for &placement in Placement::choices(split, stacked) {
        if ui
            .selectable_label(current == placement, placement.label())
            .clicked()
        {
            dock.place(placement);
            ui.close();
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::project::Item;

    #[test]
    fn document_split_ds_t04_targets_the_focused_copyholder() {
        use crate::typewriter::tests::workspace_frame;
        use egui::{
            Event, Key, Modifiers, TextEdit,
            text::{CCursor, CCursorRange},
        };

        let mut workspace = Workspace::blank();
        let main = workspace.selected.unwrap();
        let mut source = Item::new("Copyholder source", Kind::Text);
        source.text = "First.Second".into();
        let id = source.id;
        workspace.project.items[0].children.push(source);
        workspace.copyholders.load(false, id, false, false);
        let instance = workspace.copyholders.panes[0].as_ref().unwrap().instance;
        let dock = Id::new(("copyholder", instance));
        let body = dock.with(id);
        let context = egui::Context::default();

        workspace_frame(&context, vec![], |ui| workspace.draw_copyholder(ui, false));
        let mut state = TextEdit::load_state(&context, body).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(6), CCursor::new(12))));
        state.store(&context, body);
        context.memory_mut(|memory| memory.request_focus(body));
        let shortcut = Event::Key {
            key: Key::K,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT,
        };
        workspace_frame(&context, vec![shortcut], |ui| {
            workspace.draw_copyholder(ui, false)
        });
        workspace_frame(&context, vec![], |ui| workspace.draw_copyholder(ui, false));

        let next = workspace.copyholders.panes[0]
            .as_ref()
            .unwrap()
            .item()
            .unwrap();
        assert_eq!(workspace.selected, Some(main));
        assert_eq!(workspace.project.get(id).unwrap().text, "First.");
        assert_eq!(workspace.project.get(next).unwrap().text, "Second");
        assert_eq!(workspace.project.get(next).unwrap().title, "Second");
        let suffix = dock.with(next);
        assert!(context.memory(|memory| memory.has_focus(suffix)));
        assert_eq!(
            TextEdit::load_state(&context, suffix)
                .unwrap()
                .cursor
                .char_range()
                .unwrap()
                .as_sorted_char_range(),
            0..6
        );
    }

    #[test]
    fn typewriter_scrolling_a04_copyholder_targets_only_its_editor_and_restores_flag() {
        use crate::typewriter::tests::{toggle, workspace_frame};

        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        workspace.copyholders.load(false, id, false, false);
        let instance = workspace.copyholders.panes[0].as_ref().unwrap().instance;
        let body = Id::new(("copyholder", instance)).with(id);
        let context = egui::Context::default();
        workspace_frame(&context, vec![], |ui| {
            ui.memory_mut(|memory| memory.request_focus(body));
            workspace.draw_copyholder(ui, false);
        });
        workspace_frame(&context, vec![toggle()], |ui| {
            workspace.draw_copyholder(ui, false);
        });
        assert_eq!(
            workspace.project.editor_typewriter.copyholders,
            [true, false]
        );
        assert_eq!(workspace.project.editor_typewriter.panes, [false, false]);

        workspace.copyholders.close(0);
        assert!(workspace.copyholders.reopen(&workspace.project, 0));
        assert_eq!(
            workspace.project.editor_typewriter.copyholders,
            [true, false]
        );
        let encoded = serde_json::to_string(&workspace.project).unwrap();
        let reopened: Project = serde_json::from_str(&encoded).unwrap();
        assert_eq!(reopened.editor_typewriter.copyholders, [true, false]);
    }

    #[test]
    fn copyholder_replaces_only_receiving_side_and_remembers_explicit_placement() {
        let mut docks = Copyholders::default();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let replacement = Uuid::new_v4();
        docks.load(false, first, false, false);
        docks.load(true, second, true, false);
        assert_eq!(docks.panes[0].as_ref().unwrap().placement, Placement::Right);
        assert_eq!(docks.panes[1].as_ref().unwrap().placement, Placement::Below);

        let first_instance = docks.panes[0].as_ref().unwrap().instance;
        docks.load(false, replacement, true, false);
        assert_eq!(docks.panes[0].as_ref().unwrap().instance, first_instance);
        assert_eq!(docks.panes[0].as_ref().unwrap().item(), Some(replacement));
        assert_eq!(docks.panes[1].as_ref().unwrap().item(), Some(second));
        assert!(!docks.displays(first));

        docks.preferred[0] = Some(Placement::Below);
        docks.close(0);
        assert!(docks.displays(second));
        docks.load(false, first, true, true);
        assert_eq!(docks.panes[0].as_ref().unwrap().placement, Placement::Below);
        docks.close(1);
        docks.load(true, second, true, true);
        assert_eq!(docks.panes[1].as_ref().unwrap().placement, Placement::Right);
    }

    #[test]
    fn copyholder_commands_target_the_active_or_only_open_pane() {
        let project = Project::new("Draft");
        let item = project.items[0].children[0].id;
        let mut docks = Copyholders::default();
        assert_eq!(docks.command_target(false), None);
        assert_eq!(
            Placement::choices(false, false),
            [
                Placement::Left,
                Placement::Right,
                Placement::Above,
                Placement::Below
            ]
        );
        assert_eq!(
            Placement::choices(true, false),
            [Placement::Above, Placement::Below]
        );
        assert_eq!(
            Placement::choices(true, true),
            [Placement::Left, Placement::Right]
        );

        docks.load(false, item, true, false);
        docks.load(true, item, true, false);
        docks.panes[0].as_mut().unwrap().place(Placement::Above);
        docks.preferred[0] = Some(Placement::Above);
        assert_eq!(docks.command_target(false), Some(0));
        assert_eq!(docks.command_target(true), Some(1));

        docks.close(0);
        assert_eq!(docks.command_target(false), Some(1));
        assert!(docks.reopen(&project, 0));
        assert_eq!(docks.panes[0].as_ref().unwrap().placement, Placement::Above);
        assert_eq!(docks.panes[0].as_ref().unwrap().item(), Some(item));
        docks.close(0);
        docks.close(1);
        assert_eq!(docks.command_target(false), None);
        assert!(!docks.reopen(&Project::new("Other project"), 0));
    }

    #[test]
    fn copyholder_project_reopen_preserves_each_open_pane_and_expires_closed_history() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-copyholders-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("Draft.scbr");
        let preferences = directory.join("preferences.json");
        let mut project = Project::new("Draft");
        let first = project.items[0].children[0].id;
        let research = project.items[1].id;
        let second = Item::new("Second reference", Kind::Text);
        let second_id = second.id;
        assert!(project.insert(second, research, None));
        project.write(&path).unwrap();

        let mut workspace = Workspace::blank();
        workspace.preferences_path = Some(preferences.clone());
        workspace.load(project, path.clone());
        workspace.secondary = Some(first);
        workspace.copyholders.load(false, first, true, false);
        workspace.copyholders.load(true, second_id, true, false);
        workspace.copyholders.panes[0]
            .as_mut()
            .unwrap()
            .place(Placement::Above);
        workspace.copyholders.panes[1]
            .as_mut()
            .unwrap()
            .place(Placement::Above);
        workspace.copyholders.preferred = [Some(Placement::Above); 2];
        workspace.copyholders.panes[1].as_mut().unwrap().divider = Some((Placement::Above, 160));
        assert!(
            workspace
                .reference_panels
                .open(&workspace.project, &[first])
        );
        workspace.preferences.reopen_reference_panels = false;
        workspace.copyholders.close(0);

        let ctx = egui::Context::default();
        workspace.request(super::super::Action::CloseProject, &ctx);
        workspace.open_project_at(path.clone());
        assert_eq!(workspace.secondary, Some(first));
        assert_eq!(workspace.copyholders.closed, [None, None]);
        assert!(workspace.copyholders.panes[0].is_none());
        assert_eq!(workspace.copyholders.preferred[0], Some(Placement::Above));
        assert_eq!(workspace.reference_panels.open_items().count(), 0);
        assert_eq!(
            workspace.copyholders.panes[1]
                .as_ref()
                .unwrap()
                .snapshot(Placement::Above)
                .unwrap(),
            OpenCopyholder {
                item: second_id,
                placement: Placement::Above,
                divider_points: Some(160),
            },
        );
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 480.0));
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            |ui| {
                let before = ui.available_height();
                workspace.draw_copyholder(ui, true);
                let consumed = before - ui.available_height();
                assert!((consumed - 160.0).abs() < 2.0, "panel height {consumed}");
            },
        );

        workspace.copyholders.load(false, first, true, false);
        workspace.request(
            super::super::Action::Quit {
                reverse_policy: true,
            },
            &ctx,
        );
        let mut restarted = Workspace::blank();
        restarted.preferences_path = Some(preferences);
        restarted.restore_session(Some(path), false);
        assert_eq!(restarted.secondary, Some(first));
        assert!(restarted.copyholders.displays(first));
        assert!(restarted.copyholders.displays(second_id));
        assert_eq!(restarted.reference_panels.open_items().count(), 0);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn copyholder_header_drop_preserves_main_items_and_requests_equal_space() {
        let mut workspace = Workspace::blank();
        let primary = workspace.project.items[0].children[0].id;
        let research = workspace.project.items[1].id;
        let reference = Item::new("Copyholder source", Kind::Text);
        let item = reference.id;
        assert!(workspace.project.insert(reference, research, None));
        workspace.selected = Some(primary);
        workspace.secondary = Some(primary);
        assert!(workspace.reference_panels.open(&workspace.project, &[item]));
        let ctx = egui::Context::default();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 480.0));

        for (secondary, stacked) in [(false, true), (true, false)] {
            workspace.stacked = stacked;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(viewport),
                    ..Default::default()
                },
                |ui| {
                    let header = egui::Rect::from_min_size(
                        ui.next_widget_position(),
                        egui::vec2(200.0, 28.0),
                    );
                    workspace.copyholders.hit = Some(DragHit {
                        item,
                        position: header.center(),
                        released: true,
                    });
                    workspace
                        .copyholders
                        .editor_header(ui, header, secondary, true, stacked);
                    let before = ui.available_size();
                    workspace.draw_copyholder(ui, secondary);
                    let after = ui.available_size();
                    let (split, unchanged) = if stacked {
                        (after.x / before.x, after.y / before.y)
                    } else {
                        (after.y / before.y, after.x / before.x)
                    };
                    assert!((split - 0.5).abs() < 0.02, "split fraction {split}");
                    assert!(
                        (unchanged - 1.0).abs() < 0.02,
                        "stacked {stacked}, before {before:?}, after {after:?}"
                    );
                },
            );
        }
        assert_eq!(workspace.selected, Some(primary));
        assert_eq!(workspace.secondary, Some(primary));
        assert_eq!(
            workspace.reference_panels.open_items().collect::<Vec<_>>(),
            [item]
        );
    }
}
