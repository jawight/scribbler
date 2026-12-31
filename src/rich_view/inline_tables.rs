use super::{FoundTable, found_table, table_structure};
use crate::egui::{self, Align, Galley, Id, Layout, Pos2, Rect, Ui, UiBuilder, Vec2};
use crate::page_view::Canvas;
use scribbler::rich_text::RichText;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) struct Slot {
    pub row: usize,
    pub height: f32,
    pub pos: Pos2,
    pub width: f32,
}

struct Block {
    id: Uuid,
    size: Vec2,
    heights: Vec<f32>,
    slot: Slot,
}

#[derive(Default)]
pub(crate) struct InlineTables {
    blocks: Vec<Block>,
}

impl InlineTables {
    /// Anchors can sit on either side of a paragraph separator. Use the next
    /// visual row in both cases while keeping the original UTF-8 offsets.
    pub(crate) fn layout(
        &mut self,
        ui: &Ui,
        mut galley: Arc<Galley>,
        text: &str,
        rich: Option<&RichText>,
        canvas: Option<&Canvas<'_>>,
        editable: bool,
    ) -> Arc<Galley> {
        self.blocks.clear();
        let mut slots = Vec::new();
        if let Some(rich) =
            rich.filter(|rich| rich.tables().iter().any(|table| table.anchor().is_some()))
        {
            let mut authored = text.char_indices();
            let mut start = 0;
            let starts: Vec<_> = galley
                .rows
                .iter()
                .map(|row| {
                    let row_start = start;
                    if let Some((index, ch)) = row
                        .char_count_including_newline()
                        .checked_sub(1)
                        .and_then(|count| authored.nth(count))
                    {
                        start = index + ch.len_utf8();
                    }
                    row_start
                })
                .collect();
            for table in rich.tables() {
                let Some(anchor) = table
                    .anchor()
                    .filter(|&anchor| anchor <= text.len() && text.is_char_boundary(anchor))
                else {
                    continue;
                };
                let row = starts.partition_point(|&start| start < anchor);
                let (size, heights) = table_structure::Grid::measure(ui, table, editable);
                let spacing = ui.spacing().item_spacing.y;
                let controls = if editable {
                    ui.spacing().interact_size.y + spacing
                } else {
                    0.0
                };
                self.blocks.push(Block {
                    id: table.id,
                    size,
                    heights,
                    slot: Slot {
                        row,
                        height: size.y + controls + 2.0 * spacing,
                        pos: Pos2::ZERO,
                        width: f32::INFINITY,
                    },
                });
            }
            self.blocks.sort_by_key(|block| block.slot.row);
            slots.extend(self.blocks.iter_mut().map(|block| &mut block.slot));
        }
        if let Some(canvas) = canvas {
            canvas.paginate(Arc::make_mut(&mut galley), text, rich, &mut slots);
        } else if !slots.is_empty() {
            Self::reserve(Arc::make_mut(&mut galley), &mut slots);
        }
        galley
    }

    fn reserve(galley: &mut Galley, slots: &mut [&mut Slot]) {
        let mut offset = 0.0;
        let mut slots = slots.iter_mut().peekable();
        let mut bounds = Rect::NOTHING;
        for (index, row) in galley.rows.iter_mut().enumerate() {
            while slots.peek().is_some_and(|slot| slot.row == index) {
                let slot = slots.next().unwrap();
                slot.pos = egui::pos2(0.0, row.pos.y + offset);
                offset += slot.height;
            }
            row.pos.y += offset;
            bounds = bounds.union(row.visuals.mesh_bounds.translate(row.pos.to_vec2()));
        }
        let bottom = galley.rect.bottom();
        for slot in slots {
            slot.pos = egui::pos2(0.0, bottom + offset);
            offset += slot.height;
        }
        galley.rect.max.y += offset;
        galley.mesh_bounds = bounds;
    }

    pub(crate) fn contains(&self, id: Uuid) -> bool {
        self.blocks.iter().any(|block| block.id == id)
    }

