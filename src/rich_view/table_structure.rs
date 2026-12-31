use eframe::egui::{self, Id, Key, Modifiers, Ui};
use scribbler::rich_text::{NamedStyle, RichText, Table, TableMerge, TextLink};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) struct Cell {
    pub table: Uuid,
    pub row: usize,
    pub column: usize,
}

impl Cell {
    pub(crate) fn widget(self, editor: Id) -> Id {
        editor.with((self.table, self.row, self.column))
    }

    fn exists(self, table: &Table) -> bool {
        self.table == table.id
            && self.row < table.row_count()
            && self.column < table.column_count()
            && table.horizontal_merge_width(self.row, self.column) > 0
    }

    fn focus(mut self, ui: &Ui, editor: Id, table: &Table) {
        self.row = self.row.min(table.row_count() - 1);
        self.column = self.column.min(table.column_count() - 1);
        if let Some(span) = table.cell_span(self.row, self.column) {
            (self.row, self.column) = (span.row, span.column);
        }
        let widget = self.widget(editor);
        let mut state = egui::TextEdit::load_state(ui.ctx(), widget).unwrap_or_default();
        state.clear_undoer();
        state.cursor.set_char_range(None);
        state.store(ui.ctx(), widget);
        ui.memory_mut(|memory| memory.request_focus(widget));
        remember(ui, editor, self);
        select(ui, editor, Selection::single(self));
    }
}

#[derive(Clone, Copy, Debug)]
enum Command {
    AddRowAbove,
    AddRowBelow,
    AddColumnBefore,
    AddColumnAfter,
    DeleteRow,
    DeleteColumn,
    MoveRowUp,
    MoveRowDown,
    MoveColumnLeft,
    MoveColumnRight,
    MergeCells,
    SplitCells,
}

