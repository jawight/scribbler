use std::{
    collections::{HashMap, HashSet},
    io,
    path::Path,
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    group_views::{OutlineCountColumns, OutlineCounts},
    metadata::{FieldDefinition, FieldValue, choice_name},
    progress::{Counts, Goal, Unit},
    project::{Item, ItemTimestamp, Project},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TableFormat {
    #[default]
    Csv,
    Tsv,
    Semicolon,
}

impl TableFormat {
    pub const ALL: [Self; 3] = [Self::Csv, Self::Tsv, Self::Semicolon];

    pub fn name(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Semicolon => "Semicolon-Separated",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Semicolon => "txt",
        }
    }

    fn delimiter(self) -> char {
        match self {
            Self::Csv => ',',
            Self::Tsv => '\t',
            Self::Semicolon => ';',
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TableEncoding {
    #[default]
    Utf8,
    MacRoman,
    Windows1252,
}

impl TableEncoding {
    pub const ALL: [Self; 3] = [Self::Utf8, Self::MacRoman, Self::Windows1252];

    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "Unicode (UTF-8)",
            Self::MacRoman => "Western (Mac Roman)",
            Self::Windows1252 => "Western (Windows Latin 1)",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ExportOptions {
    pub format: TableFormat,
    pub encoding: TableEncoding,
    pub visible_columns_only: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: TableFormat::default(),
            encoding: TableEncoding::default(),
            visible_columns_only: true,
        }
    }
}

const EXTRA_HEADERS: [&str; 11] = [
    "Words",
    "Characters",
    "Include In Compile",
    "Target",
    "Target Type",
    "Progress",
    "Total Words",
    "Total Characters",
    "Keywords",
    "Total Target",
    "Total Progress",
];

/// Exports one row per supplied item, preserving the first occurrence of each ID.
pub fn export(
    project: &Project,
    ids: &[Uuid],
    options: ExportOptions,
    destination: &Path,
) -> io::Result<()> {
    export_from_pane(project, ids, options, destination, false, None)
}

pub fn export_from_pane(
    project: &Project,
    ids: &[Uuid],
    options: ExportOptions,
    destination: &Path,
    secondary: bool,
    compile_only_counts: Option<bool>,
) -> io::Result<()> {
    let mut seen = HashSet::new();
    let items = ids
        .iter()
        .filter(|&&id| seen.insert(id))
        .map(|&id| {
            project.get(id).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Outliner item {id} no longer exists."),
                )
            })
        })
        .collect::<io::Result<Vec<_>>>()?;

    let all = !options.visible_columns_only;
    let columns = project.group_views.outline_columns;
    let created = all || columns.created_date;
    let modified = all || columns.modified_date;
    let count_columns = project.group_views.outline_count_columns[usize::from(secondary)];
    let visibility = count_columns.visibility();
    let show_counts = all || visibility.into_iter().any(|visible| visible);
    let show_totals = all || count_columns.total_words || count_columns.total_characters;
    let mut counts = OutlineCounts::new(compile_only_counts.unwrap_or(columns.compile_only_totals));
    let fields = if all {
        project.metadata.fields.as_slice()
    } else {
        &[]
    };
    let mut table = Table {
        text: String::new(),
        delimiter: options.format.delimiter(),
        first_cell: true,
    };
    for title in ["Title", "Synopsis", "Label", "Status", "Section Type"] {
        table.cell(title);
    }
    if created {
        table.cell("Created Date");
    }
    if modified {
        table.cell("Modified Date");
    }
    if all {
        for title in EXTRA_HEADERS {
            table.cell(title);
        }
        for field in fields {
            table.cell(&field.name);
        }
    } else {
        for (visible, heading) in visibility.into_iter().zip(OutlineCountColumns::HEADINGS) {
            if visible {
                table.cell(heading);
            }
        }
    }

    let mut totals = HashMap::new();
    for item in items {
        table.text.push('\n');
        table.first_cell = true;
        table.cell(&item.title);
        table.cell(item.synopsis.as_deref().unwrap_or_default());
        table.cell(project.metadata.label_name(item).unwrap_or("No Label"));
        table.cell(project.metadata.status_name(item).unwrap_or("No Status"));
        table.cell(project.section_name(item.id).unwrap_or("Section"));
        if created {
            table.cell(&date(item.created_at.as_ref()));
        }
        if modified {
            table.cell(&date(item.modified_at.as_ref()));
        }
        if show_counts {
            let row_counts = counts.values(item, show_totals);
            if all {
                table.extra_cells(project, item, row_counts, &mut totals);
                for field in fields {
                    table.cell(custom_value(item, field));
                }
            } else {
                for (visible, count) in visibility.into_iter().zip(row_counts) {
                    if visible {
                        table.cell(&count.to_string());
                    }
                }
            }
        }
    }
    crate::writing::write_output(&encode(&table.text, options.encoding)?, destination)
}

