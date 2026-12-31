use std::collections::HashMap;

use eframe::egui::{self, Id, RichText};
use scribbler::{
    planning::{Book, Series, TimelineScope},
    project::Project,
};
use uuid::Uuid;

use super::{
    Page, PlanState, PlanningView,
    images::{ImagePreview, image_controls},
    dialog_buttons, planning_modal,
};
use crate::Workspace;

#[derive(Default)]
pub(super) struct SeriesView {
    dialog: Option<Dialog>,
    preview: ImagePreview,
    covers: HashMap<Uuid, ImagePreview>,
}

enum Dialog {
    Rename(String),
    Book(Box<Book>),
}

pub(super) enum SeriesCommand {
    Enable,
    Reorder { id: Uuid, offset: isize },
}

impl SeriesView {
    pub(super) fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }
}

impl PlanningView {
    pub(super) fn choose_scope(&mut self, scope: TimelineScope) {
        self.scope_override = true;
        self.set_scope(scope);
    }

    fn set_scope(&mut self, scope: TimelineScope) {
        if self.scope == scope {
            return;
        }
        self.scope = scope;
        self.heading_edit = None;
        self.selected = None;
        self.reveal = None;
        self.search.clear();
        self.filters = Default::default();
        self.outline_plotline = None;
    }

    pub(super) fn sync_scope(&mut self, project: &Project) {
        let Some(series) = &project.story_series else {
            self.scope_override = false;
            self.set_scope(TimelineScope::Main);
            return;
        };
        if let TimelineScope::Book(id) = self.scope
            && series.book(id).is_none()
        {
            self.scope_override = false;
        }
        if !self.scope_override {
            let book = series
                .manuscript_book
                .or_else(|| {
                    series
                        .books
                        .iter()
                        .find(|book| book.title == project.title)
                        .map(|book| book.id)
                })
                .or_else(|| series.books.first().map(|book| book.id));
            self.set_scope(book.map_or(TimelineScope::Main, TimelineScope::Book));
        }
    }

    pub(super) fn show_scope(&mut self, ui: &mut egui::Ui, project: &Project) {
        self.sync_scope(project);
        let Some(series) = &project.story_series else {
            return;
        };
        if self.page == Page::Series {
            return;
        }
        let mut scope = self.scope;
        let selected = match self.scope {
            TimelineScope::Main => format!("Series · {}", series.title),
            TimelineScope::Book(id) => series
                .book(id)
                .map_or_else(|| "Book".into(), |book| book.title.clone()),
        };
        let choices = |ui: &mut egui::Ui| {
            ui.selectable_value(
                &mut scope,
                TimelineScope::Main,
                format!("Series · {}", series.title),
            );
            for book in &series.books {
                ui.selectable_value(&mut scope, TimelineScope::Book(book.id), &book.title);
            }
        };
        if self.page == Page::Outline {
            crate::compact_dropdown(ui, "outline planning scope", &selected, "Planning scope", choices);
        } else {
            egui::ComboBox::from_label("Planning scope")
                .selected_text(selected)
                .show_ui(ui, choices);
        }
        if scope != self.scope {
            self.choose_scope(scope);
        }
    }

