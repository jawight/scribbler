mod images;
mod maps;
mod outline;
mod series;
mod templates;
mod workspace;

use eframe::egui::{self, Color32, Id, Key, Modifiers, RichText, Sense, vec2};
use scribbler::{
    planning::{
        DropPosition, PlanColor, Plotline, Scene, SceneField, Series, StoryBible, Timeline,
        TimelineScope, Unit,
    },
    project::{Item, Kind, Project},
    project_search::ancestor_path,
};
use uuid::Uuid;

use crate::{ToolbarIcon, Workspace, tr, walk};

#[derive(Default)]
pub(crate) struct PlanningView {
    pub(crate) open: bool,
    pub(crate) selected: Option<Uuid>,
    reveal: Option<Uuid>,
    page: Page,
    scope: TimelineScope,
    scope_override: bool,
    workspace_pages: workspace::WorkspacePages,
    series: series::SeriesView,
    maps: maps::MapsView,
    templates: templates::TemplateView,
    outline_plotline: Option<Uuid>,
    vertical: bool,
    zoom: Zoom,
    search: String,
    filters: Filters,
    dialog: Option<Dialog>,
    focus_scene_title: bool,
    heading_edit: Option<HeadingEdit>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}

#[derive(Default, PartialEq, Eq)]
enum Page {
    #[default]
    Timeline,
    Outline,
    Maps,
    Templates,
    Series,
}

#[derive(Default, Clone, PartialEq, Eq)]
struct Filters {
    colors: Vec<PlanColor>,
    attributes: Vec<(Uuid, String)>,
    records: Vec<Uuid>,
}