struct Table {
    text: String,
    delimiter: char,
    first_cell: bool,
}

impl Table {
    fn cell(&mut self, value: &str) {
        if !self.first_cell {
            self.text.push(self.delimiter);
        }
        self.first_cell = false;
        if value.is_empty() || value.contains([self.delimiter, '"', '\r', '\n']) {
            self.text.push('"');
            for ch in value.chars() {
                if ch == '"' {
                    self.text.push('"');
                }
                self.text.push(ch);
            }
            self.text.push('"');
        } else {
            self.text.push_str(value);
        }
    }

    fn extra_cells(
        &mut self,
        project: &Project,
        item: &Item,
        [words, characters, total_words, total_characters]: [i64; 4],
        totals: &mut HashMap<Uuid, Totals>,
    ) {
        let counts = Counts { words, characters };
        let goal = item_goal(project, item.id).unwrap_or(Goal {
            amount: 0,
            unit: Unit::Words,
        });
        let totals = subtree_totals(project, item, totals);
        let keywords = project
            .organization_state
            .iter()
            .flat_map(|organization| organization.item_keywords(item.id))
            .map(|keyword| keyword.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let (total_goal, total_progress) = totals.goal_cells();
        for value in [
            counts.words.to_string(),
            counts.characters.to_string(),
            flag(item.included).to_owned(),
            goal.amount.to_string(),
            unit_name(goal.unit).to_owned(),
            counts
                .value(goal.unit)
                .map(|actual| percent(actual, goal.amount))
                .unwrap_or_default(),
            total_words.to_string(),
            total_characters.to_string(),
            keywords,
            total_goal,
            total_progress,
        ] {
            self.cell(&value);
        }
    }
}

fn flag(value: bool) -> &'static str {
    if value { "Yes" } else { "No" }
}

fn unit_name(unit: Unit) -> &'static str {
    match unit {
        Unit::Words => "Words",
        Unit::Characters => "Characters",
        Unit::Pages => "Pages",
    }
}

fn percent(actual: i64, target: u64) -> String {
    if target == 0 {
        return "0%".to_owned();
    }
    let target = u128::from(target);
    let percent = (actual as u128 * 100 + target / 2) / target;
    format!("{percent}%")
}

fn item_goal(project: &Project, id: Uuid) -> Option<Goal> {
    project.targets.as_ref()?.item_goals.get(&id).copied()
}

#[derive(Clone, Copy, Default)]
struct Totals {
    counts: Counts,
    word_goal: u64,
    character_goal: u64,
}

impl Totals {
    fn goal_cells(self) -> (String, String) {
        match (self.word_goal, self.character_goal) {
            (words, 0) => (format!("{words} words"), percent(self.counts.words, words)),
            (0, chars) => (
                format!("{chars} characters"),
                percent(self.counts.characters, chars),
            ),
            (words, chars) => (format!("{words} words, {chars} characters"), String::new()),
        }
    }
}

fn subtree_totals(project: &Project, item: &Item, cache: &mut HashMap<Uuid, Totals>) -> Totals {
    if let Some(&value) = cache.get(&item.id) {
        return value;
    }
    let mut value = Totals {
        counts: Counts::from_text(&item.text),
        ..Totals::default()
    };
    if let Some(goal) = item_goal(project, item.id) {
        match goal.unit {
            Unit::Words => value.word_goal = goal.amount,
            Unit::Characters => value.character_goal = goal.amount,
            Unit::Pages => {}
        }
    }
    for child in &item.children {
        let child = subtree_totals(project, child, cache);
        value.counts.words = value.counts.words.saturating_add(child.counts.words);
        value.counts.characters = value
            .counts
            .characters
            .saturating_add(child.counts.characters);
        value.word_goal = value.word_goal.saturating_add(child.word_goal);
        value.character_goal = value.character_goal.saturating_add(child.character_goal);
    }
    cache.insert(item.id, value);
    value
}

fn custom_value<'a>(item: &'a Item, field: &'a FieldDefinition) -> &'a str {
    match item.metadata.custom.get(&field.id) {
        Some(FieldValue::Text(text) | FieldValue::Date(text)) => text,
        Some(FieldValue::Checkbox(value)) => flag(*value),
        Some(FieldValue::List(id)) => choice_name(&field.options, Some(*id)).unwrap_or_default(),
        None => "",
    }
}

