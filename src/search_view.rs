use crate::ToolbarIcon;
use crate::ui_language::tr;
use eframe::egui::{self, Id, Key, TextEdit};
use scribbler::{
    organization::CollectionKind,
    project::{DocumentNote, Item, Kind, Project, Snapshot},
    project_search::{
        ProjectReplacement, ReplaceField, ReplaceMode, ReplaceOptions, SearchField, SearchMatch,
        SearchOptions, SearchOrder, SearchResult, SearchScope, arrange_search_results,
        ancestor_path, literal_body_match, ordinary_query, search_results, search_with_selection,
    },
};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct SearchView {
    pub(super) query: String,
    pub(super) options: SearchOptions,
    applied_query: String,
    applied_options: SearchOptions,
    members: HashMap<Uuid, Option<usize>>,
    selection: Vec<Uuid>,
    pub(super) result_focus: Option<Id>,
    pub(super) replacement: ProjectReplaceView,
    collection_name: Option<CollectionNamePrompt>,
}

struct CollectionNamePrompt {
    name: String,
    kind: CollectionKind,
    select_name: bool,
}

pub(super) fn search_field_id() -> Id {
    Id::new("project search")
}

fn collection_name_suggestion(query: &str, find_duplicates: bool) -> &str {
    match (query, find_duplicates) {
        ("*", true) => "Duplicates",
        ("*", false) => "New Collection",
        _ => query,
    }
}

#[derive(Default)]
pub(super) struct SearchControls {
    pub(super) submit: bool,
    pub(super) reset: bool,
    pub(super) binder: bool,
    pub(super) field_selected: bool,
}

pub(super) enum SearchAction {
    Open(Uuid),
    Reveal(Uuid),
}

impl SearchView {
    pub(super) fn active(&self) -> bool {
        if matches!(
            self.options.mode,
            SearchMatch::AnyWord | SearchMatch::AllWords | SearchMatch::Regex
        ) {
            !self.query.is_empty()
        } else {
            !self.query.trim().is_empty()
        }
    }

    pub(super) fn result_query(&self) -> &str {
        &self.query
    }