impl Filters {
    fn matches(&self, scene: &Scene, line: &Plotline) -> bool {
        (self.colors.is_empty() && self.attributes.is_empty() && self.records.is_empty())
            || self.records.iter().any(|id| scene.reference_documents.contains(id) || scene.bible_links.contains(id))
            || self.colors.contains(&scene.color.unwrap_or(line.color))
            || self.attributes.iter().any(|(id, value)| {
                scene
                    .attributes
                    .get(id)
                    .map(String::as_str)
                    .unwrap_or_default()
                    == value
            })
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Zoom {
    Compact,
    #[default]
    Standard,
    Large,
}

impl Zoom {
    fn width(self) -> f32 {
        match self {
            Self::Compact => 144.0,
            Self::Standard => 200.0,
            Self::Large => 280.0,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Standard => "Standard",
            Self::Large => "Large",
        }
    }
}

enum Dialog {
    Scene(Box<Scene>),
    Structure(Box<Timeline>),
    Delete(Uuid),
}

#[derive(Clone)]
struct Edit {
    before: PlanState,
    after: PlanState,
    documents: Vec<DocumentEdit>,
}

#[derive(Clone)]
enum DocumentEdit {
    Create(Uuid),
    Trash(Uuid),
    MoveToDraft(Uuid),
    ResearchCreate { item: Box<Item>, parent: Uuid },
    Metadata {
        id: Uuid,
        before: DocumentMetadata,
        after: DocumentMetadata,
    },
}

#[derive(Clone, PartialEq, Eq)]
struct DocumentMetadata {
    title: String,
    synopsis: Option<String>,
}

impl DocumentMetadata {
    fn read(item: &Item) -> Self {
        Self {
            title: item.title.clone(),
            synopsis: item.synopsis.clone(),
        }
    }

    fn apply(&self, item: &mut Item) {
        if item.title != self.title {
            item.title.clone_from(&self.title);
            item.mark_modified();
        }
        if item.synopsis != self.synopsis {
            item.synopsis.clone_from(&self.synopsis);
            item.mark_synopsis_modified();
        }
    }
}

impl DocumentEdit {
    fn replay(&self, project: &mut Project, redo: bool) -> bool {
        match *self {
            Self::Create(id) | Self::Trash(id) => {
                let trash = matches!(self, Self::Trash(_)) == redo;
                if trash {
                    project.owns_timeline_document(id) && project.trash(&[id])
                } else {
                    project.restore_timeline_document(id)
                }
            }
            Self::MoveToDraft(id) => {
                if redo {
                    project.move_timeline_document_to_draft(id)
                } else {
                    project.return_timeline_document_from_draft(id)
                }
            }
            Self::ResearchCreate { ref item, parent } => {
                if project.get(item.id) != Some(item.as_ref()) || project.item_is_trashed(item.id) != redo {
                    return false;
                }
                if redo {
                    project.move_into(&[item.id], parent, None)
                } else {
                    project.trash(&[item.id])
                }
            }
            Self::Metadata {
                id,
                ref before,
                ref after,
            } => {
                let (expected, target) = if redo {
                    (before, after)
                } else {
                    (after, before)
                };
                let Some(item) = project.get_mut(id) else {
                    return false;
                };
                if DocumentMetadata::read(item) != *expected {
                    return false;
                }
                target.apply(item);
                true
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct PlanState {
    timeline: Option<Timeline>,
    series: Option<Series>,
    bible: StoryBible,
    fields: Vec<scribbler::metadata::FieldDefinition>,
    maps: Vec<scribbler::maps::Map>,
}

impl PlanState {
    fn capture(project: &Project) -> Self {
        Self {
            timeline: project.timeline.clone(),
            series: project.story_series.clone(),
            bible: project.story_bible.clone(),
            fields: project.metadata.fields.clone(),
            maps: project.maps.clone(),
        }
    }

    fn timeline_and_bible_mut(
        &mut self,
        scope: TimelineScope,
    ) -> Option<(&mut Option<Timeline>, &mut StoryBible)> {
        let timeline = match scope {
            TimelineScope::Main => &mut self.timeline,
            TimelineScope::Book(id) => &mut self.series.as_mut()?.book_mut(id)?.timeline,
        };
        Some((timeline, &mut self.bible))
    }

    #[cfg(test)]
    fn remove_bible_record(&mut self, id: Uuid) {
        scribbler::maps::detach_place(&mut self.maps, &self.bible, id);
        self.bible.remove_record(id);
        let book_timelines = self.series.iter_mut().flat_map(|series| {
            series
                .books
                .iter_mut()
                .filter_map(|book| book.timeline.as_mut())
        });
        for timeline in self.timeline.iter_mut().chain(book_timelines) {
            timeline.detach_bible_record(id);
        }
    }

    fn install(self, project: &mut Project) {
        project.timeline = self.timeline;
        project.story_series = self.series;
        project.story_bible = self.bible;
        if project.metadata.fields != self.fields {
            project.group_views.reconcile_custom_columns(&self.fields);
            project.metadata.fields = self.fields;
        }
        project.maps = self.maps;
    }
}

#[derive(Clone, Copy)]
struct SceneDrag {
    id: Uuid,
    viewport: egui::ViewportId,
}

#[derive(Clone, Copy)]
enum Heading {
    Column,
    Plotline,
}

impl Heading {
    fn insert(self, timeline: &mut Timeline, index: usize) {
        match self {
            Self::Column => timeline.units.insert(index, Unit::default()),
            Self::Plotline => {
                let count = timeline.plotlines.len();
                timeline.plotlines.insert(
                    index,
                    Plotline {
                        id: Uuid::new_v4(),
                        title: format!("Plotline {}", count + 1),
                        color: PlanColor::ALL[count % PlanColor::ALL.len()],
                    },
                );
            }
        }
    }

    fn add(self, ui: &mut egui::Ui, between: bool, index: usize, command: &mut Option<Command>) {
        let (label, accessible_label) = match self {
            Self::Column if between => ("", "+ Column"),
            Self::Column => ("Column", "+ Column"),
            Self::Plotline => ("Plotline", "+ Plotline"),
        };
        let size = (add_button_content_size(ui, label) + ui.spacing().button_padding * 2.0)
            .max(ui.spacing().interact_size);
        if hover_add_button(ui, size, label, accessible_label).clicked() {
            *command = Some(Command::InsertHeading(self, index));
        }
    }

    fn rename(self, timeline: &mut Timeline, id: Uuid, title: String) {
        let target = match self {
            Self::Column => timeline
                .units
                .iter_mut()
                .find(|unit| unit.id == id)
                .map(|unit| &mut unit.title),
            Self::Plotline => timeline
                .plotlines
                .iter_mut()
                .find(|line| line.id == id)
                .map(|line| &mut line.title),
        };
        if let Some(target) = target {
            *target = title;
        }
    }

    fn show(
        self,
        ui: &mut egui::Ui,
        timeline: &Timeline,
        index: usize,
        edit: &mut Option<HeadingEdit>,
        command: &mut Option<Command>,
    ) {
        let (id, title, marker) = match self {
            Self::Column => (timeline.units[index].id, timeline.unit_title(index), None),
            Self::Plotline => {
                let line = &timeline.plotlines[index];
                (line.id, line.title.clone(), Some(line.color))
            }
        };
        ui.push_id(id, |ui| {
            ui.horizontal(|ui| {
                if let Some(marker) = marker {
                    let (rect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter()
                        .circle_filled(rect.center(), 4.0, color(marker));
                }
                if let Some(draft) = edit.as_mut().filter(|draft| draft.id == id) {
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut draft.title)
                            .desired_width(140.0)
                            .hint_text("Heading title"),
                    );
                    if std::mem::take(&mut draft.focus) {
                        response.request_focus();
                    } else if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
                    {
                        response.surrender_focus();
                        *edit = None;
                    } else if response.lost_focus() {
                        let title = draft.title.trim();
                        if !title.is_empty() && title != draft.original {
                            *command = Some(Command::RenameHeading(self, id, title.to_owned()));
                        }
                        *edit = None;
                    }
                } else {
                    let response = ui.add(
                        egui::Label::new(RichText::new(&title).strong()).sense(Sense::click()),
                    );
                    if response.double_clicked()
                        || (response.has_focus()
                            && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter)))
                    {
                        *edit = Some(HeadingEdit {
                            id,
                            original: title.clone(),
                            title,
                            focus: true,
                        });
                    }
                }
            });
        });
    }
}

struct HeadingEdit {
    id: Uuid,
    original: String,
    title: String,
    focus: bool,
}

type CardAnchor = (egui::Rect, PlanColor);

type Move = (Uuid, Uuid, Uuid, DropPosition);

enum Command {
    Create,
    InsertHeading(Heading, usize),
    RenameHeading(Heading, Uuid, String),
    Move(Move),
    OpenManuscript(Uuid),
    EditDocumentBesidePlan(Uuid),
    RevealDocument(Uuid),
    OpenStoryDocument(Uuid),
    ExportOutline,
    MoveToDraft(Uuid),
    Template(templates::TemplateCommand),
    Series(series::SeriesCommand),
    Maps(maps::MapCommand),
    Undo,
    Redo,
}

impl Workspace {
    pub(crate) fn inspector_story_scenes(&mut self, ui: &mut egui::Ui, id: Uuid) {
        if manuscript(&self.project, id).is_none() && story_document(&self.project, id).is_none() {
            return;
        }
        let mut reveal = None;
        let mut has_links = false;
        for (scope, timeline) in self.project.planning_timelines() {
            for scene in timeline.scenes.iter().filter(|scene| {
                scene.manuscript == Some(id) || scene.reference_documents.contains(&id)
            }) {
                if !has_links {
                    ui.separator();
                    ui.strong(tr("Linked Scenes"));
                    has_links = true;
                }
                let title = scene_title(&self.project, scene);
                if ui.link(title).on_hover_text(tr("Show on Timeline")).clicked() {
                    reveal = Some((scope, scene.id));
                }
            }
        }
        if let Some((scope, scene)) = reveal {
            self.planning_view.choose_scope(scope);
            self.planning_view.show_planning_page(Page::Timeline);
            self.planning_view.reveal(scene);
        }
    }

    pub(crate) fn draw_story_plan(&mut self, ui: &mut egui::Ui) {
        if self.planning_view.replaces_editor() && self.focus.is_none() {
            self.draw_copyholder(ui, self.active_secondary);
        }
        let mut command = if self.planning_view.page == Page::Maps {
            self.planning_view.maps.show(ui, &self.project)
        } else {
            self.planning_view.show(ui, &self.project)
        };
        if !ui.is_enabled() || !self.planning_view.open {
            return;
        }
        if let Some(plan) = self
            .planning_view
            .series
            .draw_dialog(ui.ctx(), &self.project)
        {
            self.commit_plan(plan);
            return;
        }
        if let Some(edit) = self.planning_view.draw_dialog(ui.ctx(), &self.project) {
            match edit {
                DialogResult::Timeline(timeline) => self.commit_timeline(Some(timeline)),
                DialogResult::SaveScene(scene) => self.save_planned_scene(*scene),
                DialogResult::DeleteScene(id) => self.delete_planned_scene(ui.ctx(), id),
            }
            return;
        }
        // Undo/redo belongs to planning when no editor or modal owns key focus.
        if self.planning_view.dialog.is_none()
            && !self.planning_view.templates.dialog_open()
            && !self.planning_view.series.dialog_open()
            && !self.planning_view.maps.dialog_open()
            && command.is_none()
            && ui.ctx().memory(|memory| memory.focused().is_none())
        {
            command = ui.input_mut(|input| {
                if input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) {
                    Some(Command::Redo)
                } else if input.consume_key(Modifiers::COMMAND, Key::Z) {
                    Some(Command::Undo)
                } else {
                    None
                }
            });
        }
        match command {
            Some(Command::Create) => self.commit_timeline(Some(Timeline::new())),
            Some(Command::InsertHeading(heading, index)) => {
                if let Some(mut timeline) = self
                    .project
                    .planning_timeline(self.planning_view.scope)
                    .cloned()
                {
                    heading.insert(&mut timeline, index);
                    self.commit_timeline(Some(timeline));
                }
            }
            Some(Command::RenameHeading(heading, id, title)) => {
                if let Some(mut timeline) = self
                    .project
                    .planning_timeline(self.planning_view.scope)
                    .cloned()
                {
                    heading.rename(&mut timeline, id, title);
                    self.commit_timeline(Some(timeline));
                }
            }
            Some(Command::Move((id, unit, line, position))) => {
                if let Some(mut timeline) = self
                    .project
                    .planning_timeline(self.planning_view.scope)
                    .cloned()
                    && timeline.move_scene(id, unit, line, position)
                {
                    self.commit_timeline(Some(timeline));
                    self.planning_view.reveal(id);
                }
            }
            Some(Command::OpenManuscript(id)) => self.open_planned_manuscript(id),
            Some(Command::EditDocumentBesidePlan(id)) => {
                let secondary = self.planning_view.editor_secondary(self.active_secondary);
                self.open_binder_document_beside(id, secondary);
            }

            Some(Command::RevealDocument(id)) => {
                self.reveal_reference_in_binder(ui.ctx(), ui.ctx().viewport_id(), Some(id));
            }

            Some(Command::OpenStoryDocument(id)) => {
                if story_document(&self.project, id).is_some() {
                    self.planning_view.open = false;
                    self.open_in_pane(Some(id), self.active_secondary);
                    self.reveal_in_binder(id);
                }
            }
            Some(Command::ExportOutline) => self.save_story_outline(),
            Some(Command::MoveToDraft(id)) => {
                self.move_planned_document_to_draft(id);
            }
            Some(Command::Template(command)) => self.run_template_command(command),
            Some(Command::Series(command)) => self.run_series_command(command),
            Some(Command::Maps(command)) => self.run_map_command(command),
            Some(Command::Undo) => self.run_plan_history(ui.ctx(), false),
            Some(Command::Redo) => self.run_plan_history(ui.ctx(), true),
            None => {}
        }
    }

    pub(crate) fn open_planned_manuscript(&mut self, id: Uuid) {
        if manuscript(&self.project, id).is_some() {
            let secondary = self.planning_view.editor_secondary(self.active_secondary);
            self.planning_view.open = false;
            self.open_in_pane(Some(id), secondary);
            self.selection_content[usize::from(secondary)] =
                Some(crate::selection_content::Content::Single(id));
            self.active_secondary = secondary;
        }
    }

    pub(crate) fn commit_timeline(&mut self, timeline: Option<Timeline>) {
        self.planning_view.sync_scope(&self.project);
        let mut plan = PlanState::capture(&self.project);
        if let Some((target, _)) = plan.timeline_and_bible_mut(self.planning_view.scope) {
            *target = timeline;
            self.commit_plan(plan);
        }
    }

    fn run_plan_history(&mut self, ctx: &egui::Context, redo: bool) {
        if self.replay_timeline(redo) && redo {
            self.flash_planning_trash(ctx);
        }
    }

    pub(crate) fn plan_history_menu(&mut self, ui: &mut egui::Ui) {
        let Some(enabled) = self.plan_history_menu_state() else {
            return;
        };
        for (redo, label) in PLAN_HISTORY_ACTIONS {
            if ui
                .add_enabled(enabled[usize::from(redo)], egui::Button::new(label))
                .clicked()
            {
                self.run_plan_history(ui.ctx(), redo);
                ui.close();
            }
        }
        ui.separator();
    }

    pub(crate) fn plan_history_menu_state(&self) -> Option<[bool; 2]> {
        let view = &self.planning_view;
        (view.open && (view.shows_planning_timeline() || view.page == Page::Maps) && !self.startup && self.focus.is_none()).then(|| {
            let ready = view.dialog.is_none()
                && !view.templates.dialog_open()
                && !view.series.dialog_open()
                && !view.maps.dialog_open();
            [false, true].map(|redo| ready && view.can_replay(redo))
        })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn run_plan_history_menu(&mut self, ctx: &egui::Context, redo: bool) {
        if self
            .plan_history_menu_state()
            .is_some_and(|enabled| enabled[usize::from(redo)])
        {
            self.run_plan_history(ctx, redo);
        }
    }

    fn commit_plan(&mut self, after: PlanState) {
        self.commit_plan_and_documents(after, None, Vec::new());
    }

    fn commit_plan_and_documents(
        &mut self,
        after: PlanState,
        items: Option<Vec<Item>>,
        documents: Vec<DocumentEdit>,
    ) {
        let before = PlanState::capture(&self.project);
        if before == after && documents.is_empty() {
            return;
        }
        if let Some(items) = items {
            self.project.items = items;
        }
        after.clone().install(&mut self.project);
        self.planning_view.undo.push(Edit {
            before,
            after,
            documents,
        });
        if self.planning_view.undo.len() > 48 {
            self.planning_view.undo.remove(0);
        }
        self.planning_view.redo.clear();
        self.edited();
    }

    fn replay_timeline(&mut self, redo: bool) -> bool {
        let (from, to) = if redo {
            (&mut self.planning_view.redo, &mut self.planning_view.undo)
        } else {
            (&mut self.planning_view.undo, &mut self.planning_view.redo)
        };
        let Some(edit) = from.last() else {
            return false;
        };
        let (expected, target) = if redo {
            (&edit.before, &edit.after)
        } else {
            (&edit.after, &edit.before)
        };
        if &PlanState::capture(&self.project) != expected {
            return false;
        }
        if !edit.documents.is_empty() {
            let mut candidate = self.project.clone();
            let mut documents = edit.documents.iter();
            let success = if redo {
                documents.all(|delta| delta.replay(&mut candidate, true))
            } else {
                documents
                    .rev()
                    .all(|delta| delta.replay(&mut candidate, false))
            };
            if !success {
                self.problem = Some("The Binder has changed since this planning edit.".into());
                return false;
            }
            self.project.items = candidate.items;
        }
        let trash_document = edit.documents.iter().find_map(|edit| match edit {
            DocumentEdit::Trash(id) => Some(*id),
            _ => None,
        });
        target.clone().install(&mut self.project);
        to.push(from.pop().expect("checked history"));
        self.edited();
        if let Some(item) = trash_document.and_then(|id| self.project.get(id)) {
            self.status = if redo {
                format!("Moved “{}” to Trash.", item.title)
            } else {
                format!("Restored “{}” to Timeline.", item.title)
            };
        }
        redo && trash_document.is_some()
    }

    fn save_planned_scene(&mut self, mut scene: Scene) {
        let mut plan = PlanState::capture(&self.project);
        let Some((Some(timeline), _)) = plan.timeline_and_bible_mut(self.planning_view.scope)
        else {
            return;
        };
        let previous = timeline.scene(scene.id);
        let existing = previous.is_some();
        let mut items = None;
        let mut edits = Vec::new();
        if let Some(id) = scene.manuscript {
            if let Some(document) = manuscript(&self.project, id) {
                let before = DocumentMetadata::read(document);
                if existing && previous.is_some_and(|previous| previous.manuscript == Some(id)) {
                    let after = DocumentMetadata {
                        title: scene.title.clone(),
                        synopsis: (!scene.description.is_empty())
                            .then(|| scene.description.clone()),
                    };
                    if before != after {
                        let mut candidate = self.project.clone();
                        after.apply(candidate.get_mut(id).expect("existing scene document"));
                        items = Some(candidate.items);
                        edits.push(DocumentEdit::Metadata { id, before, after });
                    }
                } else {
                    scene.title = before.title;
                    scene.description = before.synopsis.unwrap_or_default();
                }
            } else if !existing {
                self.problem = Some("Choose an available Binder document.".into());
                return;
            }
        } else {
            let mut candidate = self.project.clone();
            let id =
                candidate.create_timeline_document(scene.title.clone(), scene.description.clone());
            scene.manuscript = Some(id);
            items = Some(candidate.items);
            edits.push(DocumentEdit::Create(id));
        }
        let id = scene.id;
        write_scene(timeline, scene);
        self.commit_plan_and_documents(plan, items, edits);
        self.planning_view.reveal(id);
    }

    fn delete_planned_scene(&mut self, ctx: &egui::Context, id: Uuid) {
        let scope = self.planning_view.scope;
        let Some(timeline) = self.project.planning_timeline(scope) else {
            return;
        };
        let Some(scene) = timeline.scene(id) else {
            return;
        };
        let document = scene.manuscript.filter(|&id| {
            self.project.owns_timeline_document(id)
                && self.project.scene_document_placement_count(id) == 1
        });
        let mut plan = PlanState::capture(&self.project);
        let Some((Some(timeline), _)) = plan.timeline_and_bible_mut(scope) else {
            return;
        };
        timeline.scenes.retain(|scene| scene.id != id);
        if let Some(document) = document {
            let mut candidate = self.project.clone();
            if !candidate.trash(&[document]) {
                self.problem = Some("Could not move the scene document to Trash.".into());
                return;
            }
            self.commit_plan_and_documents(
                plan,
                Some(candidate.items),
                vec![DocumentEdit::Trash(document)],
            );
            self.status = format!(
                "Moved “{}” to Trash.",
                self.project.get(document).map_or("", |item| &item.title)
            );
            self.flash_planning_trash(ctx);
        } else {
            self.commit_plan(plan);
        }
        self.planning_view.selected = None;
    }

    pub(crate) fn move_planned_document_to_draft(&mut self, id: Uuid) -> bool {
        let mut candidate = self.project.clone();
        if candidate.move_timeline_document_to_draft(id) {
            self.commit_plan_and_documents(
                PlanState::capture(&self.project),
                Some(candidate.items),
                vec![DocumentEdit::MoveToDraft(id)],
            );
            self.status = "Scene document moved to Draft.".into();
            return true;
        }
        false
    }

    pub(crate) fn link_binder_scene(
        &mut self,
        scope: TimelineScope,
        unit: Uuid,
        plotline: Uuid,
        document: Uuid,
    ) -> bool {
        let Some(item) = manuscript(&self.project, document) else {
            return false;
        };
        let mut state = PlanState::capture(&self.project);
        let Some((Some(timeline), _)) = state.timeline_and_bible_mut(scope) else {
            return false;
        };
        if !timeline.units.iter().any(|heading| heading.id == unit)
            || !timeline.plotlines.iter().any(|line| line.id == plotline)
        {
            return false;
        }
        let mut scene = Scene::new(unit, plotline);
        scene.manuscript = Some(document);
        scene.title.clone_from(&item.title);
        scene.description = item.synopsis.clone().unwrap_or_default();
        timeline.scenes.push(scene);
        self.commit_plan(state);
        true
    }

    pub(crate) fn move_binder_scene(
        &mut self,
        scope: TimelineScope,
        id: Uuid,
        unit: Uuid,
        plotline: Uuid,
    ) -> bool {
        let mut state = PlanState::capture(&self.project);
        let Some((Some(timeline), _)) = state.timeline_and_bible_mut(scope) else {
            return false;
        };
        if !timeline.move_scene(id, unit, plotline, DropPosition::End) {
            return false;
        }
        self.commit_plan(state);
        true
    }
}

fn write_scene(timeline: &mut Timeline, mut scene: Scene) {
    let id = scene.id;
    if let Some(previous) = timeline
        .scenes
        .iter_mut()
        .find(|previous| previous.id == id)
    {
        let target = (scene.unit, scene.plotline);
        let changed_cell = (previous.unit, previous.plotline) != target;
        if changed_cell {
            (scene.unit, scene.plotline) = (previous.unit, previous.plotline);
        }
        *previous = scene;
        if changed_cell {
            timeline.move_scene(id, target.0, target.1, DropPosition::End);
        }
    } else {
        timeline.scenes.push(scene);
    }
}

fn scene_title<'a>(project: &'a Project, scene: &'a Scene) -> &'a str {
    scene
        .manuscript
        .and_then(|id| project.get(id))
        .map_or(scene.title.as_str(), |item| item.title.as_str())
}

fn scene_synopsis<'a>(project: &'a Project, scene: &'a Scene) -> &'a str {
    scene
        .manuscript
        .and_then(|id| project.get(id))
        .map_or(scene.description.as_str(), |item| {
            item.synopsis.as_deref().unwrap_or("")
        })
}

enum DialogResult {
    Timeline(Timeline),
    SaveScene(Box<Scene>),
    DeleteScene(Uuid),
}

pub(crate) const PLAN_UNDO_LABEL: &str = "Undo Plan Edit";
pub(crate) const PLAN_REDO_LABEL: &str = "Redo Plan Edit";

const PLAN_HISTORY_ACTIONS: [(bool, &str); 2] = [(false, PLAN_UNDO_LABEL), (true, PLAN_REDO_LABEL)];

impl PlanningView {
    fn shows_planning_timeline(&self) -> bool {
        self.open
            && self.page == Page::Timeline
            && self.workspace_pages.timeline_source == workspace::TimelineSource::Planning
    }

    fn can_replay(&self, redo: bool) -> bool {
        let history = if redo { &self.redo } else { &self.undo };
        !history.is_empty()
    }

    pub(crate) fn reveal(&mut self, id: Uuid) {
        self.workspace_pages.timeline_source = workspace::TimelineSource::Planning;
        self.selected = Some(id);
        self.reveal = Some(id);
    }

    pub(crate) fn begin_linked_scene(&mut self, document: Uuid, project: &Project) -> bool {
        let Some(timeline) = project.planning_timeline(self.scope) else {
            return false;
        };
        let Some((unit, line)) = timeline.units.first().zip(timeline.plotlines.first()) else {
            return false;
        };
        let Some(item) = manuscript(project, document) else {
            return false;
        };
        let mut scene = Scene::new(unit.id, line.id);
        scene.manuscript = Some(document);
        scene.title.clone_from(&item.title);
        scene.description = item.synopsis.clone().unwrap_or_default();
        self.page = Page::Timeline;
        self.edit_scene(scene);
        true
    }

    fn edit_linked_scene(&mut self, project: &Project, scene: &Scene) {
        let mut draft = scene.clone();
        draft.title = scene_title(project, scene).to_owned();
        draft.description = scene_synopsis(project, scene).to_owned();
        self.edit_scene(draft);
    }

    fn edit_scene(&mut self, scene: Scene) {
        self.dialog = Some(Dialog::Scene(Box::new(scene)));
        self.focus_scene_title = true;
    }

    fn show(&mut self, ui: &mut egui::Ui, project: &Project) -> Option<Command> {
        if self.page == Page::Outline {
            return self.show_outline(ui, project);
        }
        let mut command = None;
        let manuscript_timeline = self.page == Page::Timeline
            && self.show_timeline_source(ui) == workspace::TimelineSource::Manuscript;
        self.show_scope(ui, project);
        if manuscript_timeline {
            return self.show_manuscript_timeline(
                ui,
                project,
                project.planning_timeline(self.scope),
            );
        }
        if self.page == Page::Series {
            return self.show_series(ui, project).map(Command::Series);
        }
        if self.page == Page::Templates {
            return self
                .templates
                .show(ui, project, self.scope)
                .map(Command::Template);
        }
        let Some(timeline) = project.planning_timeline(self.scope) else {
            ui.add_space(16.0);
            ui.label("Arrange scenes by plotline and chapter, episode, or beat.");
            if ui.button("Create Timeline").clicked() {
                command = Some(Command::Create);
            }
            return command;
        };

        self.filters
            .records
            .retain(|id| story_document(project, *id).is_some());
        self.filters
            .attributes
            .retain(|(id, _)| timeline.fields.iter().any(|field| field.id == *id));
        self.toolbar(ui, timeline, project, &mut command);
        ui.separator();

        egui::ScrollArea::both()
            .id_salt("story timeline")
            .show(ui, |ui| {
                let connections_layer = ui.painter().add(egui::Shape::Noop);
                let mut connections = Vec::new();
                egui::Grid::new("story planning grid")
                    .spacing(vec2(12.0, 12.0))
                    .min_col_width(0.0)
                    .show(ui, |ui| {
                        let (across, down, columns, rows, corner) = if self.vertical {
                            (
                                Heading::Plotline,
                                Heading::Column,
                                timeline.plotlines.len(),
                                timeline.units.len(),
                                timeline.unit_label.as_str(),
                            )
                        } else {
                            (
                                Heading::Column,
                                Heading::Plotline,
                                timeline.units.len(),
                                timeline.plotlines.len(),
                                "Plotlines",
                            )
                        };
                        ui.label(RichText::new(corner).strong());
                        for column in 0..columns {
                            across.show(ui, timeline, column, &mut self.heading_edit, &mut command);
                            if column + 1 < columns {
                                across.add(ui, true, column + 1, &mut command);
                            }
                        }
                        across.add(ui, false, columns, &mut command);
                        ui.end_row();

                        let mut previous = vec![Vec::new(); timeline.plotlines.len()];
                        for row in 0..rows {
                            down.show(ui, timeline, row, &mut self.heading_edit, &mut command);
                            for column in 0..columns {
                                let (unit, line) = if self.vertical {
                                    (row, column)
                                } else {
                                    (column, row)
                                };
                                let cards = self.cell(
                                    ui,
                                    project,
                                    timeline,
                                    &timeline.units[unit],
                                    &timeline.plotlines[line],
                                    &mut command,
                                );
                                connect_cards(
                                    &mut connections,
                                    &previous[line],
                                    &cards,
                                    self.vertical,
                                );
                                previous[line] = cards;
                                if column + 1 < columns {
                                    ui.allocate_space(egui::Vec2::ZERO);
                                }
                            }
                            ui.end_row();
                            if row + 1 < rows {
                                down.add(ui, true, row + 1, &mut command);
                                ui.end_row();
                            }
                        }
                        down.add(ui, false, rows, &mut command);
                        ui.end_row();
                    });
                ui.painter()
                    .set(connections_layer, egui::Shape::Vec(connections));
            });
        command
    }

    fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        timeline: &Timeline,
        project: &Project,
        command: &mut Option<Command>,
    ) {
        ui.horizontal_wrapped(|ui| {
            if ToolbarIcon::Menu
                .action(ui, "Timeline Structure…", true)
                .clicked()
            {
                self.dialog = Some(Dialog::Structure(Box::new(timeline.clone())));
            }
            let orientation = if self.vertical {
                "Chapters Across"
            } else {
                "Plotlines Across"
            };
            if ToolbarIcon::RotateCcw
                .action(ui, orientation, true)
                .clicked()
            {
                self.vertical = !self.vertical;
            }
            egui::ComboBox::from_id_salt("timeline zoom")
                .selected_text(self.zoom.name())
                .show_ui(ui, |ui| {
                    for zoom in [Zoom::Compact, Zoom::Standard, Zoom::Large] {
                        ui.selectable_value(&mut self.zoom, zoom, zoom.name());
                    }
                });
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Find scenes")
                    .desired_width(122.0),
            );
            self.filter_menu(ui, timeline, project);
        });
        if let Some(scene) = self.selected.and_then(|id| timeline.scene(id)) {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(scene_title(project, scene)).strong());
                let actions = ToolbarIcon::Menu.action(ui, "Scene Actions", true);
                egui::Popup::menu(&actions).show(|ui| {
                    self.scene_actions(ui, timeline, project, scene, command, actions.clicked());
                });
                if scene.manuscript.is_some_and(|id| manuscript(project, id).is_none()) {
                    ui.weak("Linked document unavailable");
                }
                for document in scene.reference_documents.iter().filter_map(|id| story_document(project, *id)) {
                    if ui.link(&document.title).on_hover_text(tr("Open Binder Document")).clicked() {
                        *command = Some(Command::OpenStoryDocument(document.id));
                    }
                }
            });
        }
    }

    fn scene_actions(
        &mut self,
        ui: &mut egui::Ui,
        timeline: &Timeline,
        project: &Project,
        scene: &Scene,
        command: &mut Option<Command>,
        focus_first: bool,
    ) {
        let edit = ui.button(tr("Edit Scene Details…"));
        if focus_first {
            edit.request_focus();
        }
        if edit.clicked() {
            self.edit_linked_scene(project, scene);
            ui.close();
        }
        if let Some(id) = scene
            .manuscript
            .filter(|id| manuscript(project, *id).is_some())
        {
            for (label, action) in [
                ("Open Document", Command::OpenManuscript(id)),
                ("Edit Beside Timeline", Command::EditDocumentBesidePlan(id)),
                ("Reveal in Binder", Command::RevealDocument(id)),
            ] {
                if ui.button(tr(label)).clicked() {
                    *command = Some(action);
                    ui.close();
                }
            }
            if project.owns_timeline_document(id) && ui.button(tr("Move to Draft")).clicked() {
                *command = Some(Command::MoveToDraft(id));
                ui.close();
            }
        }
        let movement_menu = ui
            .menu_button(tr("Move Scene"), |ui| {
                for (label, movement) in Movement::ALL {
                    let destination = movement.destination(timeline, scene);
                    if ui
                        .add_enabled(destination.is_some(), egui::Button::new(tr(label)))
                        .clicked()
                    {
                        *command = destination.map(Command::Move);
                        ui.close();
                    }
                }
            })
            .response;
        let hint = "Use arrow keys on a focused card. Hold Shift with Up or Down to move in its stack.";
        crate::toolbar_icons::describe(&movement_menu, hint);
        movement_menu.on_hover_text(hint);
        ui.separator();
        if ui.button(tr("Remove Scene…")).clicked() {
            self.dialog = Some(Dialog::Delete(scene.id));
            ui.close();
        }
    }

    fn filter_menu(&mut self, ui: &mut egui::Ui, timeline: &Timeline, project: &Project) {
        let count =
            self.filters.attributes.len() + self.filters.colors.len() + self.filters.records.len();
        let label = if count == 0 {
            "Filters".to_owned()
        } else {
            format!("Filters ({count})")
        };
        let button = ToolbarIcon::ListFilter.toggle(ui, "Filters", true, count != 0, &label);
        egui::Popup::menu(&button).show(|ui| {
            if ui.button("Clear Filters").clicked() {
                self.filters = Filters::default();
            }
            ui.weak("Match any selected value");
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Card Color").strong());
                    for color in PlanColor::ALL {
                        filter_checkbox(ui, &mut self.filters.colors, color, color.name());
                    }
                    let documents = story_documents(project);
                    if !documents.is_empty() {
                        ui.label(RichText::new(tr("Story Documents")).strong());
                        for document in documents {
                            ui.push_id(document.id, |ui| {
                                filter_checkbox(ui, &mut self.filters.records, document.id, &document.title);
                            });
                        }
                        ui.separator();
                    }
                    for field in &timeline.fields {
                        ui.separator();
                        ui.label(RichText::new(&field.name).strong());
                        let mut values: Vec<_> = timeline
                            .scenes
                            .iter()
                            .filter_map(|scene| scene.attributes.get(&field.id))
                            .filter(|value| !value.is_empty())
                            .map(String::as_str)
                            .collect();
                        values.sort_unstable();
                        values.dedup();
                        for value in std::iter::once("").chain(values) {
                            filter_checkbox(
                                ui,
                                &mut self.filters.attributes,
                                (field.id, value.to_owned()),
                                if value.is_empty() { "(Blank)" } else { value },
                            );
                        }
                    }
                });
        });
    }

    fn cell(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        timeline: &Timeline,
        unit: &Unit,
        line: &Plotline,
        command: &mut Option<Command>,
    ) -> Vec<CardAnchor> {
        ui.push_id((unit.id, line.id), |ui| {
            ui.vertical(|ui| {
                ui.set_width(self.zoom.width());
                let cards = timeline
                    .stack(unit.id, line.id)
                    .map(|scene| self.card(ui, project, timeline, line, scene, command))
                    .collect();
                let add = add_scene_button(ui, self.zoom.width());
                if add.clicked() {
                    self.edit_scene(Scene::new(unit.id, line.id));
                }
                let viewport = ui.ctx().viewport_id();
                if add
                    .dnd_hover_payload::<SceneDrag>()
                    .is_some_and(|drag| drag.viewport == viewport)
                {
                    ui.painter().hline(
                        add.rect.x_range(),
                        add.rect.top(),
                        (2.0, ui.visuals().selection.stroke.color),
                    );
                    if let Some(drag) = add.dnd_release_payload::<SceneDrag>() {
                        *command = Some(Command::Move((
                            drag.id,
                            unit.id,
                            line.id,
                            DropPosition::End,
                        )));
                    }
                }
                cards
            })
            .inner
        })
        .inner
    }

    fn card(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        timeline: &Timeline,
        line: &Plotline,
        scene: &Scene,
        command: &mut Option<Command>,
    ) -> CardAnchor {
        let query = self.search.trim().to_lowercase();
        let title = scene_title(project, scene);
        let synopsis = scene_synopsis(project, scene);
        let matches_text = query.is_empty()
            || title.to_lowercase().contains(&query)
            || synopsis.to_lowercase().contains(&query);
        let matched = matches_text && self.filters.matches(scene, line);
        let selected = self.selected == Some(scene.id);
        let title = if matched {
            RichText::new(title)
        } else {
            RichText::new(title).weak()
        };
        let height = match self.zoom {
            Zoom::Compact => 28.0,
            Zoom::Standard => 40.0,
            Zoom::Large => 53.0,
        };
        let response = ui
            .push_id(scene.id, |ui| {
                ui.add_sized(
                    [self.zoom.width(), height],
                    egui::Button::new(title)
                        .truncate()
                        .selected(selected)
                        .sense(Sense::click_and_drag()),
                )
            })
            .inner;
        let stripe = color(scene.color.unwrap_or(line.color));
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                response.rect.left_top() + vec2(2.0, 3.0),
                vec2(3.0, response.rect.height() - 6.0),
            ),
            1.0,
            if matched {
                stripe
            } else {
                stripe.gamma_multiply(0.3)
            },
        );
        if self.reveal == Some(scene.id) {
            response.request_focus();
            response.scroll_to_me(None);
            self.reveal = None;
        }
        if response.clicked() || response.secondary_clicked() {
            response.request_focus();
        }
        if response.clicked() || response.secondary_clicked() || response.gained_focus() {
            self.selected = Some(scene.id);
        }
        response.context_menu(|ui| self.scene_actions(ui, timeline, project, scene, command, false));
        let menu_open = response.context_menu_opened();
        if !menu_open
            && (response.double_clicked()
                || (response.has_focus()
                    && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter))))
        {
            self.edit_linked_scene(project, scene);
        }
        if !synopsis.is_empty() {
            crate::toolbar_icons::describe(&response, synopsis);
            response.clone().on_hover_text(synopsis);
        }
        let viewport = ui.ctx().viewport_id();
        response.dnd_set_drag_payload(SceneDrag {
            id: scene.id,
            viewport,
        });
        if response
            .dnd_hover_payload::<SceneDrag>()
            .is_some_and(|drag| drag.viewport == viewport && drag.id != scene.id)
        {
            let after = ui
                .input(|input| input.pointer.interact_pos())
                .is_some_and(|pointer| pointer.y >= response.rect.center().y);
            let (y, position) = if after {
                (response.rect.bottom(), DropPosition::After(scene.id))
            } else {
                (response.rect.top(), DropPosition::Before(scene.id))
            };
            ui.painter().hline(
                response.rect.x_range(),
                y,
                (2.0, ui.visuals().selection.stroke.color),
            );
            if let Some(drag) = response.dnd_release_payload::<SceneDrag>() {
                *command = Some(Command::Move((drag.id, scene.unit, line.id, position)));
            }
        }
        if response.has_focus() && self.dialog.is_none() && !menu_open {
            let movement = ui.input_mut(|input| {
                if input.consume_key(Modifiers::SHIFT, Key::ArrowUp) {
                    Some(Movement::Stack(-1))
                } else if input.consume_key(Modifiers::SHIFT, Key::ArrowDown) {
                    Some(Movement::Stack(1))
                } else if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                    Some(if self.vertical {
                        Movement::Line(-1)
                    } else {
                        Movement::Unit(-1)
                    })
                } else if input.consume_key(Modifiers::NONE, Key::ArrowRight) {
                    Some(if self.vertical {
                        Movement::Line(1)
                    } else {
                        Movement::Unit(1)
                    })
                } else if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    Some(if self.vertical {
                        Movement::Unit(-1)
                    } else {
                        Movement::Line(-1)
                    })
                } else if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    Some(if self.vertical {
                        Movement::Unit(1)
                    } else {
                        Movement::Line(1)
                    })
                } else {
                    None
                }
            });
            if let Some(destination) =
                movement.and_then(|movement| movement.destination(timeline, scene))
            {
                *command = Some(Command::Move(destination));
            }
            if ui
                .input_mut(|input| input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z))
            {
                *command = Some(Command::Redo);
            } else if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Z)) {
                *command = Some(Command::Undo);
            }
        }
        (response.rect, scene.color.unwrap_or(line.color))
    }

    fn draw_dialog(&mut self, ctx: &egui::Context, project: &Project) -> Option<DialogResult> {
        let timeline = project.planning_timeline(self.scope)?;
        let dialog = self.dialog.as_mut()?;
        let focus_scene_title = std::mem::take(&mut self.focus_scene_title);
        let change_placement = self.page != Page::Outline;
        let response = planning_modal(ctx, Id::new("story plan dialog"), |ui| match dialog {
            Dialog::Scene(scene) => scene_dialog(
                ui,
                timeline,
                project,
                scene,
                focus_scene_title,
                change_placement,
            ),
            Dialog::Structure(draft) => structure_dialog(ui, draft),
            Dialog::Delete(id) => {
                ui.heading("Remove Scene?");
                if let Some(scene) = timeline.scene(*id) {
                    ui.label(format!(
                        "Remove “{}” from the timeline?",
                        scene_title(project, scene)
                    ));
                    if scene.manuscript.is_some_and(|id| {
                        project.owns_timeline_document(id)
                            && project.scene_document_placement_count(id) == 1
                    }) {
                        ui.label("Its document will move to Binder Trash.");
                    }
                }
                ui.label("You can undo this change.");
                dialog_buttons(ui, true, "Remove Scene")
            }
        });
        let (cancel, save) = response.inner;
        if save {
            return Some(match self.dialog.take().expect("active dialog") {
                Dialog::Scene(mut scene) => {
                    scene.title = scene.title.trim().to_owned();
                    scene.attributes.retain(|_, value| !value.is_empty());
                    DialogResult::SaveScene(scene)
                }
                Dialog::Structure(draft) => DialogResult::Timeline(*draft),
                Dialog::Delete(id) => DialogResult::DeleteScene(id),
            });
        }
        if cancel || response.should_close() {
            self.dialog = None;
        }
        None
    }
}