fn date(timestamp: Option<&ItemTimestamp>) -> String {
    match timestamp {
        None => String::new(),
        Some(ItemTimestamp::UnixSeconds(seconds) | ItemTimestamp::UnixTime { seconds, .. }) => {
            unix_date(*seconds)
        }
        Some(ItemTimestamp::Imported(value)) => {
            #[cfg(target_os = "macos")]
            if let Some(date) = imported_offset_date(value) {
                return date;
            }
            let parts = value
                .get(..16)
                .and_then(|prefix| prefix.split_once([' ', 'T']))
                .and_then(|(date, time)| {
                    let (hour, minute) = time.split_once(':')?;
                    let (hour, minute) = (hour.parse::<u8>().ok()?, minute.parse::<u8>().ok()?);
                    (crate::metadata::valid_date(date) && hour < 24 && minute < 60)
                        .then_some((date, hour, minute))
                });
            let Some((date, hour, minute)) = parts else {
                return value.clone();
            };
            let period = if hour < 12 { "AM" } else { "PM" };
            let hour = (hour + 11) % 12 + 1;
            format!("{date}, {hour}:{minute:02}\u{202f}{period}")
        }
    }
}

#[cfg(target_os = "macos")]
fn date_formatter() -> objc2::rc::Retained<objc2_foundation::NSDateFormatter> {
    use objc2_foundation::{NSDateFormatter, NSLocale, ns_string};

    let formatter = NSDateFormatter::new();
    formatter.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(ns_string!(
        "en_US_POSIX"
    ))));
    formatter.setLenient(false);
    formatter
}

#[cfg(target_os = "macos")]
fn local_display_date(
    formatter: &objc2_foundation::NSDateFormatter,
    date: &objc2_foundation::NSDate,
) -> String {
    use objc2_foundation::ns_string;

    formatter.setDateFormat(Some(ns_string!("yyyy-MM-dd, h:mm\u{202f}a")));
    formatter.stringFromDate(date).to_string()
}

#[cfg(target_os = "macos")]
fn unix_date(seconds: u64) -> String {
    use objc2_foundation::NSDate;

    objc2::rc::autoreleasepool(|_| {
        let date = NSDate::dateWithTimeIntervalSince1970(seconds as f64);
        local_display_date(&date_formatter(), &date)
    })
}

#[cfg(target_os = "macos")]
fn imported_offset_date(value: &str) -> Option<String> {
    use objc2_foundation::{NSString, ns_string};

    let (date_time, offset) = value.get(..19).zip(value.get(19..))?;
    let offset = offset.trim();
    if !offset.starts_with(['+', '-', 'Z']) {
        return None;
    }
    objc2::rc::autoreleasepool(|_| {
        let formatter = date_formatter();
        formatter.setDateFormat(Some(ns_string!("yyyy-MM-dd HH:mm:ss XXXXX")));
        let date_time = date_time.replace('T', " ");
        let date =
            formatter.dateFromString(&NSString::from_str(&format!("{date_time} {offset}")))?;
        Some(local_display_date(&formatter, &date))
    })
}

#[cfg(not(target_os = "macos"))]
fn unix_date(seconds: u64) -> String {
    // Civil date from days since the Unix epoch, in UTC.
    let shifted = (seconds / 86_400) as i64 + 719_468;
    let era = shifted / 146_097;
    let era_day = shifted % 146_097;
    let era_year = (era_day - era_day / 1460 + era_day / 36_524 - era_day / 146_096) / 365;
    let year_day = era_day - (365 * era_year + era_year / 4 - era_year / 100);
    let shifted_month = (5 * year_day + 2) / 153;
    let day = year_day - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12 + 1;
    let year = era_year + era * 400 + i64::from(month <= 2);
    let hour = seconds / 3600 % 24;
    let minute = seconds / 60 % 60;
    let period = if hour < 12 { "AM" } else { "PM" };
    let hour = (hour + 11) % 12 + 1;
    format!("{year:04}-{month:02}-{day:02}, {hour}:{minute:02}\u{202f}{period}")
}

fn encode(text: &str, encoding: TableEncoding) -> io::Result<Vec<u8>> {
    if encoding == TableEncoding::Utf8 {
        let mut bytes = Vec::with_capacity(3 + text.len());
        bytes.extend_from_slice(b"\xef\xbb\xbf");
        bytes.extend_from_slice(text.as_bytes());
        return Ok(bytes);
    }
    text.chars()
        .map(|ch| {
            legacy_byte(ch, encoding).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, format!(
                    "Character U+{:04X} cannot be represented in {}. Choose UTF-8 to preserve it.",
                    u32::from(ch),
                    encoding.name(),
                ))
            })
        })
        .collect()
}