    pub(crate) fn show_read_only(
        &self,
        ui: &mut Ui,
        rich: &RichText,
        text: &str,
        editor: Id,
        origin: Pos2,
    ) {
        let selected = found_table(ui, rich, text, editor);
        for block in &self.blocks {
            let Some(table) = rich.tables().iter().find(|table| table.id == block.id) else {
                continue;
            };
            block.show(ui, editor, origin, false, |ui, top, heights| {
                let bounds = Rect::from_min_size(top, block.size);
                let grid = table_structure::Grid::place(ui, table, bounds, heights);
                for (row, cells) in table.rows().iter().enumerate() {
                    for column in 0..cells.len() {
                        if let Some(region) = grid.cell(table, row, column) {
                            table_structure::read_only_cell(ui, table, row, column, region);
                        }
                    }
                }
                table_structure::paint_read_only_grid(ui, table, &grid);
            });
            super::paint_found_table_rect(
                ui,
                editor,
                selected_for(selected, block.id),
                block.rect(ui, origin),
                true,
                false,
            );
        }
    }

    pub(super) fn show(
        &self,
        ui: &mut Ui,
        rich: &mut RichText,
        text: &str,
        (cursor, cursor_before_click): (usize, Option<egui::text::CCursorRange>),
        output: &egui::text_edit::TextEditOutput,
        (edit, styles, show_notes): (
            &mut Option<table_structure::Edit>,
            &[scribbler::rich_text::NamedStyle],
            bool,
        ),
    ) -> bool {
        let editor = output.response.id;
        let origin = output.galley_pos;
        let selected = found_table(ui, rich, text, editor);
        let cursor_anchor = rich.table_paragraph_anchor(text, cursor);
        let mut changed = false;
        for block in &self.blocks {
            let Some(table) = rich.table_mut(block.id) else {
                continue;
            };
            let mut remove = false;
            let mut move_to_cursor = false;
            let reveal = table_structure::reveal_match(ui, editor, block.id);
            block.show(ui, editor, origin, reveal, |ui, top, heights| {
                let bounds = Rect::from_min_size(top, block.size);
                let grid = table_structure::Grid::place(ui, table, bounds, heights);
                changed |=
                    super::editable_grid(ui, editor, table, &grid, (edit, styles, show_notes));
                // Grid measurements describe the pre-edit table for this frame.
                // Perform operations that change the geometry after rendering it.
                ui.allocate_space(block.size);
                let menu = ui.menu_button("Table", |ui| {
                    changed |= super::table_actions(
                        ui,
                        table,
                        cursor_anchor,
                        &mut move_to_cursor,
                        &mut remove,
                    );
                    changed |= super::column_alignment(ui, table);
                });
                // The manuscript also receives pointer presses inside the inline slot.
                if menu.response.is_pointer_button_down_on()
                    && let Some(selection) = cursor_before_click
                {
                    let mut state = output.state.clone();
                    state.cursor.set_char_range(Some(selection));
                    state.store(ui.ctx(), editor);
                }
            });
            table_structure::scroll_to_found_cell(ui, editor);
            super::paint_found_table_rect(
                ui,
                editor,
                selected_for(selected, block.id),
                block.rect(ui, origin),
                true,
                remove,
            );
            if remove {
                changed |= rich.remove_table(block.id);
            } else if move_to_cursor {
                changed |= rich.set_table_anchor(block.id, text, cursor_anchor);
            }
        }
        if changed {
            ui.ctx().request_repaint();
        }
        changed
    }
}

fn selected_for(selected: Option<FoundTable>, id: Uuid) -> Option<FoundTable> {
    selected.filter(|selection| selection.table == id)
}

impl Block {
    fn rect(&self, ui: &Ui, origin: Pos2) -> Rect {
        let top = origin + self.slot.pos.to_vec2();
        let width = (ui.clip_rect().right() - top.x).clamp(0.0, self.slot.width);
        Rect::from_min_size(top, egui::vec2(width, self.slot.height))
    }

    fn show(
        &self,
        ui: &mut Ui,
        editor: Id,
        origin: Pos2,
        reveal: bool,
        draw: impl FnOnce(&mut Ui, Pos2, Vec<f32>),
    ) {
        let rect = self.rect(ui, origin);
        if !reveal && !ui.is_rect_visible(rect) {
            return;
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt((editor, self.id))
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        child.shrink_clip_rect(rect);
        child.add_space(ui.spacing().item_spacing.y);
        egui::ScrollArea::horizontal()
            .id_salt("inline table columns")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(&mut child, |ui| {
                draw(ui, ui.cursor().min, self.heights.clone())
            });
    }
}

#[cfg(test)]
mod tests;