#[derive(Clone, Copy)]
enum Movement {
    Unit(isize),
    Line(isize),
    Stack(isize),
}

impl Movement {
    const ALL: [(&'static str, Self); 6] = [
        ("Previous Heading", Self::Unit(-1)),
        ("Next Heading", Self::Unit(1)),
        ("Previous Plotline", Self::Line(-1)),
        ("Next Plotline", Self::Line(1)),
        ("Earlier in Stack", Self::Stack(-1)),
        ("Later in Stack", Self::Stack(1)),
    ];

    fn destination(self, timeline: &Timeline, scene: &Scene) -> Option<Move> {
        let Scene {
            id, unit, plotline, ..
        } = *scene;
        match self {
            Self::Unit(offset) => {
                let index = timeline
                    .units
                    .iter()
                    .position(|candidate| candidate.id == unit)?;
                let target = timeline.units.get(index.checked_add_signed(offset)?)?;
                Some((id, target.id, plotline, DropPosition::End))
            }
            Self::Line(offset) => {
                let index = timeline
                    .plotlines
                    .iter()
                    .position(|candidate| candidate.id == plotline)?;
                let target = timeline.plotlines.get(index.checked_add_signed(offset)?)?;
                Some((id, unit, target.id, DropPosition::End))
            }
            Self::Stack(offset) => {
                let stack: Vec<_> = timeline.stack(unit, plotline).collect();
                let index = stack.iter().position(|candidate| candidate.id == id)?;
                let target = stack.get(index.checked_add_signed(offset)?)?;
                let position = if offset < 0 {
                    DropPosition::Before(target.id)
                } else {
                    DropPosition::After(target.id)
                };
                Some((id, unit, plotline, position))
            }
        }
    }
}

fn color(color: PlanColor) -> Color32 {
    let [r, g, b] = match color {
        PlanColor::Slate => [106, 123, 149],
        PlanColor::Teal => [45, 149, 149],
        PlanColor::Moss => [97, 143, 83],
        PlanColor::Ochre => [185, 129, 37],
        PlanColor::Plum => [148, 102, 164],
        PlanColor::Rose => [185, 92, 109],
    };
    Color32::from_rgb(r, g, b)
}

fn add_scene_button(ui: &mut egui::Ui, width: f32) -> egui::Response {
    hover_add_button(ui, vec2(width, 24.0), "Scene", "+ Scene")
}

fn add_button_content_size(ui: &egui::Ui, label: &str) -> egui::Vec2 {
    let icon_size = egui::Vec2::splat(16.0);
    if label.is_empty() {
        return icon_size;
    }
    let text = ui.painter().layout_no_wrap(
        label.to_owned(),
        egui::TextStyle::Button.resolve(ui.style()),
        Color32::PLACEHOLDER,
    );
    vec2(
        icon_size.x + 4.0 + text.size().x,
        icon_size.y.max(text.size().y),
    )
}

fn hover_add_button(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    label: &str,
    accessible_label: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), accessible_label)
    });
    let hovered =
        response.contains_pointer() && ui.input(|input| input.pointer.hover_pos().is_some());
    if hovered || response.has_focus() {
        let style = ui.style().interact(&response);
        ui.painter()
            .rect_filled(rect, style.corner_radius, style.weak_bg_fill);
        let tint = style.text_color();
        let left = rect.center().x - add_button_content_size(ui, label).x * 0.5;
        ToolbarIcon::Plus.paint_at(ui, egui::pos2(left + 8.0, rect.center().y), tint);
        if !label.is_empty() {
            ui.painter().text(
                egui::pos2(left + 20.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::TextStyle::Button.resolve(ui.style()),
                tint,
            );
        }
    }
    response
}

