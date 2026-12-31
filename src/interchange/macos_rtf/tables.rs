use std::{collections::BTreeMap, ops::Range as ByteRange};

use objc2::{
    class, msg_send,
    rc::{Retained, autoreleasepool},
};

use super::{
    AnyObject, CFAttributedStringGetAttribute, NSParagraphStyleAttributeName, Range, RtfToken,
    RtfTokens, decode,
};
use crate::rich_text::{FormatSpan, RichText, Table, TableMerge, paragraph_breaks};

type Position = (usize, usize);
type Grid = BTreeMap<Position, TableMerge>;

/// AppKit resolves rich paragraphs and merges, but can silently repair malformed
/// table geometry. Require agreement with the encoded grid before exposing it.
pub(super) fn restore(bytes: &[u8], text: &mut String, rich: &mut RichText) {
    if !bytes.windows(6).any(|part| part == br"\trowd") {
        return;
    }
    autoreleasepool(|_| restore_tables(bytes, text, rich));
}

fn restore_tables(bytes: &[u8], text: &mut String, rich: &mut RichText) {
    let Some(encoded) = encoded_tables(bytes) else {
        return;
    };
    if encoded.is_empty() {
        return;
    }
    let Ok((document, decoded)) = decode(bytes) else {
        return;
    };
    // Picture restoration substitutes a single character of equal byte length.
    if decoded.len() != text.len() {
        return;
    }
    let Some(marked) = locate_encoded_tables(bytes, &decoded, encoded) else {
        return;
    };
    let mut marked = marked.into_iter().peekable();
    let mut tables = Vec::new();
    for table in native_tables(&document, &decoded) {
        while marked
            .next_if(|(offset, _)| *offset < table.range.start)
            .is_some()
        {}
        let Some((_, encoded)) = marked.next_if(|(offset, _)| table.range.contains(offset)) else {
            continue;
        };
        // A repair can also coalesce independent tables into one native block.
        let ambiguous = marked
            .next_if(|(offset, _)| table.range.contains(offset))
            .is_some();
        if ambiguous
            || !table.matches(&encoded)
            || !rich.is_table_boundary(text, table.range.start)
            || !rich.is_table_boundary(text, table.range.end)
        {
            continue;
        }
        let Some(mut payload) = table.payload(text, rich, encoded.rows, encoded.columns) else {
            continue;
        };
        payload.set_column_widths_twips(encoded.column_widths_twips);
        tables.push((table.range, payload));
    }

    // Table paragraphs must not supply a style for the following body paragraph.
    let mut table_ranges = tables.iter().peekable();
    let styles = rich
        .paragraph_styles()
        .iter()
        .filter(|style| {
            while table_ranges
                .next_if(|(range, _)| range.end <= style.start)
                .is_some()
            {}
            table_ranges
                .peek()
                .is_none_or(|(range, _)| !range.contains(&style.start))
        })
        .cloned()
        .collect();
    rich.set_paragraph_styles(styles);

    for (range, _) in tables.iter().rev() {
        rich.reconcile_edit(text, range.clone(), "");
        text.replace_range(range.clone(), "");
    }
    let mut removed = 0;
    for (range, table) in tables {
        rich.insert_imported_table(text, range.start - removed, table);
        removed += range.len();
    }
}