    fn arranged_members<'a>(&self, project: &'a Project) -> Vec<SearchResult<'a>> {
        if self.members.is_empty() {
            return Vec::new();
        }
        let order = self.options.order;
        let mut results: Vec<_> = crate::walk(&project.items)
            .into_iter()
            .filter_map(|item| {
                let group = *self.members.get(&item.id)?;
                Some(SearchResult {
                    item,
                    group: if order == SearchOrder::Binder {
                        group
                    } else {
                        None
                    },
                })
            })
            .collect();
        arrange_search_results(&mut results, order);
        results
    }

    pub(super) fn member_ids(&self, project: &Project) -> Vec<Uuid> {
        self.arranged_members(project)
            .into_iter()
            .map(|result| result.item.id)
            .collect()
    }

    pub(super) fn fresh_member_ids(
        &self,
        project: &Project,
        query: &str,
        options: SearchOptions,
    ) -> Vec<Uuid> {
        search_with_selection(project, query, options, &self.selection)
            .into_iter()
            .map(|item| item.id)
            .collect()
    }

    pub(super) fn query_changed(&self) -> bool {
        self.query != self.applied_query
    }

    pub(super) fn options_changed(&self) -> bool {
        self.options != self.applied_options
    }

    pub(super) fn compile_mode_changed(&self) -> bool {
        self.options.compile_mode != self.applied_options.compile_mode
    }

    pub(super) fn update(&mut self, project: &Project, binder_selection: &[Uuid], force: bool) {
        let previous_criteria = SearchOptions {
            order: self.options.order,
            ..self.applied_options.clone()
        };
        if force || self.query_changed() || self.options != previous_criteria {
            self.selection = binder_selection.to_vec();
            let binder_order = SearchOptions {
                order: SearchOrder::Binder,
                ..self.options.clone()
            };
            self.members =
                search_results(project, self.result_query(), binder_order, &self.selection)
                    .into_iter()
                    .map(|result| (result.item.id, result.group))
                    .collect();
        }
        self.applied_query.clone_from(&self.query);
        self.applied_options.clone_from(&self.options);
    }

    pub(super) fn controls(
        &mut self,
        ui: &mut egui::Ui,
        show_results: bool,
        project: &Project,
    ) -> SearchControls {
        let field_id = search_field_id();
        crate::find_view::search_field(ui, field_id, &self.query);
        let fields = search_in_fields(project);
        let scope = search_in_scope(&self.options, &fields);
        let hint = if self.options.fields().next() == Some(SearchField::All)
            && self.options.mode == SearchMatch::AnyWord
        {
            tr("All (Any Word)").to_owned()
        } else {
            tr("Search in {scope}").replace("{scope}", scope)
        };
        let mut changes = SearchControls::default();
        let response = ui.horizontal(|ui| {
            let options = if super::toolbar_uses_native_menus(ui.ctx()) {
                ToolbarIcon::Settings.action(ui, "Search Options", true)
            } else {
                ui.button(tr("Search Options"))
            };
            let (save, prefix) = egui::Popup::menu(&options)
                .show(|ui| {
                    let prefix = ui
                        .menu_button(tr("Search Dates"), date_search_menu)
                        .inner
                        .flatten();
                    let save = self.search_options(ui, project, &fields, &mut changes);
                    (save, prefix)
                })
                .map_or((false, None), |menu| menu.inner);
            if let Some(prefix) = prefix {
                self.query = prefix.to_owned();
            }
            let mut field = TextEdit::singleline(&mut self.query)
                .hint_text(hint)
                .id(field_id)
                .show(ui);
            if prefix.is_some() {
                field.response.request_focus();
                field
                    .state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(
                        egui::text::CCursor::new(self.query.chars().count()),
                    )));
                field.state.store(ui.ctx(), field_id);
            }
            (field.response, save)
        });
        let (response, save) = response.inner;
        if response.has_focus() && ui.input(|input| input.key_pressed(Key::Escape)) {
            self.query.clear();
        }

        changes.submit = (response.has_focus() || response.lost_focus())
            && ui.input(|input| input.key_pressed(Key::Enter));
        if self.active() || show_results {
            changes.binder = ui.button(tr("Return to Binder")).clicked();
        }
        if save {
            self.request_collection_name(crate::beep);
        }
        changes
    }

    fn search_options(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        fields: &[(SearchField, &str)],
        changes: &mut SearchControls,
    ) -> bool {
        use SearchMatch::*;
        use SearchScope::*;
        let draft_label = project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)
            .map_or_else(
                || tr("Draft Only").to_owned(),
                |item| tr("{name} Only").replace("{name}", &item.title),
            );
        let previous_scope = self.options.scope;
        choice(
            ui,
            "Scope",
            &mut self.options.scope,
            &[
                (Project, tr("Project")),
                (Draft, &draft_label),
                (Research, tr("Research")),
                (Trash, tr("Trash")),
            ],
        );
        if self.options.scope != previous_scope && self.options.scope == Draft {
            self.options.selected_only = false;
        }
        changes.field_selected = search_in_menu(ui, &mut self.options, fields);
        choice(
            ui,
            "Match",
            &mut self.options.mode,
            &[
                (Contains, tr("Contains")),
                (ExactPhrase, tr("Exact Phrase")),
                (WholeWords, tr("Whole Word")),
                (AllWords, tr("All words")),
                (AnyWord, tr("Any word")),
                (Exact, tr("Exact field")),
                (Regex, tr("RegEx")),
            ],
        );
        ToolbarIcon::CaseSensitive.checkbox(ui, &mut self.options.case_sensitive, tr("Case Sensitive"));
        ui.checkbox(&mut self.options.ignore_diacritics, tr("Ignore Diacritics"));
        let mut included = self.options.compile_mode.searches_included();
        let mut excluded = self.options.compile_mode.searches_excluded();
        if ui
            .checkbox(&mut included, tr("Search “Included” Documents"))
            .changed()
        {
            self.options.compile_mode.toggle_included();
        }
        if ui
            .checkbox(&mut excluded, tr("Search “Excluded” Documents"))
            .changed()
        {
            self.options.compile_mode.toggle_excluded();
        }
        if ui
            .checkbox(&mut self.options.selected_only, tr("Binder Selection Only"))
            .changed()
            && self.options.selected_only
        {
            self.options.scope = Project;
        }
        ui.add_enabled(
            self.options.scope != Draft,
            egui::Checkbox::new(&mut self.options.exclude_trash, tr("Exclude Trash Documents")),
        );
        ui.checkbox(
            &mut self.options.exclude_templates,
            tr("Exclude Template Documents"),
        );
        ui.checkbox(&mut self.options.invert_results, tr("Invert Results"));
        ui.separator();
        ui.checkbox(&mut self.options.find_duplicates, tr("Find Duplicates"));
        if ui.button(tr("Reset Search Options")).clicked() {
            changes.reset = true;
            ui.close();
        }
        ui.separator();
        if ui
            .add_enabled(
                self.can_save_collection(),
                egui::Button::new(tr("Save Search as Collection…")),
            )
            .clicked()
        {
            ui.close();
            return true;
        }
        false
    }

    pub(super) fn result_order(&mut self, ui: &mut egui::Ui) {
        use SearchOrder::*;
        choice(
            ui,
            "Order",
            &mut self.options.order,
            &[
                (Binder, tr("Binder Order")),
                (TitleAscending, tr("Title A–Z")),
                (TitleDescending, tr("Title Z–A")),
                (DateCreatedAscending, tr("Date Created, oldest first")),
                (DateCreatedDescending, tr("Date Created, newest first")),
            ],
        );
    }

    fn can_save_collection(&self) -> bool {
        !self.query.is_empty() && !self.options.selected_only
    }

    fn request_collection_name(&mut self, beep: impl FnOnce()) {
        if self.query.is_empty() {
            beep();
            return;
        }
        if self.options.selected_only {
            return;
        }
        self.collection_name = Some(CollectionNamePrompt {
            name: collection_name_suggestion(&self.query, self.options.find_duplicates).to_owned(),
            kind: CollectionKind::search_with_options(self.query.clone(), self.options.clone()),
            select_name: true,
        });
    }

    pub(super) fn name_collection_from_hits(&mut self, items: Vec<Uuid>) {
        self.collection_name = Some(CollectionNamePrompt {
            name: "New Collection".into(),
            kind: CollectionKind::Standard { items },
            select_name: true,
        });
    }

    pub(super) fn restore_saved_search(&mut self, query: String, options: SearchOptions) {
        self.query = query;
        self.options = options;
        if self.options.selected_only {
            self.options.scope = SearchScope::Project;
        }
    }

    pub(super) fn results(
        &self,
        ui: &mut egui::Ui,
        project: &Project,
        selected: Option<Uuid>,
        focus_targets: &mut crate::navigation_focus::FocusTargets,
    ) -> Option<SearchAction> {
        let results = self.arranged_members(project);
        let count = results.len();
        ui.label(format!(
            "{count} {}",
            tr(if count == 1 { "result" } else { "results" })
        ));
        let mut action = None;
        for group in results.chunk_by(|first, next| first.group == next.group) {
            let mut frame = egui::Frame::new();
            if group[0].group.is_some_and(|index| index % 2 == 1) {
                frame = frame.fill(ui.visuals().faint_bg_color);
            }
            frame.show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                for result in group {
                    let item = result.item;
                    ui.push_id(item.id, |ui| {
                        let row = ui.selectable_label(selected == Some(item.id), &item.title);
                        focus_targets.sidebar(&row, selected == Some(item.id));
                        if row.clicked() {
                            action = Some(SearchAction::Open(item.id));
                        }
                        if row.double_clicked() {
                            action = Some(SearchAction::Reveal(item.id));
                        }
                        row.context_menu(|ui| {
                            if ui.button("Reveal in Binder").clicked() {
                                action = Some(SearchAction::Reveal(item.id));
                                ui.close();
                            }
                        });
                    });
                }
            });
        }
        action
    }
}