fn connect_cards(
    connections: &mut Vec<egui::Shape>,
    previous: &[CardAnchor],
    current: &[CardAnchor],
    vertical: bool,
) {
    for &(from, from_color) in previous {
        for &(to, to_color) in current {
            if from_color == to_color {
                let endpoints = if vertical {
                    [from.center_bottom(), to.center_top()]
                } else {
                    [from.right_center(), to.left_center()]
                };
                connections.push(egui::Shape::line_segment(
                    endpoints,
                    (1.0, color(from_color)),
                ));
            }
        }
    }
}

pub(crate) fn filter_checkbox<T: PartialEq>(ui: &mut egui::Ui, choices: &mut Vec<T>, value: T, label: &str) {
    let mut checked = choices.contains(&value);
    if ui.checkbox(&mut checked, label).changed() {
        if checked {
            choices.push(value);
        } else {
            choices.retain(|choice| choice != &value);
        }
    }
}

pub(crate) fn manuscript(project: &Project, id: Uuid) -> Option<&Item> {
    project.scene_document(id)
}

fn story_document(project: &Project, id: Uuid) -> Option<&Item> {
    project.get(id).filter(|item| {
        item.metadata.story_type.is_some() && !project.item_is_trashed(id)
    })
}

fn story_documents(project: &Project) -> Vec<&Item> {
    walk(&project.items).into_iter().filter(|item| {
        item.metadata.story_type.is_some() && !project.item_is_trashed(item.id)
    }).collect()
}