fn legacy_byte(ch: char, encoding: TableEncoding) -> Option<u8> {
    if ch.is_ascii() {
        return Some(ch as u8);
    }
    match encoding {
        TableEncoding::MacRoman => MAC_ROMAN
            .chars()
            .position(|mapped| mapped == ch)
            .map(|index| 0x80 + index as u8),
        TableEncoding::Windows1252 if ('\u{a0}'..='\u{ff}').contains(&ch) => Some(ch as u8),
        TableEncoding::Windows1252 if ch != '\0' => WINDOWS_1252
            .chars()
            .position(|mapped| mapped == ch)
            .map(|index| 0x80 + index as u8),
        _ => None,
    }
}

// Mappings start at byte 0x80. Windows-1252 leaves five byte positions undefined.
const MAC_ROMAN: &str = concat!(
    "ÄÅÇÉÑÖÜáàâäãåçéè",
    "êëíìîïñóòôöõúùûü",
    "†°¢£§•¶ß®©™´¨≠ÆØ",
    "∞±≤≥¥µ∂∑∏π∫ªºΩæø",
    "¿¡¬√ƒ≈∆«»… ÀÃÕŒœ",
    "–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ",
    "‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ",
    "\u{f8ff}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ",
);
const WINDOWS_1252: &str = "€\0‚ƒ„…†‡ˆ‰Š‹Œ\0Ž\0\0‘’“”•–—˜™š›œ\0žŸ";

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;
    use crate::metadata::{Choice, FieldKind};

    struct Destination(PathBuf);

    impl Destination {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("scribbler-outliner-{}", Uuid::new_v4())))
        }
    }

    impl Drop for Destination {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn utf8_export_quotes_delimiters_and_preserves_first_row_order() -> io::Result<()> {
        let mut project = Project::new("Test");
        let first = &mut project.items[0].children[0];
        first.title = "First, \"café\"".into();
        first.synopsis = Some("line 1\nline 2".into());
        let first = first.id;
        let second = Item::new("Second", crate::project::Kind::Text);
        let ids = [second.id, first, second.id];
        project.items[0].children.push(second);

        let destination = Destination::new();
        export(&project, &ids, ExportOptions::default(), &destination.0)?;

        assert_eq!(
            fs::read(&destination.0)?,
            concat!(
                "\u{feff}Title,Synopsis,Label,Status,Section Type\n",
                "Second,\"\",No Label,No Status,Section\n",
                "\"First, \"\"café\"\"\",\"line 1\nline 2\",No Label,No Status,Section"
            )
            .as_bytes(),
        );
        Ok(())
    }

    #[test]
    fn ocount_export_uses_saved_pane_columns_and_shared_compile_totals() -> io::Result<()> {
        use crate::project::Kind;

        let mut project = Project::new("Counts");
        let parent = &mut project.items[0].children[0];
        parent.title = "Parent".into();
        parent.text = "one two".into();
        let mut intermediate = Item::new("Intermediate", Kind::Text);
        intermediate.text = "three four five".into();
        intermediate.included = false;
        let mut leaf = Item::new("Leaf", Kind::Text);
        leaf.text = "six seven eight nine".into();
        let ids = [parent.id, intermediate.id, leaf.id];
        intermediate.children.push(leaf);
        parent.children.push(intermediate);

        project.group_views.outline_count_columns[1] = OutlineCountColumns {
            words: true,
            total_characters: true,
            ..Default::default()
        };
        let saved = Destination::new();
        project.write_new(&saved.0).unwrap();
        let mut project = Project::read(&saved.0).unwrap();
        assert_eq!(
            project.group_views.outline_count_columns[0],
            OutlineCountColumns::default(),
        );
        let destination = Destination::new();
        let options = ExportOptions::default();
        let read_csv =
            |project: &Project, secondary, compile_only| -> io::Result<Vec<Vec<String>>> {
                export_from_pane(
                    project,
                    &ids,
                    options,
                    &destination.0,
                    secondary,
                    Some(compile_only),
                )?;
                Ok(fs::read_to_string(&destination.0)?
                    .lines()
                    .map(|line| line.split(',').map(str::to_owned).collect())
                    .collect())
            };
        let primary = read_csv(&project, false, true)?;
        assert_eq!(primary[0].len(), 5);
        let secondary = read_csv(&project, true, true)?;
        assert_eq!(secondary[0][5..], ["Words", "Total Characters"]);
        assert_eq!(secondary[1][5..], ["2", "27"]);
        assert_eq!(secondary[2][5..], ["3", "20"]);
        assert_eq!(secondary[3][5..], ["4", "20"]);

        let unfiltered = read_csv(&project, true, false)?;
        assert_eq!(unfiltered[1][5..], ["2", "42"]);
        project.get_mut(ids[2]).unwrap().included = false;
        let excluded = read_csv(&project, true, true)?;
        assert_eq!(excluded[1][5..], ["2", "7"]);
        assert_eq!(excluded[2][5..], ["3", "0"]);
        assert_eq!(excluded[3][5..], ["4", "20"]);
        Ok(())
    }

    #[test]
    fn delimited_formats_quote_only_their_own_delimiter() -> io::Result<()> {
        let mut project = Project::new("Test");
        let item = &mut project.items[0].children[0];
        item.title = "A;B,C\tD".into();
        let ids = [item.id];
        let destination = Destination::new();
        for (format, delimiter) in [(TableFormat::Tsv, '\t'), (TableFormat::Semicolon, ';')] {
            export(
                &project,
                &ids,
                ExportOptions {
                    format,
                    ..ExportOptions::default()
                },
                &destination.0,
            )?;
            let table = fs::read_to_string(&destination.0)?;
            assert!(table.starts_with(&format!("\u{feff}Title{delimiter}Synopsis{delimiter}")));
            assert!(table.contains(&format!("\n\"A;B,C\tD\"{delimiter}\"\"")));
        }
        Ok(())
    }

    #[test]
    fn strict_legacy_encoding_preserves_existing_destination_on_failure() -> io::Result<()> {
        assert_eq!(encode("é—€", TableEncoding::MacRoman)?, [0x8e, 0xd1, 0xdb]);
        assert_eq!(
            encode("é—€", TableEncoding::Windows1252)?,
            [0xe9, 0x97, 0x80]
        );
        let mut project = Project::new("Test");
        let item = &mut project.items[0].children[0];
        item.title = "🦀".into();
        let ids = [item.id];
        let destination = Destination::new();
        fs::write(&destination.0, b"before")?;
        let error = export(
            &project,
            &ids,
            ExportOptions {
                encoding: TableEncoding::MacRoman,
                ..ExportOptions::default()
            },
            &destination.0,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&destination.0)?, b"before");
        let error = export(
            &project,
            &[Uuid::new_v4()],
            ExportOptions::default(),
            &destination.0,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read(&destination.0)?, b"before");
        Ok(())
    }

    #[test]
    fn visible_export_omits_hidden_dates_and_custom_data() -> io::Result<()> {
        let mut project = Project::new("Test");
        project.group_views.outline_columns.modified_date = true;
        let mut field = FieldDefinition::new("Location", FieldKind::List);
        let option = Choice::new("Harbor");
        let option_id = option.id;
        field.options.push(option);
        let item = &mut project.items[0].children[0];
        item.text = "hello world".into();
        item.created_at = Some(ItemTimestamp::Imported("2023-04-05 01:02:03".into()));
        item.modified_at = Some(ItemTimestamp::Imported("2024-01-02 14:05:07".into()));
        item.metadata.set(&field, Some(FieldValue::List(option_id)));
        let ids = [item.id];
        project.metadata.fields.push(field);

        let destination = Destination::new();
        export(&project, &ids, ExportOptions::default(), &destination.0)?;
        let table = fs::read_to_string(&destination.0)?;
        assert_eq!(
            table,
            concat!(
                "\u{feff}Title,Synopsis,Label,Status,Section Type,Modified Date\n",
                "Untitled,\"\",No Label,No Status,Section,\"2024-01-02, 2:05\u{202f}PM\""
            ),
        );

        export(
            &project,
            &ids,
            ExportOptions {
                visible_columns_only: false,
                ..ExportOptions::default()
            },
            &destination.0,
        )?;
        let table = fs::read_to_string(&destination.0)?;
        assert_eq!(
            table,
            concat!(
                "\u{feff}Title,Synopsis,Label,Status,Section Type,Created Date,Modified Date,",
                "Words,Characters,Include In Compile,Target,Target Type,Progress,",
                "Total Words,Total Characters,Keywords,Total Target,Total Progress,Location\n",
                "Untitled,\"\",No Label,No Status,Section,\"2023-04-05, 1:02\u{202f}AM\",",
                "\"2024-01-02, 2:05\u{202f}PM\",2,11,Yes,0,Words,0%,2,11,\"\",0 words,0%,Harbor"
            ),
        );
        Ok(())
    }
}
