use std::{collections::BTreeMap, fmt::Write as _, io, path::PathBuf};

use eframe::egui;
use scribbler::{
    progress::{DailyCounts, HistoryTarget, HistoryTargetUnit, Unit, WritingProgress},
    project_templates,
};
use time::{Date, macros::format_description};

const UNITS: [(Unit, &str); 2] = [(Unit::Words, "Words"), (Unit::Characters, "Characters")];
const SCOPES: [&str; 3] = ["Draft", "Elsewhere", "Total"];
const DAILY_FIELDS: [&str; 4] = ["Draft", "Elsewhere", "Total", "Cumulative Draft"];
const MONTHLY_STATISTICS: [&str; 3] = ["Average", "Minimum", "Maximum"];

#[derive(Clone)]
pub(super) struct ExportOptions {
    pub(super) monthly: bool,
    daily_fields: [[bool; 4]; 2],
    session_target: bool,
    monthly_fields: [[bool; 3]; 2],
    monthly_statistics: [bool; 3],
    writing_days: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            monthly: false,
            daily_fields: [[true; 4]; 2],
            session_target: true,
            monthly_fields: [[true; 3]; 2],
            monthly_statistics: [true; 3],
            writing_days: true,
        }
    }
}

pub(super) fn controls(ui: &mut egui::Ui, history: &WritingProgress) -> Option<ExportOptions> {
    if !has_dated_history(history) {
        ui.add_enabled(false, egui::Button::new("Export CSV"));
        return None;
    }

    ui.collapsing("Export CSV", |ui| {
        let id = ui.id().with("writing-history-csv-options");
        let mut options =
            ui.data_mut(|data| data.get_temp::<ExportOptions>(id).unwrap_or_default());
        ui.horizontal(|ui| {
            ui.radio_value(&mut options.monthly, false, "Daily");
            ui.radio_value(&mut options.monthly, true, "Monthly");
        });
        if options.monthly {
            ui.checkbox(&mut options.writing_days, "Writing Days");
            column_controls(ui, &mut options.monthly_fields, SCOPES);
            ui.horizontal_wrapped(|ui| {
                for (selected, label) in options
                    .monthly_statistics
                    .iter_mut()
                    .zip(MONTHLY_STATISTICS)
                {
                    ui.checkbox(selected, label);
                }
            });
        } else {
            column_controls(ui, &mut options.daily_fields, DAILY_FIELDS);
            ui.checkbox(&mut options.session_target, "Session Target");
        }
        ui.data_mut(|data| data.insert_temp(id, options.clone()));
        ui.button("Save CSV…").clicked().then_some(options)
    })
    .body_returned
    .flatten()
}

fn column_controls<const N: usize>(
    ui: &mut egui::Ui,
    fields: &mut [[bool; N]; 2],
    labels: [&str; N],
) {
    for (selected, (_, unit)) in fields.iter_mut().zip(UNITS) {
        ui.horizontal_wrapped(|ui| {
            ui.strong(unit);
            for (selected, label) in selected.iter_mut().zip(labels) {
                ui.push_id((unit, label), |ui| ui.checkbox(selected, label));
            }
        });
    }
}

pub(super) fn save(
    title: &str,
    history: &WritingProgress,
    options: &ExportOptions,
    choose: impl FnOnce(&str) -> Option<PathBuf>,
) -> io::Result<()> {
    if !has_dated_history(history) {
        return Ok(());
    }
    let name = format!("{} Writing History.csv", title.replace(['/', '\\'], "-"));
    if let Some(path) = choose(&name) {
        let csv = render(history, options, &Locale::new(None));
        project_templates::publish_bytes(&path, csv.as_bytes(), true)?;
    }
    Ok(())
}

pub(super) fn display_target(target: Option<HistoryTarget>) -> String {
    match target {
        Some(target) if target.amount > 0 => Locale::new(None).target(target),
        _ => "—".to_owned(),
    }
}

pub(super) fn has_dated_history(history: &WritingProgress) -> bool {
    dated_records(history).next().is_some()
}