impl crate::Workspace {
    pub(super) fn saved_search_name_dialog(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &mut self.search.collection_name else {
            return;
        };
        let name_id = Id::new("saved search collection name");
        let modal = egui::Modal::new(name_id.with("dialog")).show(ctx, |ui| {
            ui.heading(match prompt.kind {
                CollectionKind::Search { .. } => "Save Search as Collection",
                CollectionKind::Standard { .. } => "New Collection from Selected Results",
            });
            let label = ui.label("Collection name");
            let mut field = TextEdit::singleline(&mut prompt.name).id(name_id).show(ui);
            let response = field.response.response.labelled_by(label.id);
            if std::mem::take(&mut prompt.select_name) {
                response.request_focus();
                field
                    .state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(prompt.name.chars().count()),
                    )));
                field.state.store(ctx, name_id);
            }
            let enter = response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            ui.horizontal(|ui| {
                let cancel = ui.button(tr("Cancel")).clicked();
                let accept = ui.button("OK").clicked() || enter;
                (accept, cancel)
            })
            .inner
        });
        let (accept, cancel) = modal.inner;
        if cancel || modal.should_close() {
            self.search.collection_name = None;
            ctx.memory_mut(|memory| memory.request_focus(search_field_id()));
        } else if accept && !self.accept_saved_search_name(crate::beep) {
            ctx.memory_mut(|memory| memory.request_focus(name_id));
        }
    }

    pub(super) fn accept_saved_search_name(&mut self, beep: impl FnOnce()) -> bool {
        let Some(prompt) = &self.search.collection_name else {
            return false;
        };
        if prompt.name.is_empty() {
            beep();
            return false;
        }
        let prompt = self.search.collection_name.take().unwrap();
        let saved_search = matches!(prompt.kind, CollectionKind::Search { .. });
        let id = self
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .create_collection(prompt.name, prompt.kind);
        self.status = if saved_search {
            self.activate_saved_search(id);
            "Search collection saved."
        } else {
            "Collection created from selected results."
        }.into();
        self.edited();
        true
    }

    pub(super) fn open_project_search_result(
        &mut self,
        ctx: &egui::Context,
        id: Uuid,
    ) -> Option<Id> {
        self.project.get(id)?;
        let destination = self.open_automatic_editor_item(id, self.active_secondary, None)?;
        let item = self.project.get(id)?;
        let editor_id = Id::new(("body", id, destination));
        let options = &self.search.options;
        let query = ordinary_query(self.search.result_query());
        // A plain single Any Word term uses the same substring match as Contains.
        // Document Find has no equivalent for a word query with operators.
        let term = query.trim();
        let literal_options = (options.mode == SearchMatch::AnyWord
            && !options.ignore_diacritics
            && !term.is_empty()
            && term != "*"
            && !term.starts_with('-')
            && !term.contains(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '"')))
        .then(|| SearchOptions {
            mode: SearchMatch::Contains,
            ..options.clone()
        });
        let options = literal_options.as_ref().unwrap_or(options);
        match options.mode {
            _ if query.is_empty() || query == "*" || options.invert_results => None,
            SearchMatch::Regex => {
                if options.includes_text() {
                    self.find.select_project_match(
                        ctx,
                        editor_id,
                        &item.text,
                        query,
                        options.case_sensitive,
                    );
                }
                None
            }
            SearchMatch::Contains
            | SearchMatch::ExactPhrase
            | SearchMatch::WholeWords
            | SearchMatch::Exact => {
                self.find.seed_project_literal(
                    query.trim(),
                    options.case_sensitive,
                    options.mode == SearchMatch::WholeWords,
                );
                if item.kind != Kind::Text || (item.text.is_empty() && item.has_linked_media()) {
                    return None;
                }
                if let Some(range) = literal_body_match(item, query, options) {
                    self.find
                        .select_literal(ctx, editor_id, &item.text, range, false);
                } else {
                    crate::find_view::select_and_scroll(ctx, editor_id, &item.text, 0..0, false);
                }
                self.active_secondary = destination;
                Some(editor_id)
            }
            SearchMatch::AllWords | SearchMatch::AnyWord => None,
        }
    }
}

fn date_search_menu(ui: &mut egui::Ui) -> Option<&'static str> {
    for (label, prefix) in [
        ("Search Created Dates", "cdate:"),
        ("Search Modified Dates", "mdate:"),
    ] {
        if ui.button(tr(label)).clicked() {
            ui.close();
            return Some(prefix);
        }
    }
    None
}