fn scene_story_documents(ui: &mut egui::Ui, project: &Project, links: &mut Vec<Uuid>) {
    let documents = story_documents(project);
    if links.is_empty() && documents.is_empty() {
        return;
    }
    ui.separator();
    ui.menu_button(format!("{} ({})", tr("Story Documents"), links.len()), |ui| {
        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
            for document in documents {
                ui.push_id(document.id, |ui| filter_checkbox(ui, links, document.id, &document.title));
            }
            if links.iter().any(|id| story_document(project, *id).is_none())
                && ui.button(tr("Remove Unavailable Links")).clicked()
            {
                links.retain(|id| story_document(project, *id).is_some());
                ui.close();
            }
        });
    });
}

fn color_picker(ui: &mut egui::Ui, id: impl std::hash::Hash, value: &mut PlanColor) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(value.name())
        .show_ui(ui, |ui| {
            for choice in PlanColor::ALL {
                ui.selectable_value(value, choice, choice.name());
            }
        });
}

fn planning_modal<T>(
    ctx: &egui::Context,
    id: Id,
    contents: impl FnOnce(&mut egui::Ui) -> T,
) -> egui::ModalResponse<T> {
    let frame = egui::Frame::popup(&ctx.global_style());
    let max_size =
        (ctx.content_rect().size() * 0.9 - frame.total_margin().sum()).max(vec2(1.0, 1.0));
    egui::Modal::new(id).frame(frame).show(ctx, |ui| {
        ui.set_max_size(max_size);
        egui::ScrollArea::both()
            .min_scrolled_width(0.0)
            .min_scrolled_height(0.0)
            .show(ui, |ui| {
                let width = ui.available_width().min(580.0);
                ui.set_width(width);
                contents(ui)
            })
            .inner
    })
}

