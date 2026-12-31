use super::*;
use crate::rich_view::table_structure::{self, Cell};
use scribbler::rich_text::Table;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Prose,
    Cell(Cell),
}

impl Source {
    fn widget(self, body: Id) -> Id {
        match self {
            Self::Prose => body,
            Self::Cell(cell) => cell.widget(body),
        }
    }

    fn read(self, item: &Item) -> Option<&str> {
        match self {
            Self::Prose => Some(&item.text),
            Self::Cell(cell) => item
                .rich_text
                .as_ref()?
                .tables()
                .iter()
                .find(|table| {
                    table.id == cell.table
                        && table.is_valid()
                        && table.horizontal_merge_width(cell.row, cell.column) > 0
                })?
                .rows()
                .get(cell.row)?
                .get(cell.column)
                .map(String::as_str),
        }
    }
}

struct Region {
    source: Source,
    range: Range<usize>,
    offset: usize,
}

impl Region {
    fn local(&self, range: Range<usize>) -> Range<usize> {
        self.offset + range.start - self.range.start..self.offset + range.end - self.range.start
    }
}

#[derive(Default)]
struct Document {
    text: String,
    has_owner: bool,
    regions: Vec<Region>,
}

impl Document {
    fn new(item: &Item, tables: &[&Table]) -> Self {
        let mut document = Self::default();
        let mut start = 0;
        for table in tables
            .iter()
            .copied()
            .take_while(|table| table.anchor().is_some())
        {
            let anchor = table.anchor().unwrap();
            document.push(Source::Prose, start, &item.text[start..anchor]);
            document.push_cells(table);
            start = anchor;
        }
        document.push(Source::Prose, start, &item.text[start..]);
        for table in tables
            .iter()
            .copied()
            .filter(|table| table.anchor().is_none())
        {
            document.push_cells(table);
        }
        document
    }

    fn push_cells(&mut self, table: &Table) {
        for (row, cells) in table.rows().iter().enumerate() {
            for (column, text) in cells.iter().enumerate() {
                if table.horizontal_merge_width(row, column) > 0 {
                    let cell = Cell {
                        table: table.id,
                        row,
                        column,
                    };
                    self.push(Source::Cell(cell), 0, text);
                }
            }
        }
    }

    fn push(&mut self, source: Source, offset: usize, text: &str) {
        let owns_text = source != Source::Prose || !text.is_empty();
        // Keep empty prose positions for caret routing. Separators preserve
        // document context for regex anchors and delimit editable regions.
        if owns_text && self.has_owner {
            self.text.push('\u{fffc}');
        }
        self.has_owner |= owns_text;
        let start = self.text.len();
        self.text.push_str(text);
        self.regions.push(Region {
            source,
            range: start..self.text.len(),
            offset,
        });
    }

    fn position(&self, source: Source, byte: usize, backwards: bool) -> usize {
        let mut regions = self.regions.iter().filter(|region| {
            region.source == source
                && (region.offset..=region.offset + region.range.len()).contains(&byte)
        });
        let region = if backwards {
            regions.next_back()
        } else {
            regions.next()
        };
        region.map_or(0, |region| region.range.start + byte - region.offset)
    }

    fn revision_matches(
        &self,
        item: &Item,
        find: &FindView,
    ) -> Vec<(Source, regex::Match, Range<usize>)> {
        let color = find
            .revision_settings
            .color(find.revision_level.unwrap_or(RevisionLevel::First));
        let Some(rich) = &item.rich_text else {
            return Vec::new();
        };
        self.regions
            .iter()
            .flat_map(|region| {
                let formatting = match region.source {
                    Source::Prose => Some(rich),
                    Source::Cell(cell) => rich
                        .tables()
                        .iter()
                        .find(|table| table.id == cell.table)
                        .and_then(|table| table.cell_formatting(cell.row, cell.column)),
                };
                formatting
                    .map_or_else(Vec::new, |rich| rich.foreground_ranges(color))
                    .into_iter()
                    .filter_map(|local| {
                        let start = local.start.max(region.offset);
                        let end = local.end.min(region.offset + region.range.len());
                        (start < end).then_some(start..end)
                    })
                    .map(move |local| {
                        let range = region.range.start + (local.start - region.offset)
                            ..region.range.start + (local.end - region.offset);
                        (
                            region.source,
                            regex::Match {
                                range,
                                replacement: String::new(),
                            },
                            local,
                        )
                    })
            })
            .collect()
    }