struct EncodedTable {
    marker: usize,
    rows: usize,
    columns: usize,
    grid: Grid,
    column_widths_twips: Vec<u32>,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum MergeFlag {
    #[default]
    None,
    Start,
    Continue,
}

#[derive(Default)]
struct Slot {
    horizontal: MergeFlag,
    vertical: MergeFlag,
    width_twips: u32,
}

#[derive(Default)]
struct Row {
    slots: Vec<Slot>,
    previous_boundary: Option<i64>,
    left: i64,
    next_slot: Slot,
    ends: usize,
    last: bool,
    invalid: bool,
}

#[derive(Default)]
struct EncodedRows {
    rows: Vec<Row>,
    marker: Option<usize>,
}

impl EncodedRows {
    fn finish(mut self) -> Option<EncodedTable> {
        let marker = self.marker?;
        let rows = self.rows.len();
        let columns = self.rows.first()?.slots.len();
        if rows.checked_mul(columns)? > 100_000
            || columns == 0
            || self
                .rows
                .iter()
                .any(|row| row.invalid || row.ends != columns || row.slots.len() != columns)
        {
            return None;
        }
        let mut grid: Grid = BTreeMap::new();
        let mut previous = vec![None; columns];
        let mut column_widths_twips = vec![0; columns];
        for (row, data) in self.rows.drain(..).enumerate() {
            let mut next = vec![None; columns];
            let mut column = 0;
            while let Some(slot) = data.slots.get(column) {
                let mut end = column + 1;
                match slot.horizontal {
                    MergeFlag::Continue => return None,
                    MergeFlag::Start => {
                        while let Some(covered) = data
                            .slots
                            .get(end)
                            .filter(|slot| slot.horizontal == MergeFlag::Continue)
                        {
                            if covered.vertical != slot.vertical {
                                return None;
                            }
                            end += 1;
                        }
                    }
                    MergeFlag::None => {}
                }
                let width = end - column;
                if width == 1
                    && slot.vertical != MergeFlag::Continue
                    && column_widths_twips[column] == 0
                {
                    column_widths_twips[column] = slot.width_twips;
                }
                let origin = if slot.vertical == MergeFlag::Continue {
                    let origin = previous[column]?;
                    let span = grid.get_mut(&origin)?;
                    if span.column != column || span.width != width {
                        return None;
                    }
                    span.height += 1;
                    origin
                } else {
                    let origin = (row, column);
                    grid.insert(
                        origin,
                        TableMerge {
                            row,
                            column,
                            width,
                            height: 1,
                        },
                    );
                    origin
                };
                if slot.vertical != MergeFlag::None {
                    next[column] = Some(origin);
                }
                column = end;
            }
            previous = next;
        }
        Some(EncodedTable {
            marker,
            rows,
            columns,
            grid,
            column_widths_twips,
        })
    }
}

fn encoded_tables(bytes: &[u8]) -> Option<Vec<EncodedTable>> {
    let mut tokens = RtfTokens::new(bytes)?;
    let mut tables = Vec::new();
    let mut pending = EncodedRows::default();
    let mut row: Option<Row> = None;
    let mut destinations = Vec::new();
    while let Some(token) = tokens.next_token().ok()? {
        let (name, start, end) = match token {
            RtfToken::GroupStart(at) => {
                let content = bytes[at + 1..].trim_ascii_start();
                let ignored = destinations.last() == Some(&true)
                    || [
                        br"\*" as &[u8],
                        br"\pict",
                        br"\fonttbl",
                        br"\colortbl",
                        br"\stylesheet",
                    ]
                    .iter()
                    .any(|prefix| content.starts_with(prefix));
                // Nested-table controls can occur in an ignorable destination.
                if content.starts_with(br"\*\nesttableprops")
                    && let Some(row) = &mut row
                {
                    row.invalid = true;
                }
                destinations.push(ignored);
                continue;
            }
            RtfToken::GroupEnd(_) => {
                destinations.pop();
                continue;
            }
            RtfToken::Word { name, start, end } if destinations.last() != Some(&true) => {
                (name, start, end)
            }
            RtfToken::Word { .. } => continue,
        };
        let argument = || bytes[start + name.len()..end].trim_ascii();
        if name == b"trowd" {
            // An unfinished row cannot silently become the start of a new table.
            if row.is_some() {
                pending = EncodedRows::default();
            }
            row = Some(Row::default());
            continue;
        }
        let Some(active) = &mut row else {
            // A paragraph break outside an active row separates neighboring tables.
            if name == b"par" {
                tables.extend(std::mem::take(&mut pending).finish());
            }
            continue;
        };
        match name {
            b"trleft" => {
                active.left = std::str::from_utf8(argument())
                    .ok()
                    .and_then(|number| number.parse().ok())
                    .unwrap_or(0);
            }
            b"cellx" => {
                let boundary = std::str::from_utf8(argument())
                    .ok()
                    .and_then(|number| number.parse::<i64>().ok());
                if boundary.is_none()
                    || active
                        .previous_boundary
                        .is_some_and(|last| boundary <= Some(last))
                {
                    active.invalid = true;
                }
                active.next_slot.width_twips = boundary
                    .and_then(|boundary| {
                        boundary.checked_sub(active.previous_boundary.unwrap_or(active.left))
                    })
                    .and_then(|width| u32::try_from(width).ok())
                    .unwrap_or(0);
                active.previous_boundary = boundary;
                active.slots.push(std::mem::take(&mut active.next_slot));
            }
            b"clmgf" => set_merge_flag(
                &mut active.next_slot.horizontal,
                MergeFlag::Start,
                &mut active.invalid,
            ),
            b"clmrg" => set_merge_flag(
                &mut active.next_slot.horizontal,
                MergeFlag::Continue,
                &mut active.invalid,
            ),
            b"clvmgf" => set_merge_flag(
                &mut active.next_slot.vertical,
                MergeFlag::Start,
                &mut active.invalid,
            ),
            b"clvmrg" => set_merge_flag(
                &mut active.next_slot.vertical,
                MergeFlag::Continue,
                &mut active.invalid,
            ),
            b"itap" if !matches!(argument(), b"0" | b"1") => active.invalid = true,
            b"nestcell" | b"nestrow" => active.invalid = true,
            b"lastrow" => active.last = true,
            b"cell" => {
                active.ends += 1;
                pending.marker.get_or_insert(start - 1);
            }
            b"row" => {
                let completed = row.take()?;
                let last = completed.last;
                pending.rows.push(completed);
                if last {
                    tables.extend(std::mem::take(&mut pending).finish());
                }
            }
            _ => {}
        }
    }
    if row.is_none() {
        tables.extend(pending.finish());
    }
    Some(tables)
}

fn set_merge_flag(flag: &mut MergeFlag, value: MergeFlag, invalid: &mut bool) {
    if *flag != MergeFlag::None && *flag != value {
        *invalid = true;
    }
    *flag = value;
}

// Mark one first-cell boundary per encoded grid. Compare the whole decoded
// manuscript after removing probe markers, so invisible destinations and
// AppKit repairs cannot shift the positions assigned to later tables.
fn locate_encoded_tables(
    bytes: &[u8],
    decoded: &str,
    tables: Vec<EncodedTable>,
) -> Option<Vec<(usize, EncodedTable)>> {
    let marker = uuid::Uuid::new_v4().simple().to_string();
    let mut probe = Vec::with_capacity(bytes.len());
    let mut previous = 0;
    for (index, table) in tables.iter().enumerate() {
        probe.extend_from_slice(&bytes[previous..table.marker]);
        probe.extend_from_slice(format!("{{[{marker}:{index}]}}").as_bytes());
        previous = table.marker;
    }
    probe.extend_from_slice(&bytes[previous..]);
    let (_, probe) = decode(&probe).ok()?;
    let prefix = format!("[{marker}:");
    let mut fragments = probe.split(&prefix);
    let mut reconstructed = fragments.next()?.to_owned();
    let mut tables: Vec<_> = tables.into_iter().map(Some).collect();
    let mut located = Vec::new();
    for fragment in fragments {
        let (index, after) = fragment.split_once(']')?;
        let table = tables.get_mut(index.parse::<usize>().ok()?)?.take()?;
        located.push((reconstructed.len(), table));
        reconstructed.push_str(after);
    }
    (reconstructed == decoded).then_some(located)
}

struct NativeCell {
    span: TableMerge,
    range: ByteRange<usize>,
}

struct NativeTable {
    source: Retained<AnyObject>,
    columns: usize,
    range: ByteRange<usize>,
    cells: BTreeMap<Position, NativeCell>,
    invalid: bool,
}

impl NativeTable {
    fn matches(&self, table: &EncodedTable) -> bool {
        !self.invalid
            && self.columns == table.columns
            && self.cells.len() == table.grid.len()
            && self
                .cells
                .iter()
                .all(|(position, cell)| table.grid.get(position) == Some(&cell.span))
    }