fn search_in_fields(project: &Project) -> Vec<(SearchField, &str)> {
    use SearchField::*;

    [
        (TitleAndText, "Title and text"),
        (TitleSynopsisAndText, "Title, synopsis and text"),
        (All, "All"),
        (Title, "Title"),
        (Text, "Text"),
        (Synopsis, "Synopsis"),
        (Notes, "Notes"),
        (TitleAndNotes, "Title and notes"),
        (TextAndNotes, "Text and notes"),
        (Label, "Label"),
        (Status, "Status"),
        (Keywords, "Keywords"),
        (SectionType, "Section Type"),
    ]
    .into_iter()
    .map(|(field, label)| (field, tr(label)))
    .chain(
        project
            .metadata
            .fields
            .iter()
            .map(|field| (Custom(field.id), field.name.as_str())),
    )
    .collect()
}

fn search_in_scope<'a>(options: &SearchOptions, items: &[(SearchField, &'a str)]) -> &'a str {
    let mut fields = options.fields();
    let Some(first) = fields.next() else {
        return tr("All");
    };
    if let Some(second) = fields.next() {
        if [first, second]
            .into_iter()
            .chain(fields)
            .all(|field| matches!(field, SearchField::Custom(_)))
        {
            tr("Metadata")
        } else {
            tr("Multiple")
        }
    } else {
        items
            .iter()
            .find(|(field, _)| *field == first)
            .map_or(tr("All"), |(_, label)| *label)
    }
}

fn search_in_menu(
    ui: &mut egui::Ui,
    options: &mut SearchOptions,
    items: &[(SearchField, &str)],
) -> bool {
    let mut clicked = false;
    egui::ComboBox::from_label(tr("Search In"))
        .selected_text(search_in_scope(options, items))
        .show_ui(ui, |ui| {
            for &(field, label) in items {
                let selected = field != SearchField::All
                    && options.checked_fields().any(|selected| selected == field);
                if ui.selectable_label(selected, label).clicked() {
                    let toggle = ui.input(|input| input.modifiers.alt || input.modifiers.mac_cmd);
                    options.select_field(field, toggle);
                    clicked = true;
                }
            }
        });
    clicked
}

fn choice<T: Copy + PartialEq>(ui: &mut egui::Ui, label: &str, value: &mut T, items: &[(T, &str)]) {
    let current = items
        .iter()
        .find(|(item, _)| item == value)
        .map_or("", |(_, label)| *label);
    egui::ComboBox::from_label(tr(label))
        .selected_text(current)
        .show_ui(ui, |ui| {
            for &(item, label) in items {
                ui.selectable_value(value, item, label);
            }
        });
}

// Project Replace owns these fields as a batch. Binder structure and other
// metadata stay outside its history, even if the same document was moved.
#[derive(PartialEq)]
struct ReplaceContent {
    title: String,
    body: String,
    rich_text: Option<scribbler::rich_text::RichText>,
    script: Option<scribbler::scriptwriting::ScriptDocument>,
    notes: DocumentNote,
    synopsis: Option<String>,
    custom: BTreeMap<Uuid, scribbler::metadata::FieldValue>,
    snapshots: Vec<Snapshot>,
}

impl ReplaceContent {
    fn capture(item: &Item) -> Self {
        Self {
            title: item.title.clone(),
            body: item.text.clone(),
            rich_text: item.rich_text.clone(),
            script: item.script.clone(),
            notes: item.note_snapshot(),
            synopsis: item.synopsis.clone(),
            custom: item.metadata.custom.clone(),
            snapshots: item.text_snapshots.clone(),
        }
    }

    fn matches(&self, item: &Item) -> bool {
        self.title == item.title
            && self.body == item.text
            && self.rich_text == item.rich_text
            && self.script == item.script
            && self.notes == item.note_snapshot()
            && self.synopsis == item.synopsis
            && self.custom == item.metadata.custom
            && self.snapshots == item.text_snapshots
    }

    fn restore(&self, item: &mut Item) {
        item.title.clone_from(&self.title);
        if (&item.text, &item.rich_text, &item.script)
            != (&self.body, &self.rich_text, &self.script)
        {
            item.text.clone_from(&self.body);
            item.rich_text.clone_from(&self.rich_text);
            item.script.clone_from(&self.script);
            item.mark_body_modified();
        }
        if item.note_snapshot() != self.notes {
            item.restore_note(self.notes.clone());
            item.mark_notes_modified();
        }
        if item.synopsis != self.synopsis {
            item.synopsis.clone_from(&self.synopsis);
            item.mark_synopsis_modified();
        }
        item.metadata.custom.clone_from(&self.custom);
        item.text_snapshots.clone_from(&self.snapshots);
        item.mark_modified();
    }
}

pub(super) struct ReplaceHistory(Vec<(Uuid, ReplaceContent, ReplaceContent)>);

impl ReplaceHistory {
    fn new(before: &Project, after: &Project, changed: &[Uuid]) -> Self {
        Self(
            changed
                .iter()
                .filter_map(|&id| {
                    Some((
                        id,
                        ReplaceContent::capture(before.get(id)?),
                        ReplaceContent::capture(after.get(id)?),
                    ))
                })
                .collect(),
        )
    }

    pub(super) fn can_apply(&self, project: &Project, redo: bool) -> bool {
        self.0.iter().all(|(id, before, after)| {
            project
                .get(*id)
                .is_some_and(|item| (if redo { before } else { after }).matches(item))
        })
    }

