use crate::ui_language::tr;
use std::ops::Range;

use eframe::egui::{self, Id, Key, Modifiers, Sense, TextEdit};
use scribbler::{
    project::{Kind, Project},
    project_search::{SearchField, SearchOptions, search},
    writing::{DocumentFindOptions, FindDirection, document_find},
};
use uuid::Uuid;

use crate::{BinderDrag, Workspace};

const WIDTH: f32 = 280.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Presentation {
    #[default]
    Idle,
    Toolbar,
    Popup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Title,
    Synopsis,
    Text,
}

impl Field {
    const ALL: [Self; 3] = [Self::Title, Self::Synopsis, Self::Text];

    fn label(self) -> &'static str {
        match self {
            Self::Title => "Titles",
            Self::Synopsis => "Synopses",
            Self::Text => "Text",
        }
    }

    fn search_field(self) -> SearchField {
        match self {
            Self::Title => SearchField::Title,
            Self::Synopsis => SearchField::Synopsis,
            Self::Text => SearchField::Text,
        }
    }
}

#[derive(Debug)]
struct ResultRow {
    item: Uuid,
    field: Field,
    excerpt: String,
    range: Option<Range<usize>>,
}

fn project_options() -> SearchOptions {
    SearchOptions {
        field: SearchField::TitleSynopsisAndText,
        exclude_trash: true,
        ..Default::default()
    }
}

fn result_rows(project: &Project, query: &str) -> Vec<ResultRow> {
    let mut results = Vec::new();
    for field in Field::ALL {
        let options = SearchOptions {
            field: field.search_field(),
            ..project_options()
        };
        let mut matches = search(project, query, options);
        if field == Field::Title {
            matches.sort_by_cached_key(|item| {
                let range = first_match(&item.title, query);
                match range {
                    Some(range) if range == (0..item.title.len()) => 0,
                    Some(range) if range.start == 0 => 1,
                    _ => 2,
                }
            });
        }
        results.extend(matches.into_iter().map(|item| {
            let range = (field == Field::Text)
                .then(|| first_match(&item.text, query))
                .flatten();
            let excerpt = range
                .as_ref()
                .map_or_else(String::new, |range| excerpt(&item.text, range));
            ResultRow {
                item: item.id,
                field,
                excerpt,
                range,
            }
        }));
    }
    results
}

fn first_match(text: &str, query: &str) -> Option<Range<usize>> {
    document_find(
        text,
        query,
        None,
        FindDirection::Forward,
        None,
        DocumentFindOptions::default(),
    )
}

fn excerpt(text: &str, range: &Range<usize>) -> String {
    let start = text[..range.start]
        .char_indices()
        .rev()
        .nth(31)
        .map_or(0, |(index, _)| index);
    let end = text[range.end..]
        .char_indices()
        .nth(48)
        .map_or(text.len(), |(index, _)| range.end + index);
    let excerpt = text[start..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "{}{excerpt}{}",
        if start > 0 { "…" } else { "" },
        if end < text.len() { "…" } else { "" },
    )
}

#[derive(Default)]
pub(super) struct QuickSearch {
    query: String,
    presentation: Presentation,
    highlighted: usize,
    results_dismissed: bool,
    focus: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Destination {
    Active,
    Other,
    Reference,
}

impl Destination {
    fn from_modifiers(modifiers: Modifiers) -> Self {
        if modifiers.shift {
            Self::Reference
        } else if modifiers.alt {
            Self::Other
        } else {
            Self::Active
        }
    }
}

enum Action {
    Open(Uuid, Option<Range<usize>>, Destination),
    ProjectSearch,
}

impl QuickSearch {
    fn field_id(&self) -> Id {
        Id::new(match self.presentation {
            Presentation::Popup => "standalone quick search field",
            _ => "toolbar quick search field",
        })
    }

    fn activate(&mut self, toolbar_available: bool) {
        self.presentation = if toolbar_available && self.presentation != Presentation::Popup {
            Presentation::Toolbar
        } else {
            Presentation::Popup
        };
        self.highlighted = 0;
        self.results_dismissed = false;
        self.focus = true;
    }

    fn dismiss(&mut self, ctx: &egui::Context, retain: bool) {
        ctx.memory_mut(|memory| memory.surrender_focus(self.field_id()));
        if !retain {
            self.query.clear();
        }
        self.presentation = Presentation::Idle;
    }