    pub(super) fn show_series(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
    ) -> Option<SeriesCommand> {
        let Some(series) = &project.story_series else {
            ui.label("Plan each book and the series arc in separate timelines with shared Binder documents.");
            if ui.button("Start Series").clicked() {
                return Some(SeriesCommand::Enable);
            }
            return None;
        };
        let mut command = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading(&series.title);
            if ui.button("Rename Series…").clicked() {
                self.series.dialog = Some(Dialog::Rename(series.title.clone()));
            }
            if ui.button("Series Timeline").clicked() {
                self.choose_scope(TimelineScope::Main);
                self.show_planning_page(Page::Timeline);
            }
            if ui.button("Add Book…").clicked() {
                self.series.dialog = Some(Dialog::Book(Box::new(Book::new(String::new()))));
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("series books")
            .show(ui, |ui| {
                for (index, book) in series.books.iter().enumerate() {
                    ui.push_id(book.id, |ui| {
                        ui.horizontal_top(|ui| {
                            if let Some(cover) = &book.cover {
                                self.series
                                    .covers
                                    .entry(book.id)
                                    .or_default()
                                    .show(ui, project, cover);
                            }
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&book.title).strong().size(19.0));
                                if !book.genre.is_empty() {
                                    ui.weak(&book.genre);
                                }
                                if !book.premise.is_empty() {
                                    ui.label(&book.premise);
                                }
                                if !book.theme.is_empty() {
                                    ui.label(format!("Theme · {}", book.theme));
                                }
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button("Book Timeline").clicked() {
                                        self.choose_scope(TimelineScope::Book(book.id));
                                        self.show_planning_page(Page::Timeline);
                                    }
                                    if ui.button("Edit Book…").clicked() {
                                        self.series.dialog =
                                            Some(Dialog::Book(Box::new(book.clone())));
                                    }
                                    for (label, valid, offset) in [
                                        ("Move Book Up", index > 0, -1),
                                        ("Move Book Down", index + 1 < series.books.len(), 1),
                                    ] {
                                        if ui.add_enabled(valid, egui::Button::new(label)).clicked()
                                        {
                                            command = Some(SeriesCommand::Reorder {
                                                id: book.id,
                                                offset,
                                            });
                                        }
                                    }
                                });
                            });
                        });
                        ui.separator();
                    });
                }
            });
        command
    }
}

impl SeriesView {
    pub(super) fn draw_dialog(
        &mut self,
        ctx: &egui::Context,
        project: &Project,
    ) -> Option<PlanState> {
        let series = project.story_series.as_ref()?;
        let dialog = self.dialog.as_mut()?;
        let response = planning_modal(ctx, Id::new("series planning dialog"), |ui| match dialog {
            Dialog::Rename(title) => {
                ui.heading("Rename Series");
                ui.label("Series title");
                ui.text_edit_singleline(title);
                dialog_buttons(ui, !title.trim().is_empty(), "Save Series")
            }
            Dialog::Book(book) => {
                ui.heading(if series.book(book.id).is_some() {
                    "Edit Book"
                } else {
                    "New Book"
                });
                ui.label("Book title");
                ui.text_edit_singleline(&mut book.title);
                ui.label("Genre");
                ui.text_edit_singleline(&mut book.genre);
                ui.label("Premise");
                ui.text_edit_multiline(&mut book.premise);
                ui.label("Theme");
                ui.text_edit_multiline(&mut book.theme);
                ui.label("Cover");
                image_controls(ui, project, &mut book.cover, &mut self.preview);
                dialog_buttons(ui, !book.title.trim().is_empty(), "Save Book")
            }
        });
        let (cancel, save) = response.inner;
        if save {
            let mut plan = PlanState::capture(project);
            let series = plan.series.as_mut().expect("series checked above");
            match self.dialog.take().expect("active dialog") {
                Dialog::Rename(title) => series.title = title.trim().to_owned(),
                Dialog::Book(mut book) => {
                    book.title = book.title.trim().to_owned();
                    if let Some(existing) = series.book_mut(book.id) {
                        *existing = *book;
                    } else {
                        series.books.push(*book);
                    }
                }
            }
            return Some(plan);
        }
        if cancel || response.should_close() {
            self.dialog = None;
        }
        None
    }
}

impl Workspace {
    pub(super) fn run_series_command(&mut self, command: SeriesCommand) {
        let mut plan = PlanState::capture(&self.project);
        match command {
            SeriesCommand::Enable if plan.series.is_none() => {
                let title = self.project.title.trim();
                let title = if title.is_empty() { "Untitled" } else { title };
                let mut first = Book::new(title.into());
                first.timeline = plan.timeline.take();
                let id = first.id;
                plan.series = Some(Series {
                    title: format!("{title} Series"),
                    books: vec![first],
                    manuscript_book: Some(id),
                });
                self.commit_plan(plan);
                self.planning_view.choose_scope(TimelineScope::Book(id));
            }
            SeriesCommand::Reorder { id, offset } => {
                let Some(series) = &mut plan.series else {
                    return;
                };
                let Some(from) = series.books.iter().position(|book| book.id == id) else {
                    return;
                };
                let Some(to) = from
                    .checked_add_signed(offset)
                    .filter(|to| *to < series.books.len())
                else {
                    return;
                };
                series.books.swap(from, to);
                self.commit_plan(plan);
            }
            SeriesCommand::Enable => {}
        }
    }
}

#[cfg(test)]
mod tests;