    fn matches(
        &self,
        find: &FindView,
        selection: Option<(Source, Range<usize>)>,
        window: Range<usize>,
        bounds: Bounds,
        replacement: &str,
    ) -> Vec<(Source, regex::Match, Range<usize>)> {
        let pattern = find.regex_pattern();
        let regex = pattern
            .as_ref()
            .map(|pattern| pattern.prepare(&self.text, replacement));
        let literal = if let Some(edge) = find.mode.edge() {
            Some(word_edge_search::PreparedSearch::for_edge(
                &self.text,
                &find.query,
                word_edge_search::Options {
                    edge,
                    surface: Surface::Editor,
                    case_sensitive: find.options.case_sensitive,
                    ignore_diacritics: find.ignore_diacritics,
                },
            ))
        } else if find.uses_literal_diacritic_matching() {
            Some(word_edge_search::PreparedSearch::for_diacritics(
                &self.text,
                &find.query,
                find.options.case_sensitive,
                find.options.whole_word,
            ))
        } else {
            None
        };
        let search = |range: Range<usize>| {
            if find.mode == FindMode::Regex {
                regex
                    .as_ref()
                    .map_or_else(Vec::new, |regex| regex.matches(range, bounds))
            } else if let Some(literal) = &literal {
                literal
                    .ranges(range)
                    .into_iter()
                    .map(|range| regex::Match {
                        range,
                        replacement: replacement.to_owned(),
                    })
                    .collect()
            } else {
                find.search_matches(None, &self.text, range, bounds, replacement)
            }
        };
        self.regions
            .iter()
            .flat_map(|region| {
                if region.source == Source::Prose && region.range.is_empty() {
                    return Vec::new();
                }
                let range = if let Some((source, selection)) = &selection {
                    let start = selection.start.max(region.offset);
                    let end = selection.end.min(region.offset + region.range.len());
                    if *source != region.source || start >= end {
                        return Vec::new();
                    }
                    let base = region.range.start;
                    base + (start - region.offset)..base + (end - region.offset)
                } else {
                    let start = region.range.start.max(window.start);
                    let end = region.range.end.min(window.end);
                    if start > end {
                        return Vec::new();
                    }
                    start..end
                };
                search(range.clone())
                    .into_iter()
                    .filter(|matched| {
                        range.start <= matched.range.start && matched.range.end <= range.end
                    })
                    .map(|matched| {
                        let local = region.local(matched.range.clone());
                        (region.source, matched, local)
                    })
                    .collect()
            })
            .collect()
    }
}

fn editable_tables(item: &Item) -> Vec<&Table> {
    let mut tables: Vec<_> = item
        .rich_text
        .iter()
        .flat_map(RichText::tables)
        .filter(|table| {
            table.is_valid()
                && table
                    .anchor()
                    .is_none_or(|anchor| item.text.is_char_boundary(anchor))
        })
        .collect();
    tables.sort_by_key(|table| (table.anchor().is_none(), table.anchor()));
    tables
}

impl FindView {
    pub(crate) fn observe_table_cell(&mut self, ui: &egui::Ui, body: Id, item: &Item) {
        let ctx = ui.ctx();
        if !ui.is_enabled() || !window_focused(ctx) || !table_structure::has_focus(ui, body) {
            return;
        }
        let Some(cell) = table_structure::remembered(ctx, body) else {
            return;
        };
        let source = Source::Cell(cell);
        let Some(text) = source.read(item) else {
            return;
        };
        self.focused.observed = true;
        self.focused.editable = true;
        self.focused.bulk_editable = true;
        self.focused.target = Some(Target {
            viewport: ctx.viewport_id(),
            editor: cell.widget(body),
        });
        self.focused.text.clear();
        self.focused.text.push_str(text);
    }