    fn handle_dismissal(&mut self, ctx: &egui::Context) {
        if self.presentation == Presentation::Idle {
            return;
        }
        if self.presentation == Presentation::Popup
            && ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::W))
        {
            self.dismiss(ctx, true);
        } else if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.query.is_empty() {
                self.dismiss(ctx, false);
            } else {
                self.query.clear();
                self.highlighted = 0;
                self.focus = true;
            }
        }
    }

    fn field(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let id = self.field_id();
        crate::find_view::search_field(ui, id, &self.query);
        let response = ui.add(
            TextEdit::singleline(&mut self.query)
                .id(id)
                .return_key(None)
                .hint_text(tr("Search this project"))
                .desired_width(WIDTH),
        );
        if std::mem::take(&mut self.focus) {
            response.request_focus();
        }
        if response.changed() {
            self.highlighted = 0;
            self.results_dismissed = false;
        }
        response
    }

    fn result_panel(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        mut start_drag: impl FnMut(&egui::Response, Uuid),
    ) -> Option<Action> {
        if self.results_dismissed {
            return None;
        }
        let query = self.query.trim();
        let rows = result_rows(project, query);
        self.highlighted = self.highlighted.min(rows.len().saturating_sub(1));

        let (moved, enter) = ui.ctx().input_mut(|input| {
            let up = input.consume_key(Modifiers::NONE, Key::ArrowUp);
            let down = input.consume_key(Modifiers::NONE, Key::ArrowDown);
            let enter = [Modifiers::ALT, Modifiers::SHIFT, Modifiers::NONE]
                .into_iter()
                .find(|modifiers| input.consume_key(*modifiers, Key::Enter))
                .map(Destination::from_modifiers);
            if up {
                self.highlighted = self.highlighted.saturating_sub(1);
            } else if down {
                self.highlighted = (self.highlighted + 1).min(rows.len().saturating_sub(1));
            }
            (up || down, enter)
        });
        let open =
            |row: &ResultRow, destination| Action::Open(row.item, row.range.clone(), destination);
        if let Some(destination) = enter
            && let Some(row) = rows.get(self.highlighted)
        {
            return Some(open(row, destination));
        }

        if query.is_empty() {
            return None;
        }
        ui.set_width(WIDTH);
        let mut action = None;
        if rows.is_empty() {
            ui.label(tr("No results"));
        } else {
            egui::ScrollArea::vertical()
                .max_height(315.0)
                .show(ui, |ui| {
                    let mut group = None;
                    for (index, row) in rows.iter().enumerate() {
                        if group != Some(row.field) {
                            ui.strong(tr(row.field.label()));
                            group = Some(row.field);
                        }
                        let item = project.get(row.item).expect("current search result");
                        let label = if row.excerpt.is_empty() {
                            item.title.clone()
                        } else {
                            format!("{}\n{}", item.title, row.excerpt)
                        };
                        let eligible = matches!(row.field, Field::Title | Field::Synopsis)
                            && matches!(item.kind, Kind::Folder | Kind::Text);
                        let sense = if eligible {
                            Sense::click_and_drag()
                        } else {
                            Sense::click()
                        };
                        let response = ui.add_sized(
                            [ui.available_width(), 0.0],
                            egui::Button::selectable(index == self.highlighted, label).sense(sense),
                        );
                        if index == self.highlighted && moved {
                            response.scroll_to_me(None);
                        }
                        if eligible && response.drag_started() {
                            start_drag(&response, row.item);
                            self.results_dismissed = true;
                            ui.ctx().request_repaint();
                            break;
                        }
                        if response.clicked() {
                            action = Some(open(
                                row,
                                Destination::from_modifiers(ui.input(|i| i.modifiers)),
                            ));
                        }
                    }
                });
        }
        if !self.results_dismissed && ui.button(tr("Full Project Search")).clicked() {
            action = Some(Action::ProjectSearch);
        }
        action
    }
}

fn start_local_drag(response: &egui::Response, item: Uuid) {
    response.dnd_set_drag_payload(BinderDrag {
        source: response.ctx.viewport_id(),
        ids: vec![item],
    });
}

fn use_native_popup(ctx: &egui::Context) -> bool {
    cfg!(target_os = "macos") && !ctx.embed_viewports()
}

#[cfg(target_os = "macos")]
fn native_viewport(owner: egui::ViewportId) -> egui::ViewportId {
    egui::ViewportId::from_hash_of((owner, "quick search popup"))
}

impl Workspace {
    pub(super) fn quick_search_toolbar_available(&self, width: f32) -> bool {
        self.focus.is_none() && self.preferences.show_quick_search && width >= WIDTH + 24.0
    }