fn dialog_buttons(ui: &mut egui::Ui, valid: bool, save: &str) -> (bool, bool) {
    ui.separator();
    ui.horizontal(|ui| {
        let cancel = ui.button("Cancel").clicked();
        let save = ui.add_enabled(valid, egui::Button::new(save)).clicked();
        (cancel, save)
    })
    .inner
}

fn scene_dialog(
    ui: &mut egui::Ui,
    timeline: &Timeline,
    project: &Project,
    scene: &mut Scene,
    focus_scene_title: bool,
    change_placement: bool,
) -> (bool, bool) {
    let existing = timeline.scene(scene.id).is_some();
    ui.heading(if existing { "Edit Scene" } else { "New Scene" });
    if !existing {
        ui.label("Binder Document");
        let selection = scene.manuscript.and_then(|id| manuscript(project, id));
        egui::ComboBox::from_id_salt("scene manuscript")
            .selected_text(selection.map_or("Create New Document", |item| &item.title))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut scene.manuscript, None, "Create New Document");
                ui.separator();
                for root in project.items.iter().filter(|root| root.kind != Kind::Trash) {
                    for item in walk(&root.children)
                        .into_iter()
                        .filter(|item| item.kind == Kind::Text)
                    {
                        let label = ancestor_path(project, item.id)
                            .into_iter()
                            .flatten()
                            .filter_map(|id| project.get(id))
                            .chain(std::iter::once(item))
                            .map(|part| part.title.as_str())
                            .collect::<Vec<_>>()
                            .join(" / ");
                        ui.push_id(item.id, |ui| {
                            ui.selectable_value(&mut scene.manuscript, Some(item.id), label);
                        });
                    }
                }
            });
    }
    let linked = scene.manuscript.and_then(|id| manuscript(project, id));
    let edit_document = scene.manuscript.is_none() || (existing && linked.is_some());
    if edit_document {
        ui.label("Title");
        let title_edit =
            ui.add(egui::TextEdit::singleline(&mut scene.title).desired_width(f32::INFINITY));
        if focus_scene_title {
            title_edit.request_focus();
        }
        ui.label("Synopsis");
        ui.add(
            egui::TextEdit::multiline(&mut scene.description)
                .desired_width(f32::INFINITY)
                .desired_rows(3),
        );
    } else if let Some(item) = linked {
        ui.strong(&item.title);
        if let Some(synopsis) = &item.synopsis {
            ui.label(synopsis);
        }
    } else {
        ui.weak("Linked document unavailable");
    }
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(change_placement, |ui| {
            let current = timeline.units.iter().position(|unit| unit.id == scene.unit);
            egui::ComboBox::from_id_salt("scene unit")
                .selected_text(
                    current
                        .map(|index| timeline.unit_title(index))
                        .unwrap_or_default(),
                )
                .show_ui(ui, |ui| {
                    for (index, unit) in timeline.units.iter().enumerate() {
                        ui.selectable_value(&mut scene.unit, unit.id, timeline.unit_title(index));
                    }
                });
            let current = timeline
                .plotlines
                .iter()
                .find(|line| line.id == scene.plotline);
            egui::ComboBox::from_id_salt("scene plotline")
                .selected_text(current.map_or("", |line| &line.title))
                .show_ui(ui, |ui| {
                    for line in &timeline.plotlines {
                        ui.selectable_value(&mut scene.plotline, line.id, &line.title);
                    }
                });
        });
        egui::ComboBox::from_id_salt("scene color")
            .selected_text(scene.color.map_or("Plotline Color", PlanColor::name))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut scene.color, None, "Plotline Color");
                for choice in PlanColor::ALL {
                    ui.selectable_value(&mut scene.color, Some(choice), choice.name());
                }
            });
    });
    for field in &timeline.fields {
        ui.label(&field.name);
        let text = scene.attributes.entry(field.id).or_default();
        if field.paragraph {
            ui.add(
                egui::TextEdit::multiline(text)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
        } else {
            ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY));
        }
    }
    scene_story_documents(ui, project, &mut scene.reference_documents);
    dialog_buttons(
        ui,
        if edit_document {
            !scene.title.trim().is_empty()
        } else {
            existing || linked.is_some()
        },
        "Save Scene",
    )
}

