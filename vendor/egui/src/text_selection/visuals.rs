use std::sync::Arc;

use crate::{Galley, Painter, Rect, Ui, Visuals, pos2, vec2};

use super::CCursorRange;

#[derive(Clone, Debug)]
pub struct RowVertexIndices {
    pub row: usize,
    pub vertex_indices: [u32; 6],
}

/// Adds text selection rectangles to the galley.
pub fn paint_text_selection(
    galley: &mut Arc<Galley>,
    visuals: &Visuals,
    cursor_range: &CCursorRange,
    mut new_vertex_indices: Option<&mut Vec<RowVertexIndices>>,
) {
    if cursor_range.is_empty() {
        return;
    }

    // We need to modify the galley (add text selection painting to it),
    // and so we need to clone it if it is shared:
    let galley: &mut Galley = Arc::make_mut(galley);

    let background_color = visuals.selection.bg_fill;
    let text_color = visuals.selection.stroke.color;

    let [min, max] = cursor_range.sorted_cursors();
    let min = galley.layout_from_cursor(min);
    let max = galley.layout_from_cursor(max);

    for ri in min.row..=max.row {
        let placed_row = &mut galley.rows[ri];
        let row = Arc::make_mut(&mut placed_row.row);

        let first_glyph_index = if ri == min.row { min.column } else { 0 };
        let last_glyph_index = if ri == max.row {
            max.column
        } else {
            row.glyphs.len()
        };
        let newline_size = if ri != max.row && placed_row.ends_with_newline {
            row.height() / 2.0
        } else {
            0.0
        };
        let spans = if row.is_bidirectional() {
            let mut spans = row.bidi_selection_spans(first_glyph_index..last_glyph_index);
            if newline_size > 0.0 {
                let x = row.x_offset(row.glyphs.len());
                if row.paragraph_is_rtl() {
                    spans.push(x - newline_size..x);
                } else {
                    spans.push(x..x + newline_size);
                }
            }
            spans
        } else {
            let left = if ri == min.row {
                row.x_offset(min.column)
            } else {
                0.0
            };
            let right = if ri == max.row {
                row.x_offset(max.column)
            } else {
                row.size.x + newline_size
            };
            vec![left..right]
        };
        let mesh = &mut row.visuals.mesh;

        if !row.glyphs.is_empty() {
            // Change color of the selected text:
            let first_vertex_index = row
                .glyphs
                .get(first_glyph_index)
                .map_or(row.visuals.glyph_vertex_range.end, |g| g.first_vertex as _);
            let last_vertex_index = row
                .glyphs
                .get(last_glyph_index)
                .map_or(row.visuals.glyph_vertex_range.end, |g| g.first_vertex as _);

            for vi in first_vertex_index..last_vertex_index {
                mesh.vertices[vi].color = text_color;
            }
        }

        // Insert selection backgrounds between the existing backgrounds and glyph mesh.
        for span in spans {
            let rect = Rect::from_min_max(pos2(span.start, 0.0), pos2(span.end, row.size.y));
            let num_indices_before = mesh.indices.len();
            mesh.add_colored_rect(rect, background_color);
            let selection_triangles = mesh.indices[num_indices_before..]
                .try_into()
                .expect("Expected two triangles for the selection rectangle");
            mesh.indices[row.visuals.glyph_index_start..].rotate_right(6);
            if let Some(new_vertex_indices) = &mut new_vertex_indices {
                new_vertex_indices.push(RowVertexIndices {
                    row: ri,
                    vertex_indices: selection_triangles,
                });
            }
        }
        row.visuals.mesh_bounds = mesh.calc_bounds();
    }
}

/// Paint one end of the selection, e.g. the primary cursor.
///
/// This will never blink.
pub fn paint_cursor_end(painter: &Painter, visuals: &Visuals, cursor_rect: Rect) {
    let stroke = visuals.text_cursor.stroke;

    let top = cursor_rect.center_top();
    let bottom = cursor_rect.center_bottom();

    painter.line_segment([top, bottom], (stroke.width, stroke.color));

    if false {
        // Roof/floor:
        let extrusion = 3.0;
        let width = 1.0;
        painter.line_segment(
            [top - vec2(extrusion, 0.0), top + vec2(extrusion, 0.0)],
            (width, stroke.color),
        );
        painter.line_segment(
            [bottom - vec2(extrusion, 0.0), bottom + vec2(extrusion, 0.0)],
            (width, stroke.color),
        );
    }
}

/// Paint one end of the selection, e.g. the primary cursor, with blinking (if enabled).
pub fn paint_text_cursor(
    ui: &Ui,
    painter: &Painter,
    primary_cursor_rect: Rect,
    time_since_last_interaction: f64,
) {
    if ui.visuals().text_cursor.blink {
        let on_duration = ui.visuals().text_cursor.on_duration;
        let off_duration = ui.visuals().text_cursor.off_duration;
        let total_duration = on_duration + off_duration;

        let time_in_cycle = (time_since_last_interaction % (total_duration as f64)) as f32;

        let wake_in = if time_in_cycle < on_duration {
            // Cursor is visible
            paint_cursor_end(painter, ui.visuals(), primary_cursor_rect);
            on_duration - time_in_cycle
        } else {
            // Cursor is not visible
            total_duration - time_in_cycle
        };

        ui.request_repaint_after_secs(wake_in);
    } else {
        paint_cursor_end(painter, ui.visuals(), primary_cursor_rect);
    }
}