    fn payload(&self, text: &str, rich: &RichText, rows: usize, columns: usize) -> Option<Table> {
        let mut cells = Vec::with_capacity(self.cells.len());
        for cell in self.cells.values() {
            let mut end = cell.range.end;
            let content = text.get(cell.range.clone())?;
            // AppKit represents the cell terminator as a newline after its last paragraph.
            if content.ends_with('\n') {
                end -= 1;
            }
            let range = cell.range.start..end;
            let mut formatting = cell_formatting(text, rich, range.clone());
            let mut content = text[range].to_owned();
            super::paragraph_keeps::remove_indicators(&mut content, &mut formatting);
            super::inline_notes::restore(&mut content, &mut formatting);
            cells.push((cell.span, content, formatting));
        }
        Table::from_imported_cells(rows, columns, cells)
    }
}

// Clip common formatting directly. A cell selection should not clone all
// formatting in the manuscript for every cell of a large plain grid.
fn cell_formatting(text: &str, rich: &RichText, range: ByteRange<usize>) -> RichText {
    let intersects = |other: &ByteRange<usize>| other.start < range.end && other.end > range.start;
    if rich.links().iter().any(|link| intersects(&link.range))
        || rich
            .annotations()
            .iter()
            .any(|note| intersects(&note.range))
        || rich
            .images()
            .iter()
            .any(|image| range.contains(&image.anchor))
        || rich
            .list_prefixes()
            .iter()
            .any(|entry| range.contains(&entry.range.start))
        || rich
            .soft_breaks()
            .iter()
            .any(|offset| range.contains(offset))
    {
        return rich.clipboard_selection(text, range).unwrap_or_default();
    }

    let selected = &text[range.clone()];
    let mut cell = RichText::from_spans(selected, clip_spans(rich.spans(), &range));
    cell.set_fonts(selected, clip_spans(rich.fonts(), &range));
    let styles = rich.paragraph_styles();
    let first = styles.partition_point(|style| style.start < range.start);
    cell.set_paragraph_styles(
        styles[first..]
            .iter()
            .take_while(|style| style.start <= range.end)
            .map(|style| {
                let mut style = style.clone();
                style.start -= range.start;
                style
            })
            .collect(),
    );
    cell
}

fn clip_spans<T: Clone>(spans: &[FormatSpan<T>], range: &ByteRange<usize>) -> Vec<FormatSpan<T>> {
    let first = spans.partition_point(|span| span.range.end <= range.start);
    spans[first..]
        .iter()
        .take_while(|span| span.range.start < range.end)
        .map(|span| FormatSpan {
            range: span.range.start.max(range.start) - range.start
                ..span.range.end.min(range.end) - range.start,
            format: span.format.clone(),
        })
        .collect()
}

fn native_tables(document: &AnyObject, decoded: &str) -> Vec<NativeTable> {
    let paragraphs = paragraph_breaks(decoded).map(|line| line.end);
    let mut tables = Vec::new();
    let mut active: Option<NativeTable> = None;
    let mut start = 0;
    let mut utf16 = 0;
    for end in paragraphs.chain(std::iter::once(decoded.len())) {
        if start == end {
            break;
        }
        let block = native_block(document, utf16);
        utf16 += decoded[start..end].encode_utf16().count() as isize;
        let range = start..end;
        start = end;
        let Some((source, columns, span)) = block else {
            tables.extend(active.take());
            continue;
        };
        let position = (span.row, span.column);
        if active.as_ref().is_some_and(|table| {
            !std::ptr::eq(&*table.source, &*source)
                || table
                    .cells
                    .last_key_value()
                    .is_some_and(|(last, _)| position < *last)
        }) {
            tables.extend(active.take());
        }
        let table = active.get_or_insert_with(|| NativeTable {
            source,
            columns,
            range: range.clone(),
            cells: BTreeMap::new(),
            invalid: false,
        });
        table.range.end = end;
        if let Some(cell) = table.cells.get_mut(&position) {
            if cell.range.end == range.start && cell.span == span {
                cell.range.end = range.end;
            } else {
                table.invalid = true;
            }
        } else {
            table.cells.insert(position, NativeCell { span, range });
        }
    }
    tables.extend(active);
    tables
}

fn native_block(
    document: &AnyObject,
    utf16: isize,
) -> Option<(Retained<AnyObject>, usize, TableMerge)> {
    unsafe {
        let mut effective = Range {
            location: 0,
            length: 0,
        };
        let style = CFAttributedStringGetAttribute(
            document,
            utf16,
            NSParagraphStyleAttributeName,
            &mut effective,
        )
        .as_ref()?;
        let blocks: Retained<AnyObject> = msg_send![style, textBlocks];
        let count: usize = msg_send![&*blocks, count];
        if count != 1 {
            return None;
        }
        let block: Retained<AnyObject> = msg_send![&*blocks, objectAtIndex: 0_usize];
        let table_block: bool = msg_send![&*block, isKindOfClass: class!(NSTextTableBlock)];
        if !table_block {
            return None;
        }
        let table: Retained<AnyObject> = msg_send![&*block, table];
        let columns: usize = msg_send![&*table, numberOfColumns];
        let row: isize = msg_send![&*block, startingRow];
        let column: isize = msg_send![&*block, startingColumn];
        let width: isize = msg_send![&*block, columnSpan];
        let height: isize = msg_send![&*block, rowSpan];
        Some((
            table,
            columns,
            TableMerge {
                row: row.try_into().ok()?,
                column: column.try_into().ok()?,
                width: width.try_into().ok()?,
                height: height.try_into().ok()?,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich_text::{ParagraphAlignment, TextColor};

    fn import(bytes: &[u8]) -> (String, Option<RichText>) {
        let mut notes = super::super::LinkedNotes::read(None, Some(bytes));
        let mut omitted_pdf = false;
        let result =
            super::super::read_import_body(bytes, &|_| None, &mut notes, &mut omitted_pdf).unwrap();
        assert!(!omitted_pdf);
        result
    }

    #[test]
    fn restores_editable_grids_styles_and_adjacent_tables() {
        let (text, rich) = import(include_bytes!("tables/fixture.rtf"));
        let mut rich = rich.unwrap();
        assert_eq!(text, "Prelude 🙂\nBody\nEpilogue");
        assert_eq!(rich.tables().len(), 3);
        let rectangle = &rich.tables()[0];
        assert_eq!(rectangle.anchor(), text.find("Body"));
        assert_eq!((rectangle.row_count(), rectangle.column_count()), (2, 3));
        assert_eq!(
            rectangle.cell_span(1, 1),
            Some(TableMerge {
                row: 0,
                column: 0,
                width: 2,
                height: 2,
            })
        );
        assert_eq!(rectangle.rows()[0], ["First\nSecond", "", "R1C3"]);
        assert_eq!(rectangle.rows()[1], ["", "", "R2C3"]);
        let style = rectangle.cell_formatting(0, 0).unwrap();
        let format = style.format_at(6);
        assert!(format.bold);
        let color = format.foreground.unwrap();
        // A legacy RTF color table is decoded in Generic RGB by AppKit.
        let expected = TextColor::rgb(227, 68, 79);
        assert!(color.red.abs_diff(expected.red) <= 1);
        assert!(color.green.abs_diff(expected.green) <= 1);
        assert!(color.blue.abs_diff(expected.blue) <= 1);
        assert_eq!(
            style
                .fonts()
                .iter()
                .find(|font| font.range.contains(&6))
                .unwrap()
                .format
                .half_points,
            32
        );
        assert_eq!(
            style.paragraph_style_at(6).unwrap().alignment,
            ParagraphAlignment::Right
        );
        assert_eq!(
            rich.paragraph_style_at(0).unwrap().alignment,
            ParagraphAlignment::Center
        );
        assert_eq!(
            rich.paragraph_style_at(text.find("Epilogue").unwrap())
                .unwrap()
                .alignment,
            ParagraphAlignment::Right
        );

        let empty = &rich.tables()[1];
        let wide = &rich.tables()[2];
        assert_eq!(empty.anchor(), text.find("Epilogue"));
        assert_eq!(wide.anchor(), empty.anchor());
        assert_eq!(empty.rows(), &[vec!["", "", ""]]);
        assert_eq!(wide.rows(), &[vec!["Wide", ""], vec!["Left", "Right"]]);
        assert_eq!(wide.cell_span(0, 1).unwrap().height, 1);
        let empty_id = empty.id;
        assert!(rich.table_mut(empty_id).unwrap().set_cell(0, 1, "editable"));
    }

    #[test]
    fn leaves_repaired_geometry_as_text_and_retains_independent_valid_table() {
        for (header, cells, flattened) in [
            (
                br"\cellx1000" as &[u8],
                br"\pard\intbl One\cell\pard\intbl Two\cell" as &[u8],
                "One\nTwo\n",
            ),
            (br"\cellx1000\cellx2000", br"\pard\intbl One\cell", "One\n"),
            (
                br"\clvmrg\cellx1000\cellx2000",
                br"\pard\intbl One\cell\pard\intbl Two\cell",
                "One\nTwo\n",
            ),
        ] {
            let document = [
                br"{\rtf1\ansi\pard Before\par\trowd" as &[u8],
                header,
                cells,
                br"\lastrow\row\pard Middle\par\trowd\cellx1000\pard\intbl Valid\cell\lastrow\row\pard After}",
            ].concat();
            let (text, rich) = import(&document);
            assert_eq!(text, format!("Before\n{flattened}Middle\nAfter"));
            let rich = rich.unwrap();
            assert_eq!(rich.tables().len(), 1);
            assert_eq!(rich.tables()[0].anchor(), text.find("After"));
            assert_eq!(rich.tables()[0].rows(), &[vec!["Valid"]]);
        }
    }

    #[test]
    fn recovers_a_complete_table_following_an_unterminated_row() {
        let (text, rich) = import(
            br"{\rtf1\ansi\pard Before\par
\trowd\cellx1000\cellx2000\pard\intbl One\cell\pard\intbl Two\par
\pard Middle\par
\trowd\cellx1000\pard\intbl Valid\cell\lastrow\row\pard After}",
        );
        assert_eq!(text, "Before\nOne\nTwo\nMiddle\nAfter");
        let rich = rich.unwrap();
        assert_eq!(rich.tables().len(), 1);
        assert_eq!(rich.tables()[0].rows(), &[vec!["Valid"]]);
    }

    #[test]
    fn package_manifest_and_whole_project_copy_preserve_editable_tables() {
        use crate::{interchange::import_scrivener_with_warnings, project::Project};
        use std::fs;
        use uuid::Uuid;

        let directory =
            std::env::temp_dir().join(format!("scribbler-import-tables-{}", Uuid::new_v4()));
        let package = directory.join("Tables.scriv");
        let manifest = package.join("Tables.scrivx");
        let [draft, research, trash, manuscript] = std::array::from_fn(|_| Uuid::new_v4());
        let source_folder = package.join("Files/Data").join(manuscript.to_string());
        let source_file = source_folder.join("content.rtf");
        let source_bytes = include_bytes!("tables/fixture.rtf");
        fs::create_dir_all(&source_folder).unwrap();
        let manifest_xml = format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{draft}" Type="DraftFolder"><Children>
<BinderItem UUID="{manuscript}" Type="Text"><Title>Table manuscript</Title></BinderItem>
</Children></BinderItem>
<BinderItem UUID="{research}" Type="ResearchFolder"/>
<BinderItem UUID="{trash}" Type="TrashFolder"/>
</Binder></ScrivenerProject>"#
        );
        fs::write(&manifest, &manifest_xml).unwrap();
        fs::write(&source_file, source_bytes).unwrap();

        for input in [&package, &manifest] {
            let opened = import_scrivener_with_warnings(input).unwrap();
            assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
            let original = opened.project.get(manuscript).unwrap();
            let tables = original.rich_text.as_ref().unwrap().tables();
            assert_eq!(tables.len(), 3);
            assert_eq!(tables[0].cell_span(1, 1).unwrap().height, 2);
            assert_eq!(tables[0].anchor(), original.text.find("Body"));

            let mut destination = Project::new("Existing project");
            let existing = destination.items.clone();
            let folder = destination.import_project(&opened.project).unwrap();
            assert_eq!(&destination.items[..existing.len()], &existing);
            let copied = destination
                .get(folder)
                .unwrap()
                .children
                .iter()
                .flat_map(|item| &item.children)
                .find(|item| item.title == "Table manuscript")
                .unwrap();
            let copied_id = copied.id;
            assert_ne!(copied_id, manuscript);
            assert_eq!(copied.rich_text, original.rich_text);

            let rich = destination
                .get_mut(copied_id)
                .unwrap()
                .rich_text
                .as_mut()
                .unwrap();
            let rectangle = rich.tables()[0].id;
            assert!(
                rich.table_mut(rectangle)
                    .unwrap()
                    .split_cells(&[(1, 1)])
                    .is_some()
            );
            let empty = rich.tables()[1].id;
            assert!(rich.table_mut(empty).unwrap().set_cell(0, 2, "Added"));
            let output = directory.join(format!("{}.scbr", Uuid::new_v4()));
            destination.write_new(&output).unwrap();
            let reopened = Project::read(&output).unwrap();
            assert_eq!(reopened.items, destination.items);
            let saved = reopened
                .get(copied_id)
                .unwrap()
                .rich_text
                .as_ref()
                .unwrap()
                .tables();
            assert_eq!(saved[0].cell_span(1, 1).unwrap().height, 1);
            assert_eq!(saved[1].rows()[0][2], "Added");
            assert_eq!(saved[2], tables[2]);
            assert_eq!(tables[0].cell_span(1, 1).unwrap().height, 2);
            assert_eq!(fs::read(&source_file).unwrap(), source_bytes);
            assert_eq!(fs::read_to_string(&manifest).unwrap(), manifest_xml);
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn validates_vertical_continuation_and_encoded_bounds() {
        let good = br"{\rtf1\ansi\trowd\clvmgf\cellx10\cellx20\intbl A\cell B\cell\row\trowd\clvmrg\cellx10\cellx20\intbl\cell D\cell\lastrow\row}";
        let tables = encoded_tables(good).unwrap();
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].grid[&(0, 0)].height, 2);
        assert_eq!(tables[0].grid.len(), 3);
        let (text, rich) = import(good);
        assert!(text.is_empty());
        let rich = rich.unwrap();
        assert_eq!(rich.tables()[0].cell_span(1, 0).unwrap().height, 2);
        assert_eq!(rich.tables()[0].rows(), &[vec!["A", "B"], vec!["", "D"]]);
        let invalid = br"{\rtf1\trowd\cellx20\cellx20\intbl A\cell B\cell\lastrow\row}";
        assert!(encoded_tables(invalid).unwrap().is_empty());
    }
}