fn structure_dialog(ui: &mut egui::Ui, timeline: &mut Timeline) -> (bool, bool) {
    ui.heading("Timeline Structure");
    ui.horizontal(|ui| {
        ui.label("Heading label");
        ui.text_edit_singleline(&mut timeline.unit_label);
    });
    ui.separator();
    ui.label(RichText::new("Headings").strong());
    let used_units: std::collections::HashSet<_> =
        timeline.scenes.iter().map(|scene| scene.unit).collect();
    let count = timeline.units.len();
    let mut edit = None;
    for (index, unit) in timeline.units.iter_mut().enumerate() {
        ui.push_id(unit.id, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut unit.title).hint_text(format!(
                        "{} {}",
                        timeline.unit_label,
                        index + 1
                    )),
                );
                edit = row_controls(ui, index, count, used_units.contains(&unit.id), "heading")
                    .or(edit);
            })
        });
    }
    if let Some((from, target)) = edit.take() {
        update_row(&mut timeline.units, from, target);
    }
    if ui.button("Add Heading").clicked() {
        timeline.units.push(Unit::default());
    }
    ui.separator();
    ui.label(RichText::new("Plotlines").strong());
    let used_lines: std::collections::HashSet<_> =
        timeline.scenes.iter().map(|scene| scene.plotline).collect();
    let count = timeline.plotlines.len();
    for (index, line) in timeline.plotlines.iter_mut().enumerate() {
        ui.push_id(line.id, |ui| {
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut line.title);
                color_picker(ui, line.id, &mut line.color);
                edit = row_controls(ui, index, count, used_lines.contains(&line.id), "plotline")
                    .or(edit);
            })
        });
    }
    if let Some((from, target)) = edit.take() {
        update_row(&mut timeline.plotlines, from, target);
    }
    if ui.button("Add Plotline").clicked() {
        Heading::Plotline.insert(timeline, timeline.plotlines.len());
    }
    ui.separator();
    ui.label(RichText::new("Scene Attributes").strong());
    let mut remove = None;
    for field in &mut timeline.fields {
        ui.push_id(field.id, |ui| {
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut field.name);
                ui.toggle_value(&mut field.paragraph, "Paragraph");
                if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                    remove = Some(field.id);
                }
            })
        });
    }
    if let Some(id) = remove {
        timeline.fields.retain(|field| field.id != id);
        for scene in &mut timeline.scenes {
            scene.attributes.remove(&id);
        }
    }
    if ui.button("Add Attribute").clicked() {
        timeline.fields.push(SceneField {
            id: Uuid::new_v4(),
            name: String::new(),
            paragraph: false,
        });
    }
    let valid = timeline.validate().is_ok();
    if !valid {
        ui.weak("Enter a heading label, plotline names and unique attribute names.");
    }
    dialog_buttons(ui, valid, "Apply Structure")
}