    pub(super) fn apply(&self, project: &mut Project, redo: bool) -> bool {
        if !self.can_apply(project, redo) {
            return false;
        }
        for (id, before, after) in &self.0 {
            if let Some(item) = project.get_mut(*id) {
                (if redo { after } else { before }).restore(item);
            }
        }
        true
    }

    pub(super) fn documents(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.0.iter().map(|(id, _, _)| *id)
    }
}

#[derive(Default)]
pub(super) struct ProjectReplaceView {
    pub(super) open: bool,
    confirm: bool,
    query: String,
    replacement: String,
    running: Option<ProjectReplacement>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReplaceAction {
    None,
    Start,
    Cancel,
}

impl ProjectReplaceView {
    fn draw(
        &mut self,
        ctx: &egui::Context,
        options: &mut ReplaceOptions,
        selected_count: usize,
    ) -> ReplaceAction {
        if self.confirm {
            return egui::Modal::new(Id::new("confirm project replacement"))
                .show(ctx, |ui| {
                    ui.heading(tr("Replace Across Documents?"));
                    ui.label(tr("Review changes before applying them."));
                    ui.checkbox(
                        &mut options.skip_warning,
                        tr("Skip this warning in the future"),
                    );
                    ui.horizontal(|ui| {
                        if ui.button(tr("Cancel")).clicked() {
                            ReplaceAction::Cancel
                        } else if ui.button(tr("Replace")).clicked() {
                            ReplaceAction::Start
                        } else {
                            ReplaceAction::None
                        }
                    })
                    .inner
                })
                .inner;
        }
        egui::Modal::new(Id::new("project replacement"))
            .show(ctx, |ui| {
                ui.heading(tr("Project Replace"));
                let query_label = ui.label(tr("Find"));
                ui.add(TextEdit::multiline(&mut self.query).desired_rows(2))
                    .labelled_by(query_label.id);
                let replacement_label = ui.label(tr("Replace with"));
                ui.add(TextEdit::multiline(&mut self.replacement).desired_rows(2))
                    .labelled_by(replacement_label.id);
                if ui.button(tr("Swap Find and Replace")).clicked() {
                    std::mem::swap(&mut self.query, &mut self.replacement);
                }
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut options.mode, ReplaceMode::Contains, tr("Contains"));
                    ui.selectable_value(
                        &mut options.mode,
                        ReplaceMode::WholeWords,
                        tr("Whole Word"),
                    );
                    ui.add_enabled_ui(cfg!(target_os = "macos"), |ui| {
                        ui.selectable_value(
                            &mut options.mode,
                            ReplaceMode::StartsWith,
                            tr("Starts With"),
                        );
                        ui.selectable_value(
                            &mut options.mode,
                            ReplaceMode::EndsWith,
                            tr("Ends With"),
                        );
                        ui.selectable_value(
                            &mut options.mode,
                            ReplaceMode::Regex,
                            tr("Regular Expression"),
                        );
                    });
                });
                ui.horizontal(|ui| {
                    ToolbarIcon::CaseSensitive.checkbox(
                        ui,
                        &mut options.case_sensitive,
                        tr("Match case"),
                    );
                    ui.add_enabled_ui(
                        cfg!(target_os = "macos") && options.mode != ReplaceMode::Regex,
                        |ui| ui.checkbox(&mut options.ignore_diacritics, tr("Ignore diacritics")),
                    );
                });
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut options.selected_only, false, tr("Whole Project"));
                    ui.selectable_value(
                        &mut options.selected_only,
                        true,
                        tr("Selected Documents Only ({count})")
                            .replace("{count}", &selected_count.to_string()),
                    );
                });
                ui.label(tr("Fields"));
                for (field, label) in [
                    (ReplaceField::Titles, tr("Titles")),
                    (ReplaceField::Text, tr("Text")),
                    (ReplaceField::Notes, tr("Notes")),
                    (ReplaceField::Synopses, tr("Synopses")),
                    (ReplaceField::CustomMetadata, tr("Custom Metadata")),
                    (ReplaceField::Snapshots, tr("Snapshots")),
                ] {
                    let mut enabled = options.fields.contains(&field);
                    if ui.checkbox(&mut enabled, label).changed() {
                        if enabled {
                            options.fields.insert(field);
                        } else {
                            options.fields.remove(&field);
                        }
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button(tr("Close")).clicked() {
                        self.open = false;
                    }
                    let eligible = !self.query.is_empty()
                        && !options.fields.is_empty()
                        && (!options.selected_only || selected_count > 0);
                    if ui
                        .add_enabled(eligible, egui::Button::new(tr("Replace…")))
                        .clicked()
                    {
                        if options.skip_warning {
                            return ReplaceAction::Start;
                        }
                        self.confirm = true;
                    }
                    ReplaceAction::None
                })
                .inner
            })
            .inner
    }
}

impl crate::Workspace {
    pub(super) fn project_replace_dialog(&mut self, ctx: &egui::Context) {
        if !self.search.replacement.open {
            return;
        }
        let mut selected = self.selection_ids();
        if selected.is_empty() {
            selected.extend(self.selected);
        }
        let previous = self.preferences.project_replace.clone();
        let action = self.search.replacement.draw(
            ctx,
            &mut self.preferences.project_replace,
            selected.len(),
        );
        if self.preferences.project_replace != previous {
            self.persist_preferences();
        }
        let view = &mut self.search.replacement;
        match action {
            ReplaceAction::None => {}
            ReplaceAction::Cancel => view.confirm = false,
            ReplaceAction::Start => {
                view.confirm = false;
                view.open = false;
                view.running = ProjectReplacement::prepare(
                    &self.project,
                    view.query.clone(),
                    view.replacement.clone(),
                    self.preferences.project_replace.clone(),
                    &selected,
                );
                ctx.request_repaint();
            }
        }
    }