    pub(super) fn quick_search_shortcuts(&mut self, ctx: &egui::Context, width: f32) {
        if let Some(window) = &mut self.window {
            window.cancel_proxy_drag_on_escape(ctx);
        }
        let available = self.quick_search_toolbar_available(width);
        if self.quick_search.presentation != Presentation::Popup || !use_native_popup(ctx) {
            self.quick_search.handle_dismissal(ctx);
        }
        if ctx.input_mut(|input| input.consume_key(Modifiers::CTRL | Modifiers::ALT, Key::G))
            || (self.quick_search.presentation == Presentation::Toolbar && !available)
        {
            self.quick_search.activate(available);
        }
    }

    pub(super) fn activate_quick_search(&mut self, width: f32) {
        self.quick_search.query.clear();
        self.quick_search
            .activate(self.quick_search_toolbar_available(width));
    }

    pub(super) fn draw_quick_search_toolbar(&mut self, ui: &mut egui::Ui) {
        if self.quick_search.presentation != Presentation::Toolbar
            || !self.quick_search_toolbar_available(ui.available_width())
        {
            return;
        }
        let anchor = ui
            .horizontal(|ui| {
                if self.preferences.center_quick_search {
                    ui.add_space(((ui.available_width() - WIDTH) / 2.0).max(0.0));
                }
                self.quick_search.field(ui)
            })
            .inner;
        let (command, panel_rect) = if self.quick_search.results_dismissed {
            (None, None)
        } else {
            let panel = egui::Area::new(Id::new("quick search results"))
                .order(egui::Order::Foreground)
                .fixed_pos(anchor.rect.left_bottom())
                .show(ui.ctx(), |ui| {
                    let action = egui::Frame::popup(ui.style())
                        .show(ui, |ui| {
                            self.quick_search
                                .result_panel(ui, &self.project, start_local_drag)
                        })
                        .inner;
                    (action, ui.min_rect())
                });
            (panel.inner.0, Some(panel.inner.1))
        };
        if let Some(command) = command {
            self.apply_quick_search(ui.ctx(), command);
        } else if ui.input(|input| {
            input.pointer.any_pressed()
                && input.pointer.interact_pos().is_some_and(|pos| {
                    !anchor.rect.contains(pos)
                        && !panel_rect.is_some_and(|rect| rect.contains(pos))
                })
        }) {
            self.quick_search.dismiss(ui.ctx(), false);
        }
    }