fn row_controls(
    ui: &mut egui::Ui,
    index: usize,
    count: usize,
    contains_scenes: bool,
    kind: &str,
) -> Option<(usize, Option<usize>)> {
    let up = ToolbarIcon::MoveUp.action(ui, "Move Up", index > 0);
    let down = ToolbarIcon::MoveDown.action(ui, "Move Down", index + 1 < count);
    let reason = match (count <= 1, contains_scenes) {
        (true, true) => format!("Add another {kind}, then move the scenes out of this one."),
        (true, false) => format!("Keep at least one {kind} on the timeline."),
        (false, true) => format!("Move the scenes out of this {kind} before removing it."),
        (false, false) => String::new(),
    };
    let trash =
        ToolbarIcon::Trash.action_with_disabled_reason(ui, "Remove", reason.is_empty(), &reason);
    if up.clicked() {
        Some((index, index.checked_sub(1)))
    } else if down.clicked() {
        Some((index, Some(index + 1)))
    } else {
        trash.clicked().then_some((index, None))
    }
}

fn update_row<T>(rows: &mut Vec<T>, from: usize, target: Option<usize>) {
    if let Some(target) = target {
        rows.swap(from, target);
    } else {
        rows.remove(from);
    }
}

#[cfg(test)]
mod tests;