    pub(crate) fn table_body(&mut self, ui: &egui::Ui, body: Id, item: &mut Item) -> bool {
        if !ui.is_enabled() {
            return false;
        }
        let ctx = ui.ctx();
        let tables = editable_tables(item);
        let cell = table_structure::remembered(ctx, body);
        let source = cell
            .map(Source::Cell)
            .filter(|source| source.read(item).is_some());
        let pending = self.focused.pending.filter(|(target, _, _)| {
            target.viewport == ctx.viewport_id()
                && cell.is_some_and(|cell| target.editor == cell.widget(body))
        });
        let source = if pending.is_some() || table_structure::has_focus(ui, body) {
            let Some(source) = source else {
                if pending.is_some() && ui.is_enabled() {
                    self.focused.pending = None;
                    self.focused.target = None;
                    self.focused.editable = false;
                    self.focused.bulk_editable = false;
                    self.report_scrivenings_replacements(ctx, 0);
                }
                return false;
            };
            source
        } else {
            Source::Prose
        };
        if tables.is_empty() {
            return self.body(ui, body, item);
        }
        let editor = source.widget(body);
        let text = source.read(item).unwrap_or_default();
        let Some((command, enter)) = self.observe(ui, editor, text, true, true) else {
            return false;
        };
        self.sync_query();
        let selection = editor_selection(ctx, editor, text);
        let document = Document::new(item, &tables);
        let mut changed = false;
        let mut target = source;
        match command {
            Command::Navigate(direction)
                if self.focused.linked_body == Some(body)
                    && source == Source::Prose
                    && self.mode != FindMode::Formatting =>
            {
                self.navigate_linked(ctx, body, item, direction);
            }
            Command::Navigate(direction) => {
                target =
                    self.navigate_tables(ui, body, item, &document, (source, selection), direction);
            }
            Command::Selection => self.capture(ctx, editor, text),
            Command::Replace | Command::ReplaceAndFind | Command::ReplaceAll
                if self.mode != FindMode::Formatting && !self.query.is_empty() =>
            {
                let all = matches!(command, Command::ReplaceAll);
                let scoped = !all || self.selection_only;
                let scope = scoped.then(|| (source, selection.clone()));
                let bounds = if all && scoped {
                    Bounds::Scoped
                } else {
                    Bounds::Context
                };
                let edits = document
                    .matches(
                        self,
                        scope,
                        0..document.text.len(),
                        bounds,
                        &self.replacement,
                    )
                    .into_iter()
                    .filter(|(_, matched, local)| {
                        (all || *local == selection)
                            && document.text[matched.range.clone()] != matched.replacement
                    })
                    .collect::<Vec<_>>();
                let mut count = 0;
                let mut anchor = selection.start;
                for (owner, mut edit, local) in edits.into_iter().rev() {
                    edit.range = local;
                    if apply_edit(item, owner, &edit) {
                        count += 1;
                        if !all {
                            anchor = edit.range.start + edit.replacement.len();
                        }
                    }
                }
                changed = count > 0;
                self.report_table_count(ctx, count);
                if changed {
                    let text = source.read(item).unwrap_or_default();
                    let anchor = text.floor_char_boundary(anchor.min(text.len()));
                    if let Source::Cell(cell) = source {
                        table_structure::find_cell(ui, body, cell);
                    }
                    select_and_scroll(ctx, editor, text, anchor..anchor, true);
                    if matches!(command, Command::ReplaceAndFind) {
                        let document = Document::new(item, &editable_tables(item));
                        target = self.navigate_tables(
                            ui,
                            body,
                            item,
                            &document,
                            (source, anchor..anchor),
                            FindDirection::Forward,
                        );
                    }
                }
            }
            _ => {}
        }
        let target_id = target.widget(body);
        self.focused.target = Some(Target {
            viewport: ctx.viewport_id(),
            editor: target_id,
        });
        if window_focused(ctx) {
            self.focused.observed = true;
        }
        self.refresh(ctx, target_id, target.read(item).unwrap_or_default());
        self.after_return(ctx, enter);
        changed
    }