    /// While processing, this owns the frame so project mutations cannot interleave.
    pub(super) fn advance_project_replacement(&mut self, ctx: &egui::Context) -> bool {
        let Some(staged) = &mut self.search.replacement.running else {
            return false;
        };
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.search.replacement.running = None;
            self.request_window_close(ctx);
            return true;
        }

        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.search.replacement.running = None;
            ctx.request_repaint();
            return true;
        }

        let (done, total) = staged.progress();
        if done == total && !staged.preview().is_empty() {
            let changes_snapshots = staged
                .preview()
                .iter()
                .any(|row| row.field == ReplaceField::Snapshots);
            let action = egui::Modal::new(Id::new("project replacement preview"))
                .show(ctx, |ui| {
                    ui.heading(tr("Preview Project Replace"));
                    ui.label(tr(if staged.selected_only() {
                        "Selected Documents Only"
                    } else {
                        "Whole Project"
                    }));
                    ui.label(
                        tr("{count} documents to review").replace(
                            "{count}",
                            &staged
                                .preview()
                                .chunk_by(|a, b| a.document == b.document)
                                .count()
                                .to_string(),
                        ),
                    );
                    let rows = staged.preview();
                    let row_height = ui.text_style_height(&egui::TextStyle::Body) * 3.0
                        + ui.spacing().item_spacing.y * 2.0;
                    ui.set_width(ctx.content_rect().width().min(620.0));
                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .show_rows(ui, row_height, rows.len(), |ui, visible| {
                            for row in &rows[visible] {
                                let field = match row.field {
                                    ReplaceField::Titles => "Titles",
                                    ReplaceField::Text => "Text",
                                    ReplaceField::Notes => "Notes",
                                    ReplaceField::Synopses => "Synopses",
                                    ReplaceField::CustomMetadata => "Custom Metadata",
                                    ReplaceField::Snapshots => "Snapshots",
                                };
                                let mut path = ancestor_path(&self.project, row.document)
                                    .unwrap_or_default();
                                path.push(row.document);
                                let title = path.iter()
                                    .filter_map(|id| self.project.get(*id))
                                    .map(|item| item.title.as_str())
                                    .collect::<Vec<_>>()
                                    .join(" / ");
                                let heading = format!("{title} · {} · {}", tr(field), row.matches);
                                ui.add(egui::Label::new(&heading).truncate()).on_hover_text(heading);
                                for (label, excerpt) in [("Before", &row.before), ("After", &row.after)] {
                                    let compact = excerpt.replace("\r\n", "↵")
                                        .replace(['\n', '\r'], "↵").replace('\t', "⇥");
                                    ui.add(egui::Label::new(format!("{}  {compact}", tr(label))).truncate())
                                        .on_hover_text(excerpt);
                                }
                            }
                        });
                    if changes_snapshots {
                        ui.label(tr("Save a recovery copy before changing snapshots."));
                    }
                    let apply = if changes_snapshots {
                        tr("Save Recovery Copy and Apply…")
                    } else {
                        tr("Apply Replacements")
                    };
                    ui.horizontal(|ui| {
                        if ui.button(tr("Cancel")).clicked() {
                            ReplaceAction::Cancel
                        } else if ui.button(apply).clicked() {
                            ReplaceAction::Start
                        } else {
                            ReplaceAction::None
                        }
                    })
                    .inner
                })
                .inner;
            match action {
                ReplaceAction::Cancel => {
                    self.search.replacement.running = None;
                    self.search.replacement.open = true;
                    ctx.request_repaint();
                }
                ReplaceAction::Start => {
                    let recovery_path = changes_snapshots
                        .then(|| {
                            rfd::FileDialog::new()
                                .set_file_name("Before Project Replace.scbr")
                                .save_file()
                        })
                        .flatten();
                    if (!changes_snapshots || recovery_path.is_some())
                        && let Some(staged) = self.search.replacement.running.take()
                    {
                        self.finish_project_replacement(ctx, staged, recovery_path.as_deref());
                    }
                    ctx.request_repaint();
                }
                ReplaceAction::None => {}
            }
            return true;
        }
        let fraction = if total == 0 {
            1.0
        } else {
            done as f32 / total as f32
        };
        let cancel = egui::Modal::new(Id::new("project replacement progress"))
            .show(ctx, |ui| {
                ui.heading(tr("Replacing in Project"));
                let progress = tr("{done} of {total} documents")
                    .replace("{done}", &done.to_string())
                    .replace("{total}", &total.to_string());
                ui.add(egui::ProgressBar::new(fraction).text(progress));
                ui.button(tr("Cancel")).clicked()
            })
            .inner;
        if cancel {
            self.search.replacement.running = None;
        } else {
            // Keep normal input frames responsive when replacing across a large Binder.
            let start = std::time::Instant::now();
            let more = loop {
                if !staged.step() {
                    break false;
                }
                if start.elapsed() >= std::time::Duration::from_millis(8) {
                    break true;
                }
            };
            if !more
                && staged.preview().is_empty()
                && let Some(staged) = self.search.replacement.running.take()
            {
                self.finish_project_replacement(ctx, staged, None);
            }
        }
        ctx.request_repaint();
        true
    }

    pub(super) fn clear_project_replacement_editor_history(
        &mut self,
        ctx: &egui::Context,
        history: &ReplaceHistory,
    ) {
        for document in history.documents() {
            self.clear_standalone_body_history(ctx, document);
            for session in &mut self.scrivenings_sessions {
                session.clear_history_for(document);
            }
        }
        self.clear_note_history(ctx);
        self.find.clear_match();
    }

    fn finish_project_replacement(
        &mut self,
        ctx: &egui::Context,
        staged: ProjectReplacement,
        recovery_path: Option<&std::path::Path>,
    ) {
        if !staged.still_matches(&self.project) {
            self.problem =
                Some(tr("The open project changed. Preview Project Replace again.").into());
            return;
        }
        let changes_snapshots = staged
            .preview()
            .iter()
            .any(|row| row.field == ReplaceField::Snapshots);
        let (candidate, changed) = match staged.finish() {
            Ok(result) => result,
            Err(error) => {
                self.problem = Some(format!(
                    "{} {error}",
                    tr("Could not replace in the project.")
                ));
                return;
            }
        };
        if changed.is_empty() {
            self.status = tr("Not found").into();
            return;
        }

        if let Some(path) = &self.path {
            match Project::read(path) {
                Ok(project) if project == self.saved => {}
                Ok(_) => {
                    self.problem = Some(
                        tr("The saved project changed on disk. Project Replace was canceled.")
                            .into(),
                    );
                    return;
                }
                Err(error) => {
                    self.problem = Some(format!(
                        "{} {error}",
                        tr("Could not verify the saved project.")
                    ));
                    return;
                }
            }
        }

        if changes_snapshots {
            let Some(path) = recovery_path else {
                self.problem = Some(tr("Save a recovery copy before changing snapshots.").into());
                return;
            };
            let mut recovery = self.project.clone();
            recovery.id = Uuid::new_v4();
            if let Some(sync) = &mut recovery.external_sync_config {
                sync.config.automatic = false;
            }
            if let Err(error) = recovery.write_new_verified(path) {
                self.problem = Some(format!(
                    "{} {error}",
                    tr("Could not save the recovery copy.")
                ));
                return;
            }
        }

        let history = ReplaceHistory::new(&self.project, &candidate, &changed);
        self.project = candidate;
        self.clear_project_replacement_editor_history(ctx, &history);
        self.binder_undo.push(crate::ProjectEdit::Replace(history));
        self.binder_redo.clear();
        self.refresh_project_search(true);
        self.find.clear_match();
        self.status =
            tr("{count} documents changed").replace("{count}", &changed.len().to_string());
        self.edited();
    }
}