    pub(super) fn draw_quick_search_popup(&mut self, ctx: &egui::Context) {
        if self.quick_search.presentation != Presentation::Popup {
            return;
        }
        #[cfg(target_os = "macos")]
        if use_native_popup(ctx) {
            self.draw_native_quick_search(ctx);
            return;
        }
        let mut open = true;
        let action = egui::Window::new(tr("Quick Search"))
            .id(Id::new("standalone quick search"))
            .open(&mut open)
            .default_width(WIDTH)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                self.quick_search.field(ui);
                self.quick_search
                    .result_panel(ui, &self.project, start_local_drag)
            })
            .and_then(|result| result.inner.flatten());
        if let Some(action) = action {
            self.apply_quick_search(ctx, action);
        } else if !open {
            self.quick_search.dismiss(ctx, true);
        }
    }

    #[cfg(target_os = "macos")]
    fn draw_native_quick_search(&mut self, ctx: &egui::Context) {
        use egui::{ViewportBuilder, ViewportClass, ViewportCommand};

        let owner = ctx.viewport_id();
        let viewport = native_viewport(owner);
        let builder = ViewportBuilder::default()
            .with_title(tr("Quick Search"))
            .with_inner_size([WIDTH + 24.0, 415.0])
            .with_min_inner_size([WIDTH + 24.0, 180.0]);
        let mut native_drag = None;
        let (action, closed) = ctx.show_viewport_immediate(viewport, builder, |ui, class| {
            let ctx = ui.ctx().clone();
            let native = class == ViewportClass::Immediate;
            if native {
                if let Some(window) = &mut self.window {
                    window.cancel_proxy_drag_on_escape(&ctx);
                }
                eframe::macos_set_viewport_floating(&ctx, viewport, true);
                if ctx.input(|input| input.viewport().close_requested()) {
                    self.quick_search.dismiss(&ctx, true);
                }
                if ctx
                    .input_mut(|input| input.consume_key(Modifiers::CTRL | Modifiers::ALT, Key::G))
                {
                    self.quick_search.activate(false);
                }
            }
            self.quick_search.handle_dismissal(&ctx);
            if self.quick_search.presentation != Presentation::Popup {
                return (None, true);
            }
            if native && self.quick_search.focus {
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            let action = egui::CentralPanel::default()
                .show_inside(ui, |ui| {
                    self.quick_search.field(ui);
                    self.quick_search
                        .result_panel(ui, &self.project, |response, item| {
                            if native {
                                native_drag = Some(item);
                            } else {
                                start_local_drag(response, item);
                            }
                        })
                })
                .inner;
            (action, false)
        });

        if let Some(item) = native_drag
            && let Some(window) = &mut self.window
        {
            window.proxy_drag_started = Some(vec![item]);
        }
        if closed || action.is_some() {
            ctx.send_viewport_cmd_to(viewport, ViewportCommand::Close);
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        if let Some(action) = action {
            self.apply_quick_search(ctx, action);
        }
    }

    fn apply_quick_search(&mut self, ctx: &egui::Context, action: Action) {
        let query = self.quick_search.query.trim().to_owned();
        let retain = self.quick_search.presentation == Presentation::Popup;
        self.quick_search.dismiss(ctx, retain);
        match action {
            Action::ProjectSearch => {
                if self.focus.is_some() {
                    self.exit_focus(ctx);
                }
                self.start_project_search(query, project_options());
                self.open_project_search_controls(ctx);
            }
            Action::Open(id, range, destination) => {
                let active = self.focus.is_none() && self.active_secondary;
                if destination == Destination::Reference
                    && self
                        .reference_panels
                        .open_find(&self.project, id, range.clone())
                {
                    self.find.seed_literal(&query);
                    return;
                }
                let other = destination == Destination::Other;
                if other && self.focus.is_some() {
                    self.exit_focus(ctx);
                }
                let target = if other { !active } else { active };
                self.open_in_pane(Some(id), target);
                self.find.seed_literal(&query);
                if let Some(item) = self.project.get(id)
                    && let Some(range) = range
                {
                    self.find.select_literal(
                        ctx,
                        Id::new(("body", id, target)),
                        &item.text,
                        range,
                        !other,
                    );
                } else if !other {
                    ctx.memory_mut(|memory| memory.request_focus(Id::new(("body", id, target))));
                }
                self.active_secondary = active;
                if other {
                    let original = if active {
                        self.secondary
                    } else {
                        self.selected
                    };
                    if let Some(document) = original {
                        ctx.memory_mut(|memory| {
                            memory.request_focus(Id::new(("body", document, active)))
                        });
                    }
                }
            }
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, RawInput, text::CCursorRange};
    use scribbler::project::{Item, Kind};

    struct Fixture {
        workspace: Workspace,
        exact: Uuid,
        prefix: Uuid,
        embedded: Uuid,
        synopsis: Uuid,
        text: Uuid,
    }

    fn fixture() -> Fixture {
        let mut workspace = Workspace::blank();
        let draft = &mut workspace.project.items[0];
        let exact = Item::new("Blue café", Kind::Text);
        let prefix = Item::new("Blue café at dawn", Kind::Text);
        let embedded = Item::new("The Blue café", Kind::Text);
        let mut synopsis = Item::new("Synopsis notes", Kind::Text);
        synopsis.synopsis = Some("Visit the Blue café at dawn".into());
        let mut text = Item::new("Body draft", Kind::Text);
        text.text = "Start at Blue café and return to Blue café tonight.".into();
        let ids = [exact.id, prefix.id, embedded.id, synopsis.id, text.id];
        draft
            .children
            .extend([embedded, prefix, exact, synopsis, text]);
        workspace.open_in_pane(Some(ids[0]), false);
        Fixture {
            workspace,
            exact: ids[0],
            prefix: ids[1],
            embedded: ids[2],
            synopsis: ids[3],
            text: ids[4],
        }
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn frame(
        ctx: &egui::Context,
        events: Vec<Event>,
        draw: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            draw,
        )
    }

    fn painted_position(output: &egui::FullOutput, expected: &str) -> Option<egui::Pos2> {
        fn position(shape: &egui::Shape, expected: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(shape) if shape.galley.job.text == expected => {
                    Some(shape.pos + shape.galley.size() / 2.0)
                }
                egui::Shape::Vec(shapes) => {
                    shapes.iter().find_map(|shape| position(shape, expected))
                }
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|shape| position(&shape.shape, expected))
    }

    #[test]
    fn french_quick_search_preserves_query_and_results() {
        let Fixture { mut workspace, exact, .. } = fixture();
        workspace.preferences.interface_language = scribbler::preferences::InterfaceLanguage::French;
        crate::ui_language::initialize(&workspace.preferences);

        let ctx = egui::Context::default();
        let output = frame(&ctx, vec![], |ui| {
            workspace.quick_search.field(ui);
        });
        assert!(painted_position(&output, "Rechercher dans ce projet").is_some());

        workspace.quick_search.query = "Blue café".into();
        let output = frame(&ctx, vec![], |ui| {
            workspace.quick_search.field(ui);
            workspace.quick_search.result_panel(ui, &workspace.project, |_, _| {});
        });
        for label in ["Titres", "Blue café", "Rechercher dans tout le projet"] {
            assert!(painted_position(&output, label).is_some(), "Missing {label}");
        }
        assert_eq!(workspace.quick_search.query, "Blue café");
        assert_eq!(workspace.project.get(exact).unwrap().title, "Blue café");
    }

    #[test]
    fn quick_search_a01_incremental_matching_and_result_order() {
        let Fixture {
            mut workspace,
            exact,
            prefix,
            embedded,
            synopsis,
            text,
        } = fixture();
        let ctx = egui::Context::default();
        let draw = |ui: &mut egui::Ui| {
            workspace.quick_search_shortcuts(ui.ctx(), ui.available_width());
            workspace.draw_quick_search_toolbar(ui);
        };
        let idle = frame(&ctx, vec![], draw);
        assert!(painted_position(&idle, "Quick Search…").is_none());
        let shortcut = Modifiers::CTRL | Modifiers::ALT;
        frame(&ctx, vec![key(Key::G, shortcut)], |ui| {
            workspace.quick_search_shortcuts(ui.ctx(), ui.available_width());
            workspace.draw_quick_search_toolbar(ui);
        });
        assert_eq!(workspace.quick_search.presentation, Presentation::Toolbar);
        frame(&ctx, vec![Event::Text("Blue".into())], |ui| {
            workspace.draw_quick_search_toolbar(ui)
        });
        assert_eq!(workspace.quick_search.query.as_str(), "Blue");
        frame(&ctx, vec![Event::Text(" café".into())], |ui| {
            workspace.draw_quick_search_toolbar(ui)
        });
        assert_eq!(workspace.quick_search.query.as_str(), "Blue café");
        let rows = result_rows(&workspace.project, "blue CAFÉ");
        assert_eq!(
            rows.iter()
                .map(|row| (row.item, row.field))
                .collect::<Vec<_>>(),
            vec![
                (exact, Field::Title),
                (prefix, Field::Title),
                (embedded, Field::Title),
                (synopsis, Field::Synopsis),
                (text, Field::Text)
            ]
        );
        assert!(
            rows.last()
                .unwrap()
                .excerpt
                .contains("Start at Blue café and return")
        );
        assert_eq!(rows.last().unwrap().range, Some(9..19));
        assert_eq!(workspace.quick_search.highlighted, 0);
        frame(&ctx, vec![key(Key::ArrowDown, Modifiers::NONE)], |ui| {
            workspace.draw_quick_search_toolbar(ui)
        });
        assert_eq!(workspace.quick_search.highlighted, 1);
        frame(&ctx, vec![key(Key::ArrowUp, Modifiers::NONE)], |ui| {
            workspace.draw_quick_search_toolbar(ui)
        });
        assert_eq!(workspace.quick_search.highlighted, 0);
        for query in ["blue cafe", "blue  café", "nowhere", ""] {
            assert!(result_rows(&workspace.project, query).is_empty());
        }
    }

    fn selection(ctx: &egui::Context, id: Id) -> CCursorRange {
        TextEdit::load_state(ctx, id)
            .unwrap()
            .cursor
            .char_range()
            .unwrap()
    }

    #[test]
    fn quick_search_a02_open_route_continue_and_drag() {
        let Fixture {
            mut workspace,
            exact,
            synopsis,
            text,
            ..
        } = fixture();
        let ctx = egui::Context::default();
        workspace.quick_search.query = "Blue café".into();
        let target = Id::new(("body", text, false));
        frame(&ctx, vec![], |ui| {
            workspace.apply_quick_search(
                ui.ctx(),
                Action::Open(text, Some(9..19), Destination::Active),
            );
        });
        assert_eq!(workspace.selected, Some(text));
        assert_eq!(selection(&ctx, target).as_sorted_char_range(), 9..18);
        frame(&ctx, vec![key(Key::G, Modifiers::COMMAND)], |ui| {
            workspace
                .find
                .find_again(ui, target, workspace.project.get(text).unwrap());
        });
        assert_eq!(selection(&ctx, target).as_sorted_char_range(), 33..42);

        for (id, destination) in [
            (exact, Destination::Reference),
            (synopsis, Destination::Other),
            (text, Destination::Other),
        ] {
            frame(&ctx, vec![], |ui| {
                workspace.quick_search.query = "Blue café".into();
                workspace.apply_quick_search(ui.ctx(), Action::Open(id, None, destination));
            });
            assert_eq!(workspace.selected, Some(text));
            assert!(!workspace.active_secondary);
        }
        assert_eq!(
            workspace.reference_panels.open_items().collect::<Vec<_>>(),
            [exact]
        );
        assert_eq!(workspace.secondary, Some(text));

        workspace.quick_search.query = "Blue café".into();
        let mut draw = |ui: &mut egui::Ui| {
            workspace
                .quick_search
                .result_panel(ui, &workspace.project, start_local_drag);
        };
        let results = frame(&ctx, vec![], &mut draw);
        let pos = painted_position(&results, "Blue café").unwrap();
        frame(
            &ctx,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            &mut draw,
        );
        frame(
            &ctx,
            vec![Event::PointerMoved(pos + egui::vec2(30.0, 0.0))],
            &mut draw,
        );
        let drag = egui::DragAndDrop::payload::<BinderDrag>(&ctx).unwrap();
        assert_eq!(drag.ids, [exact]);
        assert_eq!(drag.source, ctx.viewport_id());
    }

    #[test]
    fn quick_search_a04_drag_eligibility_and_dismissal() {
        use std::{cell::RefCell, rc::Rc};

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum DropAttempt {
            Accept,
            Reject,
            Cancel,
        }

        use DropAttempt::{Accept, Cancel, Reject};
        for native in [false, true]
            .into_iter()
            .filter(|&native| !native || cfg!(target_os = "macos"))
        {
            for (label, eligible, attempt) in [
                ("Blue café at dawn", true, Accept),
                ("Synopsis notes", true, Accept),
                ("Blue café at dawn", true, Reject),
                ("Blue café at dawn", true, Cancel),
                (
                    "Body draft\nStart at Blue café and return to Blue café tonight.",
                    false,
                    Accept,
                ),
                ("Titles", false, Accept),
                ("Full Project Search", false, Accept),
            ] {
                if native && attempt != Accept {
                    continue;
                }
                let Fixture {
                    mut workspace,
                    prefix,
                    synopsis,
                    text,
                    ..
                } = fixture();
                workspace.selected = Some(text);
                workspace.project.items[0].expanded = false;
                workspace.project.items[1].expanded = true;
                let destination = Item::new("Proxy destination", Kind::Folder);
                let destination_id = destination.id;
                workspace.project.items[1].children.push(destination);
                workspace.window = Some(crate::project_windows::WindowState::default());
                workspace.quick_search.query = "Blue café".into();
                workspace.quick_search.activate(!native);

                let ctx = egui::Context::default();
                ctx.set_embed_viewports(!native);
                let events = Rc::new(RefCell::new(Vec::new()));
                let popup_output = Rc::new(RefCell::new(None));
                if native {
                    egui::Context::set_immediate_viewport_renderer({
                        let events = events.clone();
                        let popup_output = popup_output.clone();
                        move |ctx, viewport| {
                            let mut input = RawInput {
                                viewport_id: viewport.ids.this,
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(WIDTH + 24.0, 415.0),
                                )),
                                events: std::mem::take(&mut *events.borrow_mut()),
                                ..Default::default()
                            };
                            input.viewports.insert(
                                viewport.ids.this,
                                egui::ViewportInfo {
                                    parent: Some(viewport.ids.parent),
                                    ..Default::default()
                                },
                            );
                            *popup_output.borrow_mut() =
                                Some(ctx.run_ui(input, viewport.viewport_ui_cb));
                        }
                    });
                }
                let draw = |workspace: &mut Workspace, input| {
                    if native {
                        *events.borrow_mut() = input;
                        frame(&ctx, vec![], |ui| {
                            workspace.draw_quick_search_popup(ui.ctx())
                        });
                        popup_output.borrow_mut().take().unwrap()
                    } else {
                        frame(&ctx, input, |ui| {
                            egui::Panel::left("test Binder")
                                .show_inside(ui, |ui| workspace.navigator(ui));
                            workspace.draw_quick_search_toolbar(ui);
                        })
                    }
                };

                draw(&mut workspace, vec![]);
                let shown = draw(&mut workspace, vec![]);
                let pos = painted_position(&shown, label)
                    .unwrap_or_else(|| panic!("missing {label}, native={native}"));
                let button = |pos, pressed| Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                draw(
                    &mut workspace,
                    vec![Event::PointerMoved(pos), button(pos, true)],
                );
                assert!(!workspace.quick_search.results_dismissed);

                let moved = pos + egui::vec2(30.0, 0.0);
                draw(&mut workspace, vec![Event::PointerMoved(moved)]);
                let expected = match label {
                    "Blue café at dawn" => Some(vec![prefix]),
                    "Synopsis notes" => Some(vec![synopsis]),
                    _ => None,
                };
                let native_payload = workspace.window.as_mut().unwrap().proxy_drag_started.take();
                let local_payload = egui::DragAndDrop::payload::<BinderDrag>(&ctx);
                if native {
                    assert_eq!(native_payload, expected, "{label}");
                    assert!(local_payload.is_none());
                } else {
                    assert!(native_payload.is_none());
                    assert_eq!(
                        local_payload.map(|payload| payload.ids.clone()),
                        expected,
                        "{label}"
                    );
                }
                assert_eq!(workspace.quick_search.results_dismissed, eligible);
                assert_eq!(workspace.quick_search.query, "Blue café");
                let before_release = draw(&mut workspace, vec![]);
                assert_eq!(
                    painted_position(&before_release, "Full Project Search").is_none(),
                    eligible
                );
                let release = match (native, attempt) {
                    (true, _) => moved,
                    (false, Reject) => painted_position(&before_release, "Binder").unwrap(),
                    (false, Accept | Cancel) => {
                        painted_position(&before_release, "Proxy destination").unwrap()
                    }
                };
                draw(&mut workspace, vec![Event::PointerMoved(release)]);
                if attempt == Cancel {
                    draw(&mut workspace, vec![key(Key::Escape, Modifiers::NONE)]);
                    assert!(egui::DragAndDrop::payload::<BinderDrag>(&ctx).is_none());
                }
                let before_drop = workspace.project.clone();
                draw(&mut workspace, vec![button(release, false)]);
                let children = &workspace.project.get(destination_id).unwrap().children;
                let expected_children = if !native && attempt == Accept {
                    expected.as_deref().unwrap_or_default()
                } else {
                    &[]
                };
                assert_eq!(
                    children.iter().map(|item| item.id).collect::<Vec<_>>(),
                    expected_children
                );
                if expected_children.is_empty() {
                    assert_eq!(workspace.project, before_drop);
                    assert_eq!(workspace.selected, Some(text));
                }
            }
        }
    }

    #[test]
    fn quick_search_a03_popup_dismissal_and_project_search_handoff() {
        let Fixture {
            mut workspace,
            exact,
            text,
            ..
        } = fixture();
        let ctx = egui::Context::default();
        workspace.preferences.show_quick_search = false;
        let draw = |ui: &mut egui::Ui, work: &mut Workspace| {
            work.quick_search_shortcuts(ui.ctx(), ui.available_width());
            work.draw_quick_search_popup(ui.ctx());
        };
        let shortcut = Modifiers::CTRL | Modifiers::ALT;
        frame(&ctx, vec![key(Key::G, shortcut)], |ui| {
            draw(ui, &mut workspace)
        });
        assert_eq!(workspace.quick_search.presentation, Presentation::Popup);
        frame(&ctx, vec![Event::Text("Blue café".into())], |ui| {
            draw(ui, &mut workspace)
        });
        assert_eq!(workspace.quick_search.query.as_str(), "Blue café");
        frame(&ctx, vec![key(Key::Escape, Modifiers::NONE)], |ui| {
            draw(ui, &mut workspace)
        });
        assert!(workspace.quick_search.query.is_empty());
        assert_eq!(workspace.quick_search.presentation, Presentation::Popup);
        frame(&ctx, vec![key(Key::Escape, Modifiers::NONE)], |ui| {
            draw(ui, &mut workspace)
        });
        assert_eq!(workspace.quick_search.presentation, Presentation::Idle);
        frame(&ctx, vec![key(Key::G, shortcut)], |ui| {
            draw(ui, &mut workspace)
        });
        frame(&ctx, vec![Event::Text("Blue café".into())], |ui| {
            draw(ui, &mut workspace)
        });
        frame(&ctx, vec![key(Key::W, Modifiers::COMMAND)], |ui| {
            draw(ui, &mut workspace)
        });
        assert_eq!(workspace.quick_search.presentation, Presentation::Idle);
        assert_eq!(workspace.quick_search.query.as_str(), "Blue café");
        frame(&ctx, vec![key(Key::G, shortcut)], |ui| {
            draw(ui, &mut workspace)
        });
        frame(&ctx, vec![key(Key::Enter, Modifiers::NONE)], |ui| {
            draw(ui, &mut workspace)
        });
        assert_eq!(workspace.quick_search.presentation, Presentation::Idle);
        assert_eq!(workspace.selected, Some(exact));

        frame(&ctx, vec![key(Key::G, shortcut)], |ui| {
            draw(ui, &mut workspace)
        });
        frame(&ctx, vec![], |ui| {
            workspace.apply_quick_search(ui.ctx(), Action::ProjectSearch)
        });
        assert_eq!(workspace.quick_search.presentation, Presentation::Idle);
        assert_eq!(workspace.search.query, "Blue café");
        assert_eq!(workspace.search.options, project_options());
        assert!(
            workspace
                .search
                .member_ids(&workspace.project)
                .contains(&text)
        );
        assert!(ctx.memory(|memory| memory.has_focus(Id::new("project search"))));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quick_search_a03_native_viewport_closes_without_changing_its_owner() {
        use std::{cell::RefCell, rc::Rc};

        let Fixture {
            mut workspace,
            exact,
            text,
            ..
        } = fixture();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        workspace.preferences.show_quick_search = false;
        workspace.quick_search.query = "Blue café".into();
        let popup_input = Rc::new(RefCell::new((Vec::new(), false)));
        let popup_parent = Rc::new(RefCell::new(None));
        egui::Context::set_immediate_viewport_renderer({
            let popup_input = popup_input.clone();
            let popup_parent = popup_parent.clone();
            move |ctx, viewport| {
                assert_eq!(viewport.builder.title.as_deref(), Some("Quick Search"));
                let (events, close) = std::mem::take(&mut *popup_input.borrow_mut());
                let ids = viewport.ids;
                *popup_parent.borrow_mut() = Some(ids.parent);
                let mut input = RawInput {
                    events,
                    viewport_id: ids.this,
                    ..Default::default()
                };
                input.viewports.insert(
                    ids.this,
                    egui::ViewportInfo {
                        parent: Some(ids.parent),
                        events: close
                            .then_some(egui::ViewportEvent::Close)
                            .into_iter()
                            .collect(),
                        ..Default::default()
                    },
                );
                let _ = ctx.run_ui(input, viewport.viewport_ui_cb);
            }
        });
        let draw = |workspace: &mut Workspace, events| {
            frame(&ctx, events, |ui| {
                workspace.quick_search_shortcuts(ui.ctx(), ui.available_width());
                workspace.draw_quick_search_popup(ui.ctx());
            })
        };
        workspace.selected = Some(text);
        draw(
            &mut workspace,
            vec![key(Key::G, Modifiers::CTRL | Modifiers::ALT)],
        );
        assert_eq!(workspace.quick_search.presentation, Presentation::Popup);
        assert_eq!(*popup_parent.borrow(), Some(egui::ViewportId::ROOT));
        assert_ne!(
            native_viewport(egui::ViewportId::ROOT),
            egui::ViewportId::ROOT
        );

        popup_input.borrow_mut().0 = vec![key(Key::W, Modifiers::COMMAND)];
        draw(&mut workspace, vec![]);
        assert_eq!(workspace.quick_search.presentation, Presentation::Idle);
        assert_eq!(workspace.quick_search.query, "Blue café");
        assert_eq!(workspace.selected, Some(text));

        draw(
            &mut workspace,
            vec![key(Key::G, Modifiers::CTRL | Modifiers::ALT)],
        );
        popup_input.borrow_mut().1 = true;
        draw(&mut workspace, vec![]);
        assert_eq!(workspace.quick_search.presentation, Presentation::Idle);
        assert_eq!(workspace.quick_search.query, "Blue café");
        assert_eq!(workspace.selected, Some(text));

        draw(
            &mut workspace,
            vec![key(Key::G, Modifiers::CTRL | Modifiers::ALT)],
        );
        popup_input.borrow_mut().0 = vec![key(Key::Enter, Modifiers::NONE)];
        draw(&mut workspace, vec![]);
        assert_eq!(workspace.quick_search.presentation, Presentation::Idle);
        assert_eq!(workspace.selected, Some(exact));
    }
}