impl Command {
    const MENU: [(Self, &'static str); 10] = [
        (Self::AddRowAbove, "Add Row Above"),
        (Self::AddRowBelow, "Add Row Below"),
        (Self::DeleteRow, "Delete Row"),
        (Self::MoveRowUp, "Move Row Up"),
        (Self::MoveRowDown, "Move Row Down"),
        (Self::AddColumnBefore, "Add Column Before"),
        (Self::AddColumnAfter, "Add Column After"),
        (Self::DeleteColumn, "Delete Column"),
        (Self::MoveColumnLeft, "Move Column Left"),
        (Self::MoveColumnRight, "Move Column Right"),
    ];

    fn available(self, cell: Cell, table: &Table) -> bool {
        if !cell.exists(table) {
            return false;
        }
        let Cell { row, column, .. } = cell;
        match self {
            Self::AddRowAbove => table.can_insert_row(row),
            Self::AddRowBelow => table.can_insert_row(row + 1),
            Self::AddColumnBefore => table.can_insert_column(column),
            Self::AddColumnAfter => table.can_insert_column(column + 1),
            Self::DeleteRow => table.row_count() > 1,
            Self::DeleteColumn => table.column_count() > 1,
            Self::MoveRowUp => row
                .checked_sub(1)
                .is_some_and(|to| table.can_move_row(row, to)),
            Self::MoveRowDown => table.can_move_row(row, row + 1),
            Self::MoveColumnLeft => column
                .checked_sub(1)
                .is_some_and(|to| table.can_move_column(column, to)),
            Self::MoveColumnRight => table.can_move_column(column, column + 1),
            Self::MergeCells | Self::SplitCells => false,
        }
    }

    fn apply(self, mut cell: Cell, table: &mut Table) -> Option<Cell> {
        if !table.is_valid() || !self.available(cell, table) {
            return None;
        }
        let Cell { row, column, .. } = cell;
        let changed = match self {
            Self::AddRowAbove => {
                cell.row += 1;
                table.insert_row(row)
            }
            Self::AddRowBelow => table.insert_row(row + 1),
            Self::AddColumnBefore => {
                cell.column += 1;
                table.insert_column(column)
            }
            Self::AddColumnAfter => table.insert_column(column + 1),
            Self::DeleteRow => table.remove_row(row),
            Self::DeleteColumn => table.remove_column(column),
            Self::MoveRowUp => {
                cell.row -= 1;
                table.move_row(row, cell.row)
            }
            Self::MoveRowDown => {
                cell.row += 1;
                table.move_row(row, cell.row)
            }
            Self::MoveColumnLeft => {
                cell.column -= 1;
                table.move_column(column, cell.column)
            }
            Self::MoveColumnRight => {
                cell.column += 1;
                table.move_column(column, cell.column)
            }
            Self::MergeCells | Self::SplitCells => false,
        };
        changed.then_some(cell)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Edit {
    cell: Cell,
    command: Command,
}

impl Edit {
    pub(super) fn apply(self, ui: &Ui, editor: Id, rich: &mut RichText) -> bool {
        if !ui.is_enabled() {
            return false;
        }
        let Some(table) = rich.table_mut(self.cell.table) else {
            return false;
        };
        let cell = match self.command {
            Command::MergeCells | Command::SplitCells => {
                let Some(selection) = selection(ui, editor, table) else {
                    return false;
                };
                let origin = match self.command {
                    Command::MergeCells => table.merge_cells(&selection.positions),
                    _ => table.split_cells(&selection.positions),
                };
                let Some((row, column)) = origin else {
                    return false;
                };
                Cell {
                    row,
                    column,
                    ..self.cell
                }
            }
            _ => {
                let Some(cell) = self.command.apply(self.cell, table) else {
                    return false;
                };
                cell
            }
        };
        cell.focus(ui, editor, table);
        true
    }
}

pub(crate) fn remembered(ctx: &egui::Context, editor: Id) -> Option<Cell> {
    ctx.data(|data| data.get_temp(editor.with("active table cell")))
}

pub(crate) fn find_cell(ui: &Ui, editor: Id, cell: Cell) {
    remember(ui, editor, cell);
    select(ui, editor, Selection::single(cell));
    ui.data_mut(|data| data.insert_temp(editor.with("reveal found cell"), cell));
}

pub(super) fn reveal_match(ui: &Ui, editor: Id, table: Uuid) -> bool {
    ui.data(|data| data.get_temp::<Cell>(editor.with("reveal found cell")))
        .is_some_and(|cell| cell.table == table)
}

pub(super) fn scroll_to_found_cell(ui: &Ui, editor: Id) {
    // The table's horizontal scroller consumes the cell's scroll request.
    // Send its row position to the outer document scroller afterwards.
    if let Some(rect) = ui.data_mut(|data| {
        data.remove_temp::<Option<egui::Rect>>(editor.with("found cell reveal rect"))
            .flatten()
    }) {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
}

fn remember(ui: &Ui, editor: Id, cell: Cell) {
    ui.data_mut(|data| data.insert_temp(editor.with("active table cell"), cell));
}

#[derive(Clone)]
struct Selection {
    anchor: Cell,
    positions: Vec<(usize, usize)>,
}

impl Selection {
    fn single(cell: Cell) -> Self {
        Self {
            anchor: cell,
            positions: vec![(cell.row, cell.column)],
        }
    }

    fn rectangle(anchor: Cell, end: Cell) -> Self {
        let positions = (anchor.row.min(end.row)..=anchor.row.max(end.row))
            .flat_map(|row| {
                (anchor.column.min(end.column)..=anchor.column.max(end.column))
                    .map(move |column| (row, column))
            })
            .collect();
        Self { anchor, positions }
    }

    fn contains(&self, cell: Cell) -> bool {
        self.anchor.table == cell.table && self.positions.contains(&(cell.row, cell.column))
    }
}

fn select(ui: &Ui, editor: Id, selection: Selection) {
    ui.data_mut(|data| data.insert_temp(editor.with("table cell selection"), selection));
}

fn selection(ui: &Ui, editor: Id, table: &Table) -> Option<Selection> {
    if !ui.is_enabled() || ui.memory(|memory| memory.has_focus(editor)) {
        return None;
    }
    ui.data(|data| data.get_temp::<Selection>(editor.with("table cell selection")))
        .filter(|selection| selection.anchor.table == table.id)
}

pub(super) fn observe_body(ui: &Ui, editor: Id) {
    if ui.memory(|memory| memory.has_focus(editor)) {
        ui.data_mut(|data| {
            data.remove::<Cell>(editor.with("active table cell"));
            data.remove::<Selection>(editor.with("table cell selection"));
            data.remove::<Cell>(editor.with("reveal found cell"));
        });
    }
}

pub(crate) fn single_cell_selected(ui: &Ui, editor: Id, cell: Cell) -> bool {
    ui.data(|data| data.get_temp::<Selection>(editor.with("table cell selection")))
        .is_some_and(|selection| {
            selection.anchor.table == cell.table && selection.positions == [(cell.row, cell.column)]
        })
}

pub(crate) fn has_focus(ui: &Ui, editor: Id) -> bool {
    remembered(ui.ctx(), editor)
        .is_some_and(|cell| ui.memory(|memory| memory.has_focus(cell.widget(editor))))
}

pub(super) fn restore_focus(ui: &Ui, editor: Id, rich: Option<&RichText>) {
    if has_focus(ui, editor)
        && let Some(cell) = remembered(ui.ctx(), editor)
    {
        if let Some(table) = rich.and_then(|rich| rich.tables().iter().find(|t| t.id == cell.table))
            && table.is_valid()
        {
            cell.focus(ui, editor, table);
            return;
        }
        ui.memory_mut(|memory| memory.request_focus(editor));
        observe_body(ui, editor);
    }
}

fn merge_controls(ui: &mut Ui, editor: Id, table: &Table, cell: Cell) -> Option<Edit> {
    let current = selection(ui, editor, table);
    let mut edit = None;
    for (command, label) in [
        (Command::MergeCells, "Merge Cells"),
        (Command::SplitCells, "Split Cells"),
    ] {
        let available = current.as_ref().is_some_and(|selection| match command {
            Command::MergeCells => table.merge_footprint(&selection.positions).is_some(),
            _ => table.split_target(&selection.positions).is_some(),
        });
        if ui
            .add_enabled(available, egui::Button::new(label))
            .clicked()
        {
            edit = Some(Edit { cell, command });
            ui.close();
        }
    }
    edit
}

fn structure_controls(ui: &mut Ui, table: &Table, cell: Cell) -> Option<Edit> {
    let mut edit = None;
    for (command, label) in Command::MENU {
        if command.available(cell, table) && ui.button(label).clicked() {
            edit = Some(Edit { cell, command });
            ui.close();
        }
    }
    edit
}

fn menu(ui: &mut Ui, editor: Id, table: &Table, cell: Cell) -> Option<Edit> {
    let structural = structure_controls(ui, table, cell);
    ui.menu_button("Table…", |ui| merge_controls(ui, editor, table, cell))
        .inner
        .flatten()
        .or(structural)
}

pub(super) fn editor_menu(ui: &mut Ui, editor: Id, rich: &RichText) -> Option<Edit> {
    let focused = ui.memory(|memory| memory.focused());
    let target = remembered(ui.ctx(), editor)
        .filter(|cell| focused.is_none_or(|focus| focus == cell.widget(editor)))
        .and_then(|cell| {
            let table = rich.tables().iter().find(|table| cell.exists(table))?;
            table.is_valid().then_some((table, cell))
        });
    let response = ui.add_enabled(target.is_some(), egui::Button::new("Table"));
    let toggle = if cfg!(target_os = "macos") {
        "Command-click"
    } else {
        "Ctrl-click"
    };
    let response = response.on_hover_text(format!(
        "Drag or Shift-click to select a rectangle. {toggle} to select individual cells."
    ));
    egui::Popup::menu(&response)
        .show(|ui| target.and_then(|(table, cell)| menu(ui, editor, table, cell)))
        .and_then(|response| response.inner)
}

pub(super) fn row_move(rich: &RichText, cell: Cell, up: bool) -> Option<Edit> {
    let command = if up {
        Command::MoveRowUp
    } else {
        Command::MoveRowDown
    };
    rich.tables()
        .iter()
        .find(|table| table.id == cell.table)
        .is_some_and(|table| table.is_valid() && command.available(cell, table))
        .then_some(Edit { cell, command })
}

pub(super) fn movement_modifiers() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::CTRL | Modifiers::MAC_CMD | Modifiers::COMMAND
    } else {
        Modifiers::CTRL | Modifiers::ALT | Modifiers::COMMAND
    }
}

pub(super) fn shortcut(
    ui: &mut Ui,
    editor: Id,
    rich: &RichText,
    beep: impl FnOnce(),
) -> Option<Edit> {
    if !ui.is_enabled() || !has_focus(ui, editor) {
        return None;
    }
    let cell = remembered(ui.ctx(), editor)?;
    let (_, command) = [
        (Key::ArrowUp, Command::MoveRowUp),
        (Key::ArrowDown, Command::MoveRowDown),
        (Key::ArrowLeft, Command::MoveColumnLeft),
        (Key::ArrowRight, Command::MoveColumnRight),
    ]
    .into_iter()
    .find(|(key, _)| crate::script_view::consume_exact(ui, movement_modifiers(), *key))?;
    if rich
        .tables()
        .iter()
        .find(|table| table.id == cell.table)
        .is_some_and(|table| table.is_valid() && command.available(cell, table))
    {
        Some(Edit { cell, command })
    } else {
        beep();
        None
    }
}

pub(super) const COLUMN_WIDTH: f32 = 150.0;
const CELL_ACTIONS_WIDTH: f32 = 27.0;
const CELL_MARGIN: egui::Margin = egui::Margin::symmetric(4, 3);

pub(super) struct Grid {
    bounds: egui::Rect,
    rows: Vec<(f32, f32)>,
    spacing: egui::Vec2,
    valid: bool,
}

impl Grid {
    pub(super) fn allocate(ui: &mut Ui, table: &Table, editable: bool) -> Self {
        let (size, heights) = Self::measure(ui, table, editable);
        let (bounds, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        Self::place(ui, table, bounds, heights)
    }

    pub(super) fn measure(ui: &Ui, table: &Table, editable: bool) -> (egui::Vec2, Vec<f32>) {
        let valid = table.is_valid();
        let spacing = ui.spacing().item_spacing;
        let columns = table.rows().iter().map(Vec::len).max().unwrap_or_default();
        let mut heights = vec![ui.spacing().interact_size.y; table.row_count()];
        let mut vertical_spans = Vec::new();
        for (row, cells) in table.rows().iter().enumerate() {
            for (column, text) in cells.iter().enumerate() {
                let Some(span) = grid_origin(table, valid, row, column) else {
                    continue;
                };
                let width = span_extent(COLUMN_WIDTH, spacing.x, span.width);
                let width = width - if editable { CELL_ACTIONS_WIDTH } else { 0.0 };
                let galley = cell_galley(ui, text, table.cell_formatting(row, column), width);
                let height = (galley.rect.bottom().max(galley.mesh_bounds.bottom())
                    + CELL_MARGIN.sum().y)
                    .ceil();
                if span.height == 1 {
                    heights[row] = heights[row].max(height);
                } else {
                    vertical_spans.push((row, row + span.height - 1, height));
                }
            }
        }
        // Reserve any extra height within the span's own rows. Process shorter
        // end positions first so that later spans can reuse the reserved space.
        vertical_spans.sort_by_key(|&(_, last, _)| last);
        for (first, last, height) in vertical_spans {
            let available =
                heights[first..=last].iter().sum::<f32>() + spacing.y * (last - first) as f32;
            heights[last] += (height - available).max(0.0);
        }
        let size = egui::vec2(
            span_extent(COLUMN_WIDTH, spacing.x, columns),
            heights.iter().sum::<f32>() + spacing.y * heights.len().saturating_sub(1) as f32,
        );
        (size, heights)
    }

    pub(super) fn place(ui: &Ui, table: &Table, bounds: egui::Rect, heights: Vec<f32>) -> Self {
        let spacing = ui.spacing().item_spacing;
        let mut top = bounds.top();
        let rows = heights
            .into_iter()
            .map(|height| {
                let bottom = top + height;
                let measure = (top, bottom);
                top = bottom + spacing.y;
                measure
            })
            .collect();
        Self {
            bounds,
            rows,
            spacing,
            valid: table.is_valid(),
        }
    }

    pub(super) fn cell(&self, table: &Table, row: usize, column: usize) -> Option<egui::Rect> {
        let span = grid_origin(table, self.valid, row, column)?;
        Some(self.footprint(span))
    }

    fn footprint(&self, span: TableMerge) -> egui::Rect {
        let x = self.bounds.left() + span.column as f32 * (COLUMN_WIDTH + self.spacing.x);
        let (top, _) = self.rows[span.row];
        let (_, bottom) = self.rows[span.row + span.height - 1];
        let right = x + span_extent(COLUMN_WIDTH, self.spacing.x, span.width);
        egui::Rect::from_min_max(egui::pos2(x, top), egui::pos2(right, bottom))
    }

    fn position_at(&self, table: &Table, pointer: egui::Pos2) -> Option<(usize, usize)> {
        let row = self
            .rows
            .iter()
            .position(|&(top, bottom)| top <= pointer.y && pointer.y <= bottom)?;
        let x = pointer.x - self.bounds.left();
        if x < 0.0 {
            return None;
        }
        let stride = COLUMN_WIDTH + self.spacing.x;
        let column = (x / stride) as usize;
        (column < table.rows()[row].len() && x % stride <= COLUMN_WIDTH).then_some((row, column))
    }
}

fn span_extent(size: f32, gap: f32, count: usize) -> f32 {
    size * count as f32 + gap * count.saturating_sub(1) as f32
}

fn grid_origin(table: &Table, valid: bool, row: usize, column: usize) -> Option<TableMerge> {
    if !valid {
        return Some(TableMerge {
            row,
            column,
            width: 1,
            height: 1,
        });
    }
    table
        .cell_span(row, column)
        .filter(|span| (span.row, span.column) == (row, column))
}

fn cell_galley(
    ui: &Ui,
    text: &str,
    formatting: Option<&RichText>,
    cell_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let width = cell_width - CELL_MARGIN.sum().x;
    let mut layout = super::job(
        ui,
        text,
        formatting,
        &Default::default(),
        width,
        super::ReviewDisplay::default(),
    );
    if let Some(formatting) = formatting {
        super::layout_authored_fonts(ui, &mut layout, formatting);
        super::layout_bidi(ui, &mut layout, Some(formatting));
        super::layout_paragraphs_at_width(
            ui,
            &mut layout,
            formatting
                .paragraph_styles()
                .iter()
                .map(|style| (style.start, style.format.clone(), false)),
            width,
            false,
        );
        for tabs in &mut layout.paragraph_tabs {
            tabs.alignment = egui::Align::Min;
        }
    }
    let mut galley = ui.fonts_mut(|fonts| fonts.layout_job(layout));
    if let Some(formatting) = formatting.filter(|rich| {
        rich.paragraph_styles()
            .iter()
            .any(|style| alignment_factor(style.format.alignment) > 0.0)
    }) {
        align_cell_rows(std::sync::Arc::make_mut(&mut galley), formatting, width);
    }
    galley
}

fn alignment_factor(alignment: scribbler::rich_text::ParagraphAlignment) -> f32 {
    use scribbler::rich_text::ParagraphAlignment;
    match alignment {
        ParagraphAlignment::Center => 0.5,
        ParagraphAlignment::Right => 1.0,
        _ => 0.0,
    }
}

fn align_cell_rows(galley: &mut egui::Galley, formatting: &RichText, width: f32) {
    // Shift the visual rows after wrapping and shaping. Glyph coordinates stay
    // relative to their row, so painting, hit tests, and the caret agree.
    let mut paragraphs = galley.job.text.split_inclusive('\n');
    let mut paragraph_start = 0;
    let mut styles = formatting.paragraph_styles().iter().peekable();
    let mut bounds = egui::Rect::NOTHING;
    let scale = galley.pixels_per_point;
    for row in &mut galley.rows {
        if let Some(style) = styles.peek().filter(|style| style.start == paragraph_start)
            && !row.glyphs.is_empty()
        {
            let factor = alignment_factor(style.format.alignment);
            let tail = style.format.tail_indent_twips as f32 / 15.0;
            let right = if tail > 0.0 {
                tail.min(width)
            } else {
                width + tail
            };
            let shift = factor * (right - row.rect().right()).max(0.0);
            row.pos.x += (shift * scale).round() / scale;
            galley.rect.max.x = galley.rect.max.x.max(row.rect().right());
        }
        bounds = bounds.union(row.visuals.mesh_bounds.translate(row.pos.to_vec2()));
        if row.ends_with_newline {
            paragraph_start += paragraphs.next().map_or(0, str::len);
            while styles
                .peek()
                .is_some_and(|style| style.start < paragraph_start)
            {
                styles.next();
            }
        }
    }
    galley.mesh_bounds = bounds;
}

pub(super) fn take_open_link(ui: &Ui, editor: Id) -> Option<TextLink> {
    ui.data_mut(|data| {
        data.remove_temp::<Option<TextLink>>(editor.with("open table cell link"))
            .flatten()
    })
}

fn open_link(ui: &Ui, editor: Id, link: &TextLink) {
    ui.data_mut(|data| data.insert_temp(editor.with("open table cell link"), Some(link.clone())));
}

pub(super) fn cell(
    ui: &mut Ui,
    editor: Id,
    table: &mut Table,
    (row, column): (usize, usize),
    mut value: String,
    (region, table_valid): (egui::Rect, bool),
    (edit, styles, show_notes): (&mut Option<Edit>, &[NamedStyle], bool),
) -> (egui::Response, bool) {
    let cell = Cell {
        table: table.id,
        row,
        column,
    };
    let widget = cell.widget(editor);
    let reveal = editor.with("reveal found cell");
    let reveal_match = ui.data(|data| data.get_temp::<Cell>(reveal)) == Some(cell);
    if reveal_match {
        ui.memory_mut(|memory| memory.request_focus(widget));
    }
    let source = value.clone();
    let mut formatting = table.cell_formatting(row, column).cloned();
    let context_selection = ui
        .input(|input| input.pointer.button_pressed(egui::PointerButton::Secondary))
        .then(|| {
            egui::TextEdit::load_state(ui.ctx(), widget)?
                .cursor
                .char_range()
        })
        .flatten()
        .filter(|selection| !selection.is_empty());
    let selection_before = super::cursor_bytes(ui.ctx(), widget, &source);
    let match_style = ui
        .data_mut(|data| data.remove_temp::<bool>(widget.with("paste and match style")))
        .unwrap_or(false);
    let clipboard = crate::smart_clipboard::prepare(
        ui,
        widget,
        &source,
        formatting.as_ref(),
        match_style,
        styles,
    );
    let adjust = |text: &str, caret| {
        if let Some(clipboard) = &clipboard
            && clipboard.matches(&source, text)
        {
            let mut rich = formatting.clone().unwrap_or_default();
            rich.clear_replaced_cell_anchors(
                clipboard.deletion.as_ref().unwrap_or(&clipboard.selection),
            );
            return Some(clipboard.apply_rich(&source, Some(&rich)));
        }
        let mut rich = formatting.clone()?;
        rich.reconcile_cell_input(&source, text, selection_before.clone(), caret);
        Some(rich)
    };
    let working_width = region.width() - CELL_ACTIONS_WIDTH;
    let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, _width| {
        let text = buffer.as_str();
        let adjusted = (text != source).then(|| adjust(text, None)).flatten();
        cell_galley(
            ui,
            text,
            adjusted.as_ref().or(formatting.as_ref()),
            working_width,
        )
    };
    let editor_rect = region.with_max_x(region.left() + working_width);
    let mut editor_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(widget)
            .max_rect(editor_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    editor_ui.shrink_clip_rect(editor_rect);
    let mut output = egui::TextEdit::multiline(&mut value)
        .desired_rows(1)
        .desired_width(working_width)
        .margin(CELL_MARGIN)
        .clipboard_cut(clipboard.as_ref().and_then(|edit| edit.cut.clone()))
        .clipboard_undo(true)
        .layouter(&mut layouter)
        .id(widget)
        .show(&mut editor_ui);
    if let Some(selection) = context_selection
        && output.response.hovered()
        && output.cursor_range.is_some_and(|cursor| {
            cursor.is_empty()
                && selection
                    .as_sorted_char_range()
                    .contains(&cursor.primary.index)
        })
    {
        output.cursor_range = Some(selection);
        output.state.cursor.set_char_range(Some(selection));
        output.state.clone().store(ui.ctx(), widget);
    }
    let mut changed = false;
    if output.response.changed()
        || value != source
        || clipboard
            .as_ref()
            .is_some_and(|edit| edit.paste.is_some() && edit.matches(&source, &value))
    {
        let caret = output
            .cursor_range
            .and_then(|cursor| crate::char_byte(&value, cursor.primary.index));
        formatting = adjust(&value, caret);
        changed = value != source && table.set_cell(row, column, &value);
        changed |= formatting
            .clone()
            .is_some_and(|rich| table.set_cell_formatting(row, column, rich));
    }
    if let Some(rect) = crate::find_view::take_match_rect(ui, &output) {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
        if reveal_match {
            ui.data_mut(|data| data.insert_temp(editor.with("found cell reveal rect"), Some(rect)));
        }
    }
    if reveal_match && ui.is_rect_visible(output.response.rect) {
        ui.data_mut(|data| data.remove::<Cell>(reveal));
    }
    if show_notes
        && ui.is_enabled()
        && let Some(rich) = &formatting
    {
        super::paint_linked_note_anchors(ui, &value, rich, &output);
        if output.response.hovered()
            && let Some(byte) = super::byte_at_pointer(&value, &output)
        {
            let mut notes = rich
                .annotations()
                .iter()
                .filter(|note| !note.kind.is_inline() && note.range.contains(&byte));
            if let Some(note) = notes.next()
                && notes.next().is_none()
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                if output.response.clicked() && !ui.input(|input| input.modifiers.shift) {
                    crate::reference_panels::linked_comments::cell_anchor_clicked(
                        ui,
                        editor,
                        cell,
                        note.id,
                        output.response.interact_pointer_pos(),
                    );
                }
                output.response.response.clone().on_hover_text(&note.body);
            }
        }
    }
    let response = &output.response;
    let pointer_byte = super::byte_at_pointer(&value, &output);
    let link = formatting.as_ref().and_then(|rich| {
        let byte = pointer_byte?;
        rich.links().iter().find(|link| link.range.contains(&byte))
    });
    let modifiers = ui.input(|input| input.modifiers);
    let activate_link = ui.is_enabled()
        && link.is_some_and(|link| {
            (link.proof_reference || modifiers.alt) && !modifiers.shift && !modifiers.command
        });
    if activate_link {
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked()
            && let Some(link) = link
        {
            open_link(ui, editor, link);
        }
    }
    if ui.is_enabled() && response.secondary_clicked() {
        ui.data_mut(|data| {
            let key = widget.with("table cell context link");
            data.remove::<TextLink>(key);
            if let Some(link) = link {
                data.insert_temp(key, link.clone());
            }
        });
    }
    if response.has_focus() || response.secondary_clicked() {
        let previous = remembered(ui.ctx(), editor);
        let current = selection(ui, editor, table);
        let modifiers = ui.input(|input| input.modifiers);
        if response.clicked() {
            let next =
                if let Some(current) = current.filter(|_| modifiers.shift || modifiers.command) {
                    if modifiers.shift {
                        Selection::rectangle(current.anchor, cell)
                    } else {
                        let mut next = current;
                        let position = (row, column);
                        if next.positions.contains(&position) {
                            next.positions.retain(|selected| *selected != position);
                        } else {
                            next.positions.push(position);
                        }
                        next
                    }
                } else {
                    Selection::single(cell)
                };
            select(ui, editor, next);
        } else if response.secondary_clicked() {
            if current
                .as_ref()
                .is_none_or(|selection| !selection.contains(cell))
            {
                select(ui, editor, Selection::single(cell));
            }
            response.request_focus();
        } else if response.drag_started()
            || (previous != Some(cell) && !modifiers.shift && !modifiers.command)
        {
            select(ui, editor, Selection::single(cell));
        }
        remember(ui, editor, cell);
    }
    if table_valid && ui.is_enabled() {
        response.context_menu(|ui| {
            if let Some(link) =
                ui.data(|data| data.get_temp::<TextLink>(widget.with("table cell context link")))
                && ui.button("Open Link").clicked()
            {
                open_link(ui, editor, &link);
                ui.close();
            }
            if ui.button("Add Comment").clicked() {
                crate::reference_panels::linked_comments::request_cell_comment(
                    ui,
                    editor,
                    cell,
                    response.interact_pointer_pos(),
                );
                ui.close();
            }
            if cfg!(target_os = "macos") && ui.button("Paste and Match Style").clicked() {
                response.request_focus();
                ui.data_mut(|data| data.insert_temp(widget.with("paste and match style"), true));
                ui.ctx().request_repaint();
                ui.close();
            }
            let nested = ui
                .menu_button("Table", |ui| {
                    ui.menu_button("Table…", |ui| merge_controls(ui, editor, table, cell))
                        .inner
                        .flatten()
                })
                .inner
                .flatten();
            if let Some(selected) = nested.or_else(|| structure_controls(ui, table, cell)) {
                *edit = Some(selected);
            }
        });
        let actions_rect = region.with_min_x(editor_rect.right() + ui.spacing().item_spacing.x);
        let mut actions_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(widget.with("actions"))
                .max_rect(actions_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let actions = actions_ui.menu_button("⋯", |ui| menu(ui, editor, table, cell));
        if let Some(selected) = actions.inner.flatten() {
            *edit = Some(selected);
        }
        actions.response.on_hover_text("Cell actions");
    }
    if changed {
        ui.ctx().request_repaint();
    }
    (output.response.response, changed)
}

pub(super) fn read_only_cell(
    ui: &mut Ui,
    table: &Table,
    row: usize,
    column: usize,
    region: egui::Rect,
) {
    let text = &table.rows()[row][column];
    let galley = cell_galley(ui, text, table.cell_formatting(row, column), region.width());
    let mut label_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt((table.id, row, column))
            .max_rect(region - CELL_MARGIN)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    label_ui.shrink_clip_rect(region);
    label_ui.add(egui::Label::new(galley));
}

pub(super) fn finish_grid(
    ui: &mut Ui,
    editor: Id,
    table: &Table,
    grid: &Grid,
    cells: &[Vec<Option<egui::Response>>],
) {
    let position = ui.input(|input| input.pointer.latest_pos());
    for (row, responses) in cells.iter().enumerate() {
        for (column, response) in responses.iter().enumerate() {
            if response.as_ref().is_some_and(egui::Response::drag_started) {
                ui.data_mut(|data| {
                    data.insert_temp(
                        editor.with("table drag anchor"),
                        Cell {
                            table: table.id,
                            row,
                            column,
                        },
                    )
                });
            }
        }
    }
    let drag = ui.data(|data| data.get_temp::<Cell>(editor.with("table drag anchor")));
    if let Some(anchor) = drag.filter(|cell| cell.table == table.id) {
        let target = position
            .and_then(|position| grid.position_at(table, position))
            .map(|(row, column)| Cell {
                row,
                column,
                ..anchor
            });
        if let Some(target) = target {
            select(ui, editor, Selection::rectangle(anchor, target));
        }
        if !ui.input(|input| input.pointer.primary_down()) {
            if target.is_none() {
                ui.data_mut(|data| data.remove::<Selection>(editor.with("table cell selection")));
            }
            ui.data_mut(|data| data.remove::<Cell>(editor.with("table drag anchor")));
        }
    }
    paint_grid(ui, table, grid, selection(ui, editor, table).as_ref());
}

fn paint_grid(ui: &Ui, table: &Table, grid: &Grid, selection: Option<&Selection>) {
    if !grid.valid {
        return;
    }
    for (row, cells) in table.rows().iter().enumerate() {
        for column in 0..cells.len() {
            let Some(span) = grid_origin(table, true, row, column) else {
                continue;
            };
            let selected = selection.is_some_and(|selection| {
                selection.positions.len() > 1
                    && selection.positions.iter().any(|&(row, column)| {
                        row >= span.row
                            && row < span.row + span.height
                            && column >= span.column
                            && column < span.column + span.width
                    })
            });
            if selected || span.width > 1 || span.height > 1 {
                let rect = grid.footprint(span);
                let stroke = if selected {
                    ui.visuals().selection.stroke
                } else {
                    ui.visuals().widgets.noninteractive.bg_stroke
                };
                ui.painter()
                    .rect_stroke(rect, 3.0, stroke, egui::StrokeKind::Inside);
            }
        }
    }
}

pub(super) fn paint_read_only_grid(ui: &Ui, table: &Table, grid: &Grid) {
    paint_grid(ui, table, grid, None);
}

#[cfg(test)]
mod tests;