#[cfg(test)]
mod replacement_tests {
    use super::*;
    use crate::Workspace;

    #[test]
    fn french_project_replace_preserves_entered_text() {
        let mut workspace = Workspace::blank();
        workspace.preferences.interface_language = scribbler::preferences::InterfaceLanguage::French;
        crate::ui_language::initialize(&workspace.preferences);
        let mut view = ProjectReplaceView {
            open: true,
            query: "Whole Project".into(),
            replacement: "Replace".into(),
            ..Default::default()
        };
        let mut options = ReplaceOptions::default();
        let ctx = egui::Context::default();
        let render = |view: &mut ProjectReplaceView, options: &mut ReplaceOptions| {
            let mut output = Default::default();
            for _ in 0..2 {
                output = ctx.run_ui(Default::default(), |ui| {
                    view.draw(ui.ctx(), options, 2);
                });
            }
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let labels = render(&mut view, &mut options);
        for label in [
            "Remplacer dans le projet",
            "Projet entier",
            "Whole Project",
            "Replace",
        ] {
            assert!(
                labels.iter().any(|text| text == label),
                "Missing {label}: {labels:?}"
            );
        }
        view.confirm = true;
        let labels = render(&mut view, &mut options);
        assert!(
            labels
                .iter()
                .any(|text| text == "Vérifiez les modifications avant de les appliquer.")
        );
        assert_eq!(view.query, "Whole Project");
        assert_eq!(view.replacement, "Replace");
    }

    fn staged(workspace: &Workspace) -> ProjectReplacement {
        let mut staged = ProjectReplacement::prepare(
            &workspace.project,
            "abc".into(),
            "new".into(),
            ReplaceOptions::default(),
            &[],
        )
        .unwrap();
        while staged.step() {}
        staged
    }

    #[test]
    fn project_replace_escape_drops_partially_edited_stage() {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        let first = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(first).unwrap().text = "abc first".into();
        let mut second_item = scribbler::project::Item::new("Second", scribbler::project::Kind::Text);
        second_item.text = "abc second".into();
        let second = second_item.id;
        assert!(workspace.project.insert(second_item, draft, None));
        let mut request = ProjectReplacement::prepare(
            &workspace.project,
            "abc".into(),
            "new".into(),
            ReplaceOptions {
                selected_only: true,
                ..ReplaceOptions::default()
            },
            &[first, second],
        )
        .unwrap();
        assert!(request.step());
        assert_eq!(request.progress(), (1, 2));
        workspace.search.replacement.running = Some(request);

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| assert!(workspace.advance_project_replacement(ui.ctx())),
        );
        assert!(workspace.search.replacement.running.is_none());
        assert_eq!(workspace.project.get(first).unwrap().text, "abc first");
        assert_eq!(workspace.project.get(second).unwrap().text, "abc second");
        assert!(!workspace.dirty());
    }

