use std::{cmp::Ordering, collections::BTreeMap};

use eframe::egui;
use scribbler::progress::{
    HistoryGrouping, HistoryReviewOptions, HistoryTarget, HistoryUnit, MonthStatistic,
    WritingProgress,
};
use time::Date;

use super::{Workspace, history_csv};
use history_csv::{Summary, display_target, parse_date};

const SCOPES: [&str; 3] = ["Draft", "Elsewhere", "Total"];
const GROUPINGS: [(HistoryGrouping, &str); 3] = [
    (HistoryGrouping::MonthsAndDays, "Months and Days"),
    (HistoryGrouping::MonthsOnly, "Months Only"),
    (HistoryGrouping::DaysOnly, "Days Only"),
];
const UNITS: [(HistoryUnit, &str); 2] = [
    (HistoryUnit::Words, "Words"),
    (HistoryUnit::Characters, "Characters"),
];
const STATISTICS: [(MonthStatistic, &str); 3] = [
    (MonthStatistic::Average, "Average"),
    (MonthStatistic::Minimum, "Minimum"),
    (MonthStatistic::Maximum, "Maximum"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RowId {
    Month(Date),
    Day { date: Date, record: usize },
}

impl RowId {
    fn date(self) -> Date {
        match self {
            Self::Month(date) | Self::Day { date, .. } => date,
        }
    }

    fn is_month(self) -> bool {
        matches!(self, Self::Month(_))
    }
}

#[derive(Clone, Copy)]
enum Details {
    Month(Aggregate),
    Day {
        cumulative: Option<i64>,
        target: Option<HistoryTarget>,
    },
}

#[derive(Clone, Copy)]
struct Row {
    id: RowId,
    counts: [i128; 3],
    details: Details,
}

#[derive(Clone, Copy, Default)]
struct Aggregate {
    days: i128,
    scopes: [Summary; 3],
}

impl Aggregate {
    fn add(&mut self, counts: [i128; 3]) {
        for (scope, value) in self.scopes.iter_mut().zip(counts) {
            scope.add(value, self.days == 0);
        }
        self.days += 1;
    }

    fn sums(self) -> [i128; 3] {
        self.scopes.map(|scope| scope.sum)
    }

    fn statistics(self, statistic: MonthStatistic) -> [i128; 3] {
        let index = match statistic {
            MonthStatistic::Average => 0,
            MonthStatistic::Minimum => 1,
            MonthStatistic::Maximum => 2,
        };
        self.scopes
            .map(|scope| scope.statistics(self.days.max(1))[index])
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum SortColumn {
    #[default]
    Date,
    Counts(usize),
}

#[derive(Default)]
pub(crate) struct Review {
    column: SortColumn,
    ascending: bool,
    selected: Option<RowId>,
}

impl Review {
    fn sort_by(&mut self, column: SortColumn) {
        if self.column == column {
            self.ascending = !self.ascending;
        } else {
            self.column = column;
            self.ascending = false;
        }
    }

    fn date_order(&self, left: RowId, right: RowId) -> Ordering {
        let left_date = left.date();
        let right_date = right.date();
        let left_month = (left_date.year(), left_date.month());
        let right_month = (right_date.year(), right_date.month());
        let direction = |order: Ordering| {
            if self.column == SortColumn::Date && self.ascending {
                order
            } else {
                order.reverse()
            }
        };
        direction(left_month.cmp(&right_month))
            .then_with(|| right.is_month().cmp(&left.is_month()))
            .then_with(|| direction(left_date.cmp(&right_date)))
    }

    fn rows(
        &self,
        progress: &WritingProgress,
        options: HistoryReviewOptions,
    ) -> (Vec<Row>, Aggregate) {
        let mut rows = Vec::new();
        let mut overall = Aggregate::default();
        let mut months = BTreeMap::<Date, Aggregate>::new();
        let mut add = |date: Date, record, draft, elsewhere, cumulative, target| {
            let draft = i128::from(draft);
            let elsewhere = i128::from(elsewhere);
            let counts = [draft, elsewhere, draft + elsewhere];
            overall.add(counts);
            if options.grouping != HistoryGrouping::DaysOnly {
                months.entry(month_start(date)).or_default().add(counts);
            }
            if options.grouping != HistoryGrouping::MonthsOnly {
                rows.push(Row {
                    id: RowId::Day { date, record },
                    counts,
                    details: Details::Day { cumulative, target },
                });
            }
        };
        for (date, row) in &progress.daily_history {
            if let Some(date) = parse_date(date) {
                let (draft, elsewhere, cumulative) = match options.unit {
                    HistoryUnit::Words => (
                        row.draft.words,
                        row.elsewhere.words,
                        row.cumulative_draft.as_ref().map(|count| count.words),
                    ),
                    HistoryUnit::Characters => (
                        row.draft.characters,
                        row.elsewhere.characters,
                        row.cumulative_draft.as_ref().map(|count| count.characters),
                    ),
                };
                add(date, 0, draft, elsewhere, cumulative, row.session_target);
            }
        }
        for (date, records) in &progress.imported_daily_history {
            let Some(date) = parse_date(date) else {
                continue;
            };
            for (index, row) in records.iter().enumerate() {
                let (draft, elsewhere, cumulative) = match options.unit {
                    HistoryUnit::Words => {
                        (row.draft_words, row.elsewhere_words, row.cumulative_words)
                    }
                    HistoryUnit::Characters => (
                        row.draft_characters,
                        row.elsewhere_characters,
                        row.cumulative_characters,
                    ),
                };
                add(
                    date,
                    index + 1,
                    draft.unwrap_or(0),
                    elsewhere.unwrap_or(0),
                    cumulative,
                    row.session_target,
                );
            }
        }
        rows.extend(months.into_iter().map(|(month, summary)| Row {
            id: RowId::Month(month),
            counts: summary.sums(),
            details: Details::Month(summary),
        }));
        rows.sort_by(|left, right| {
            let numeric = match self.column {
                SortColumn::Date => Ordering::Equal,
                SortColumn::Counts(index) if self.ascending => {
                    left.counts[index].cmp(&right.counts[index])
                }
                SortColumn::Counts(index) => right.counts[index].cmp(&left.counts[index]),
            };
            numeric.then_with(|| self.date_order(left.id, right.id))
        });
        (rows, overall)
    }

    fn change_options(
        &mut self,
        progress: &WritingProgress,
        previous: HistoryReviewOptions,
        next: HistoryReviewOptions,
    ) {
        if previous.grouping != next.grouping {
            self.selected = None;
        } else if previous.unit != next.unit
            && let Some(selected) = self.selected
        {
            let (before, _) = self.rows(progress, previous);
            let (after, _) = self.rows(progress, next);
            self.selected = before
                .iter()
                .position(|row| row.id == selected)
                .and_then(|index| after.get(index))
                .map(|row| row.id);
        }
    }
}

fn month_start(date: Date) -> Date {
    Date::from_calendar_date(date.year(), date.month(), 1).expect("valid month start")
}

impl Workspace {
    pub(super) fn writing_history_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut review) = self.writing_history_review.take() else {
            return;
        };
        let mut open = true;
        let empty_history = WritingProgress::default();
        let progress = self.project.targets.as_ref().unwrap_or(&empty_history);
        let previous = progress.history_review;
        let mut options = previous;
        let mut export = None;
        egui::Window::new("Writing History")
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                review.show(ui, progress, &mut options);
                export = history_csv::controls(ui, progress);
            });
        self.writing_history_review = open.then_some(review);

        if let Some(options) = export {
            // Keep the export snapshot independent of review preferences.
            let progress = progress.clone();
            self.save_writing_history(&progress, &options, |name| {
                rfd::FileDialog::new()
                    .set_title("Export Writing History")
                    .set_file_name(name)
                    .add_filter("CSV", &["csv"])
                    .save_file()
            });
        }
        if options != previous {
            self.project
                .targets
                .get_or_insert(empty_history)
                .history_review = options;
            self.edited();
        }
    }
}