fn dated_records(history: &WritingProgress) -> impl Iterator<Item = (Date, DailyCounts)> {
    history
        .dated_history()
        .filter_map(|(date, day)| parse_date(date).map(|date| (date, day)))
}

pub(super) fn parse_date(date: &str) -> Option<Date> {
    Date::parse(date, format_description!("[year]-[month]-[day]")).ok()
}

fn counts(day: &DailyCounts, unit: Unit) -> [i128; 4] {
    let draft = i128::from(day.draft.value(unit).unwrap_or_default());
    let elsewhere = i128::from(day.elsewhere.value(unit).unwrap_or_default());
    [
        draft,
        elsewhere,
        draft + elsewhere,
        i128::from(
            day.cumulative_draft
                .unwrap_or_default()
                .value(unit)
                .unwrap_or_default(),
        ),
    ]
}

fn headings<const N: usize>(
    fields: &[[bool; N]; 2],
) -> impl Iterator<Item = (usize, usize, String)> {
    let qualify = (0..SCOPES.len())
        .filter(|&scope| fields.iter().any(|unit| unit[scope]))
        .count()
        > 1;
    fields.iter().enumerate().flat_map(move |(unit, fields)| {
        fields
            .iter()
            .enumerate()
            .filter(|&(_, &selected)| selected)
            .map(move |(scope, _)| {
                let unit_name = UNITS[unit].1;
                let name = if qualify || scope == SCOPES.len() {
                    format!("{} {unit_name}", DAILY_FIELDS[scope])
                } else {
                    unit_name.to_owned()
                };
                (unit, scope, name)
            })
    })
}

fn render(history: &WritingProgress, options: &ExportOptions, locale: &Locale) -> String {
    let mut out = String::new();
    if options.monthly {
        render_monthly(&mut out, history, options);
    } else {
        let columns: Vec<_> = headings(&options.daily_fields).collect();
        let mut header = vec!["Date".to_owned()];
        header.extend(columns.iter().map(|(_, _, label)| label.clone()));
        if options.session_target {
            header.push("Session Target".to_owned());
        }
        append_row(&mut out, &header);
        let mut records: Vec<_> = dated_records(history).collect();
        records.sort_by_key(|(date, _)| *date);
        for (date, day) in records {
            let units = UNITS.map(|(unit, _)| counts(&day, unit));
            let mut row = vec![locale.date(date)];
            row.extend(
                columns
                    .iter()
                    .map(|&(unit, scope, _)| units[unit][scope].to_string()),
            );
            if options.session_target {
                row.push(match day.session_target {
                    Some(target) if target.amount > 0 => locale.target(target),
                    _ => "-".to_owned(),
                });
            }
            append_row(&mut out, &row);
        }
    }
    out
}

#[derive(Clone, Copy, Default)]
pub(super) struct Summary {
    pub(super) sum: i128,
    min: i128,
    max: i128,
}

impl Summary {
    pub(super) fn add(&mut self, value: i128, first: bool) {
        self.sum += value;
        if first {
            self.min = value;
            self.max = value;
        } else {
            self.min = self.min.min(value);
            self.max = self.max.max(value);
        }
    }

    pub(super) fn statistics(self, days: i128) -> [i128; 3] {
        let whole = self.sum / days;
        let remainder = self.sum % days;
        let average = if remainder.abs() * 2 >= days {
            whole + self.sum.signum()
        } else {
            whole
        };
        [average, self.min, self.max]
    }
}