    #[test]
    fn project_replace_preview_waits_for_apply_and_rejects_live_edits() {
        let mut workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(id).unwrap().text = "é abc abc".into();
        let request = staged(&workspace);
        let rows = request.preview();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].document, id);
        assert_eq!(rows[0].field, ReplaceField::Text);
        assert_eq!(rows[0].matches, 2);
        assert_eq!(rows[0].before, "é abc abc");
        assert_eq!(rows[0].after, "é new abc");

        workspace.search.replacement.running = Some(request);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    assert!(workspace.advance_project_replacement(ui.ctx()));
                },
            )
            .platform_output
            .accesskit_update
            .unwrap()
        };
        let apply = |tree: &egui::accesskit::TreeUpdate| {
            use egui::accesskit::{Action, ActionRequest, TreeId};
            let (target, _) = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some("Apply Replacements")
                        && node.supports_action(Action::Click)
                })
                .unwrap();
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: *target,
                data: None,
            })]
        };
        frame(&mut workspace, vec![]);
        let tree = frame(&mut workspace, vec![]);
        assert_eq!(workspace.project.get(id).unwrap().text, "é abc abc");
        workspace.project.get_mut(id).unwrap().text = "New live edit".into();
        frame(&mut workspace, apply(&tree));
        assert!(
            workspace
                .problem
                .take()
                .unwrap()
                .contains("open project changed")
        );
        assert_eq!(workspace.project.get(id).unwrap().text, "New live edit");

        workspace.project.get_mut(id).unwrap().text = "é abc abc".into();
        workspace.search.replacement.running = Some(staged(&workspace));
        frame(&mut workspace, vec![]);
        let tree = frame(&mut workspace, vec![]);
        frame(&mut workspace, apply(&tree));
        assert_eq!(workspace.project.get(id).unwrap().text, "é new new");
        workspace.replay_binder_history(false);
        assert_eq!(workspace.project.get(id).unwrap().text, "é abc abc");
    }

    #[test]
    fn project_replace_snapshot_recovery_and_batch_undo_preserve_the_originals() {
        let mut workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        let item = workspace.project.get_mut(id).unwrap();
        item.text = "abc".into();
        let snapshot = item.snapshot("Before");
        item.text_snapshots.push(snapshot.clone());
        let prepare = |workspace: &Workspace| {
            let mut request = ProjectReplacement::prepare(
                &workspace.project,
                "abc".into(),
                "new".into(),
                ReplaceOptions {
                    fields: [ReplaceField::Text, ReplaceField::Snapshots].into(),
                    ..Default::default()
                },
                &[],
            )
            .unwrap();
            while request.step() {}
            request
        };
        let path =
            std::env::temp_dir().join(format!("replace-recovery-{}.scbr", Uuid::new_v4()));
        let ctx = egui::Context::default();

        workspace.finish_project_replacement(&ctx, prepare(&workspace), None);
        assert_eq!(workspace.project.get(id).unwrap().text, "abc");

        std::fs::write(&path, b"occupied").unwrap();
        workspace.finish_project_replacement(&ctx, prepare(&workspace), Some(&path));
        assert_eq!(workspace.project.get(id).unwrap().text, "abc");
        assert_eq!(std::fs::read(&path).unwrap(), b"occupied");
        std::fs::remove_file(&path).unwrap();

        workspace.finish_project_replacement(&ctx, prepare(&workspace), Some(&path));
        let recovered = Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_ne!(recovered.id, workspace.project.id);
        assert_eq!(
            recovered.get(id).unwrap().text_snapshots,
            [snapshot.clone()]
        );
        let item = workspace.project.get_mut(id).unwrap();
        assert_eq!(item.text, "new");
        assert_eq!(item.text_snapshots[0].text, "new");
        item.label = Some("Later metadata edit".into());

        workspace.replay_binder_history(false);
        let item = workspace.project.get(id).unwrap();
        assert_eq!(item.text, "abc");
        assert_eq!(item.text_snapshots, [snapshot]);
        assert_eq!(item.label.as_deref(), Some("Later metadata edit"));
        workspace.replay_binder_history(true);
        assert_eq!(workspace.project.get(id).unwrap().text, "new");
    }

    #[test]
    fn project_replace_conflict_preserves_both_workspace_and_disk() {
        let mut workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(id).unwrap().text = "abc".into();
        let path =
            std::env::temp_dir().join(format!("project-replace-{}.scbr", Uuid::new_v4()));
        workspace.project.write(&path).unwrap();
        workspace.saved = workspace.project.clone();
        workspace.path = Some(path.clone());

        let request = staged(&workspace);
        let mut external = workspace.project.clone();
        external.get_mut(id).unwrap().text = "external abc".into();
        external.write(&path).unwrap();
        let ctx = egui::Context::default();
        workspace.finish_project_replacement(&ctx, request, None);
        assert!(
            workspace
                .problem
                .take()
                .unwrap()
                .contains("changed on disk")
        );
        assert_eq!(workspace.project.get(id).unwrap().text, "abc");
        assert_eq!(Project::read(&path).unwrap(), external);

        workspace.saved.write(&path).unwrap();
        let request = staged(&workspace);
        workspace.finish_project_replacement(&ctx, request, None);
        assert_eq!(workspace.status, "1 documents changed");
        assert_eq!(workspace.project.get(id).unwrap().text, "new");
        assert!(workspace.dirty());
        assert_eq!(Project::read(&path).unwrap(), workspace.saved);
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod find_handoff_tests;

#[cfg(test)]
mod collection_naming_tests;

#[cfg(test)]
mod refresh_tests;

#[cfg(test)]
mod compile_filter_tests;

#[cfg(test)]
mod field_selection_tests;

#[cfg(test)]
mod reset_defaults_tests;

#[cfg(test)]
mod warning_reset_tests;