    fn navigate_tables(
        &mut self,
        ui: &egui::Ui,
        body: Id,
        item: &Item,
        document: &Document,
        (source, selection): (Source, Range<usize>),
        direction: FindDirection,
    ) -> Source {
        let ctx = ui.ctx();
        if self.mode == FindMode::Regex && self.regex_pattern().is_none() {
            self.report_table_count(ctx, 0);
            return source;
        }
        let backwards = direction == FindDirection::Backward;
        let byte = document.position(
            source,
            if backwards {
                selection.start
            } else {
                selection.end
            },
            backwards,
        );
        let all = 0..document.text.len();
        let found = if self.mode.uses_pattern() || self.uses_literal_diacritic_matching() {
            let scope = if backwards { 0..byte } else { byte..all.end };
            let find = |scope| {
                let mut matches = document
                    .matches(self, None, scope, Bounds::Context, "")
                    .into_iter()
                    .filter(|(_, matched, _)| !matched.range.is_empty());
                if backwards {
                    matches.next_back()
                } else {
                    matches.next()
                }
            };
            find(scope).or_else(|| find(all))
        } else {
            let mut matches = if self.mode == FindMode::Formatting {
                document.revision_matches(item, self)
            } else {
                document.matches(self, None, all, Bounds::Context, "")
            };
            if backwards {
                matches.reverse();
            }
            let index = matches
                .iter()
                .position(|(_, matched, _)| {
                    if backwards {
                        matched.range.end <= byte
                    } else {
                        matched.range.start >= byte
                    }
                })
                .unwrap_or_default();
            matches.into_iter().nth(index)
        };
        if let Some((owner, _, range)) = found {
            if let Source::Cell(cell) = owner {
                table_structure::find_cell(ui, body, cell);
            }
            self.finish_navigation(
                ctx,
                owner.widget(body),
                owner.read(item).unwrap_or_default(),
                Some(range),
                true,
            );
            owner
        } else {
            self.finish_navigation(
                ctx,
                source.widget(body),
                source.read(item).unwrap_or_default(),
                None,
                false,
            );
            source
        }
    }

    fn report_table_count(&mut self, ctx: &egui::Context, count: usize) {
        if self.mode == FindMode::Regex && self.regex_pattern().is_none() {
            self.last_match = None;
            self.message = "Invalid regular expression".into();
            crate::beep();
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        } else {
            self.report_scrivenings_replacements(ctx, count);
        }
    }
}

fn apply_edit(item: &mut Item, source: Source, edit: &regex::Match) -> bool {
    match source {
        Source::Prose => apply_prose_edit(item, edit),
        Source::Cell(Cell { table, row, column }) => {
            let Some(table) = item
                .rich_text
                .as_mut()
                .and_then(|rich| rich.table_mut(table))
            else {
                return false;
            };
            let mut text = table.rows()[row][column].clone();
            let mut formatting = table.cell_formatting(row, column).cloned();
            if let Some(rich) = &mut formatting {
                rich.reconcile_edit(&text, edit.range.clone(), &edit.replacement);
            }
            text.replace_range(edit.range.clone(), &edit.replacement);
            if !table.set_cell(row, column, text) {
                return false;
            }
            if let Some(rich) = formatting {
                table.set_cell_formatting(row, column, rich);
            }
            true
        }
    }
}

fn apply_prose_edit(item: &mut Item, edit: &regex::Match) -> bool {
    if let Some(rich) = &mut item.rich_text {
        let adjacent_table = rich.tables().iter().any(|table| {
            table
                .anchor()
                .is_some_and(|anchor| edit.range.contains(&anchor) || anchor == edit.range.end)
        });
        if adjacent_table {
            let mut updated = rich.clone();
            updated.reconcile_edit(&item.text, edit.range.clone(), &edit.replacement);
            // Reconciliation can move a table to the preceding paragraph if the
            // edit deletes its paragraph break. Keep the table in place.
            let anchors_preserved =
                rich.tables()
                    .iter()
                    .zip(updated.tables())
                    .all(|(before, after)| {
                        before.anchor().map(|anchor| {
                            if anchor < edit.range.end {
                                anchor
                            } else {
                                anchor - edit.range.len() + edit.replacement.len()
                            }
                        }) == after.anchor()
                    });
            if !anchors_preserved {
                return false;
            }
            *rich = updated;
        } else {
            rich.reconcile_edit(&item.text, edit.range.clone(), &edit.replacement);
        }
    }
    item.text
        .replace_range(edit.range.clone(), &edit.replacement);
    true
}