fn render_monthly(out: &mut String, history: &WritingProgress, options: &ExportOptions) {
    let mut months = BTreeMap::<_, (i128, [[Summary; 3]; 2])>::new();
    for (date, day) in dated_records(history) {
        let (days, summaries) = months
            .entry((date.year(), u8::from(date.month())))
            .or_default();
        *days += 1;
        for ((unit, _), series) in UNITS.into_iter().zip(summaries) {
            for (summary, value) in series.iter_mut().zip(counts(&day, unit)) {
                summary.add(value, *days == 1);
            }
        }
    }
    let columns: Vec<_> = headings(&options.monthly_fields).collect();
    let mut header = vec!["Date".to_owned()];
    if options.writing_days {
        header.push("Writing Days".to_owned());
    }
    for (_, _, label) in &columns {
        header.push(label.clone());
        for (selected, statistic) in options
            .monthly_statistics
            .into_iter()
            .zip(MONTHLY_STATISTICS)
        {
            if selected {
                header.push(format!("{label} {statistic}"));
            }
        }
    }
    append_row(out, &header);

    for ((year, month), (days, summaries)) in months {
        let mut row = vec![format!("{month:02}/{year:04}")];
        if options.writing_days {
            row.push(days.to_string());
        }
        for &(unit, scope, _) in &columns {
            let summary = summaries[unit][scope];
            row.push(summary.sum.to_string());
            for (selected, value) in options
                .monthly_statistics
                .into_iter()
                .zip(summary.statistics(days))
            {
                if selected {
                    row.push(value.to_string());
                }
            }
        }
        append_row(out, &row);
    }
}

fn append_row(out: &mut String, row: &[String]) {
    if !out.is_empty() {
        out.push('\n');
    }
    for (index, field) in row.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        if field.contains([',', '"', '\r', '\n']) {
            let _ = write!(out, "\"{}\"", field.replace('"', "\"\""));
        } else {
            out.push_str(field);
        }
    }
}

#[cfg(target_os = "macos")]
struct Locale {
    date: objc2::rc::Retained<objc2_foundation::NSDateFormatter>,
    number: objc2::rc::Retained<objc2_foundation::NSNumberFormatter>,
}

#[cfg(target_os = "macos")]
impl Locale {
    fn new(identifier: Option<&str>) -> Self {
        use objc2_foundation::{
            NSDateFormatter, NSDateFormatterStyle, NSLocale, NSNumberFormatter,
            NSNumberFormatterStyle, NSString, NSTimeZone,
        };

        let locale = identifier
            .map(|identifier| NSLocale::localeWithLocaleIdentifier(&NSString::from_str(identifier)))
            .unwrap_or_else(NSLocale::autoupdatingCurrentLocale);
        let date = NSDateFormatter::new();
        date.setLocale(Some(&locale));
        date.setDateStyle(NSDateFormatterStyle::ShortStyle);
        date.setTimeStyle(NSDateFormatterStyle::NoStyle);
        date.setTimeZone(Some(&NSTimeZone::timeZoneForSecondsFromGMT(0)));
        let number = NSNumberFormatter::new();
        number.setLocale(Some(&locale));
        number.setNumberStyle(NSNumberFormatterStyle::DecimalStyle);
        Self { date, number }
    }

    fn date(&self, date: Date) -> String {
        let seconds = date.midnight().assume_utc().unix_timestamp();
        let date = objc2_foundation::NSDate::dateWithTimeIntervalSince1970(seconds as f64);
        self.date.stringFromDate(&date).to_string()
    }

    fn number(&self, amount: i64) -> String {
        let number = objc2_foundation::NSNumber::numberWithLongLong(amount);
        self.number
            .stringFromNumber(&number)
            .map(|value| value.to_string())
            .unwrap_or_else(|| amount.to_string())
    }
}

#[cfg(not(target_os = "macos"))]
struct Locale;

#[cfg(not(target_os = "macos"))]
impl Locale {
    fn new(_identifier: Option<&str>) -> Self {
        Self
    }

    fn date(&self, date: Date) -> String {
        format!(
            "{}/{}/{:02}",
            u8::from(date.month()),
            date.day(),
            date.year().rem_euclid(100)
        )
    }

    fn number(&self, amount: i64) -> String {
        let digits = amount.to_string();
        let mut grouped = String::new();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(digit);
        }
        grouped
    }
}

impl Locale {
    fn target(&self, target: HistoryTarget) -> String {
        let label = match (target.unit, target.amount) {
            (HistoryTargetUnit::Words, 1) => "word",
            (HistoryTargetUnit::Words, _) => "words",
            (HistoryTargetUnit::Characters, 1) => "character",
            (HistoryTargetUnit::Characters, _) => "characters",
            (HistoryTargetUnit::Pages, 1) => "page",
            (HistoryTargetUnit::Pages, _) => "pages",
        };
        format!("{} {label}", self.number(target.amount))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod import_tests;