impl Review {
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        progress: &WritingProgress,
        options: &mut HistoryReviewOptions,
    ) {
        let previous = *options;
        ui.horizontal_wrapped(|ui| {
            choose(ui, "Grouping", &mut options.grouping, GROUPINGS);
            choose(ui, "Unit", &mut options.unit, UNITS);
        });
        self.change_options(progress, previous, *options);
        let mut sort = None;
        let (rows, overall) = self.rows(progress, *options);
        let locale = DateLabels::new();
        show_summary(ui, overall, MonthStatistic::Average, false);

        egui::ScrollArea::both()
            .max_height(260.0)
            .min_scrolled_height(72.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("writing-history-rows")
                    .striped(true)
                    .min_col_width(75.0)
                    .show(ui, |ui| {
                        let columns = [
                            SortColumn::Date,
                            SortColumn::Counts(0),
                            SortColumn::Counts(1),
                            SortColumn::Counts(2),
                        ];
                        for (column, label) in
                            columns
                                .into_iter()
                                .zip(["Date", "Draft", "Elsewhere", "Total"])
                        {
                            let heading = if self.column == column {
                                format!("{label} {}", if self.ascending { "↑" } else { "↓" })
                            } else {
                                label.to_owned()
                            };
                            if ui.button(heading).clicked() {
                                sort = Some(column);
                            }
                        }
                        ui.end_row();
                        for row in &rows {
                            let month = row.id.is_month();
                            let date = egui::RichText::new(locale.format(row.id.date(), month));
                            let date = if month { date.strong() } else { date };
                            let counts = row.counts.map(|count| {
                                let label = egui::RichText::new(count.to_string());
                                if month { label.strong() } else { label }
                            });
                            let selected = self.selected == Some(row.id);
                            for cell in [date].into_iter().chain(counts) {
                                if ui.selectable_label(selected, cell).clicked() {
                                    self.selected = Some(row.id);
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some(column) = sort {
            self.sort_by(column);
        }
        if let Some(row) = rows.iter().find(|row| Some(row.id) == self.selected) {
            ui.separator();
            ui.strong(locale.format(row.id.date(), row.id.is_month()));
            match row.details {
                Details::Month(summary) => {
                    choose(ui, "Per day", &mut options.statistic, STATISTICS);
                    show_summary(ui, summary, options.statistic, true);
                }
                Details::Day { cumulative, target } => {
                    egui::Grid::new("writing-history-day").show(ui, |ui| {
                        for (label, value) in SCOPES.into_iter().zip(row.counts) {
                            detail(ui, label, value);
                        }
                        detail(
                            ui,
                            "Cumulative Draft",
                            cumulative.map_or_else(|| "—".to_owned(), |count| count.to_string()),
                        );
                        detail(ui, "Session Target", display_target(target));
                    });
                }
            }
        } else {
            self.selected = None;
        }
    }
}

fn choose<T: Copy + PartialEq, const N: usize>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    choices: [(T, &str); N],
) {
    let current = choices
        .iter()
        .find(|(choice, _)| choice == value)
        .map_or("", |(_, label)| label);
    egui::ComboBox::from_label(label)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (choice, label) in choices {
                ui.selectable_value(value, choice, label);
            }
        });
}

fn detail(ui: &mut egui::Ui, label: &str, value: impl ToString) {
    ui.label(label);
    ui.label(value.to_string());
    ui.end_row();
}

fn show_summary(ui: &mut egui::Ui, summary: Aggregate, statistic: MonthStatistic, show_sums: bool) {
    ui.label(format!("Writing Days: {}", summary.days));
    egui::Grid::new(("writing-history-summary", show_sums)).show(ui, |ui| {
        ui.label("");
        for scope in SCOPES {
            ui.strong(scope);
        }
        ui.end_row();
        if show_sums {
            ui.label("Sum");
            for value in summary.sums() {
                ui.label(value.to_string());
            }
            ui.end_row();
        }
        let statistic_label = match statistic {
            MonthStatistic::Average => "Average per Writing Day",
            MonthStatistic::Minimum => "Minimum per Writing Day",
            MonthStatistic::Maximum => "Maximum per Writing Day",
        };
        ui.label(statistic_label);
        for value in summary.statistics(statistic) {
            ui.label(value.to_string());
        }
        ui.end_row();
    });
}

#[cfg(target_os = "macos")]
struct DateLabels {
    day: objc2::rc::Retained<objc2_foundation::NSDateFormatter>,
    month: objc2::rc::Retained<objc2_foundation::NSDateFormatter>,
}

#[cfg(target_os = "macos")]
impl DateLabels {
    fn new() -> Self {
        use objc2_foundation::{
            NSDateFormatter, NSDateFormatterStyle, NSLocale, NSTimeZone, ns_string,
        };

        let locale = NSLocale::autoupdatingCurrentLocale();
        let zone = NSTimeZone::timeZoneForSecondsFromGMT(0);
        let day = NSDateFormatter::new();
        day.setLocale(Some(&locale));
        day.setTimeZone(Some(&zone));
        day.setDateStyle(NSDateFormatterStyle::MediumStyle);
        day.setTimeStyle(NSDateFormatterStyle::NoStyle);
        let month = NSDateFormatter::new();
        month.setLocale(Some(&locale));
        month.setTimeZone(Some(&zone));
        month.setLocalizedDateFormatFromTemplate(ns_string!("yMMMM"));
        Self { day, month }
    }

    fn format(&self, date: Date, month: bool) -> String {
        let seconds = date.midnight().assume_utc().unix_timestamp();
        let date = objc2_foundation::NSDate::dateWithTimeIntervalSince1970(seconds as f64);
        let formatter = if month { &self.month } else { &self.day };
        formatter.stringFromDate(&date).to_string()
    }
}

#[cfg(not(target_os = "macos"))]
struct DateLabels;

#[cfg(not(target_os = "macos"))]
impl DateLabels {
    fn new() -> Self {
        Self
    }

    fn format(&self, date: Date, month: bool) -> String {
        if month {
            format!("{} {}", date.month(), date.year())
        } else {
            format!("{:.3} {}, {}", date.month(), date.day(), date.year())
        }
    }
}

#[cfg(test)]
mod tests;
