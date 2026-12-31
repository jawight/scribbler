use std::{cell::Cell, sync::Arc};

use crate::egui::{
    self, Color32, Event, Id, Key, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, Vec2, pos2,
    text::{CCursor, Galley, LayoutJob},
    text_edit::TextEditState,
    text_selection::TextCursorState,
    vec2,
};
use scribbler::{
    preferences::{PageViewChoice, PageViewPreferences},
    print::{MANUSCRIPT_PAGE_BREAK, PageLayout},
    project::Project,
    writing,
};

#[derive(Clone, Copy, Default, PartialEq)]
enum Zoom {
    #[default]
    Actual,
    Scale(f32),
    Width,
    Page,
}

#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    pub choice: PageViewChoice,
    pub paper: &'a PageLayout,
    pub preferences: &'a PageViewPreferences,
    pub surface: Surface,
}

const PAGE_INSET: f32 = 20.0;
const MAX_SPACING: u16 = 96;

#[derive(Clone, Copy)]
pub(super) enum Surface {
    Editor,
    QuickReference,
}

impl Surface {
    fn colors(
        self,
        preferences: &PageViewPreferences,
        visuals: &egui::Visuals,
    ) -> (Color32, Color32) {
        let (paper, surrounding) = match self {
            Self::Editor => (preferences.paper_color, preferences.background),
            Self::QuickReference => (
                preferences.reference_paper_color,
                preferences.reference_background,
            ),
        };
        let default_paper = if visuals.dark_mode {
            Color32::from_gray(32)
        } else {
            Color32::WHITE
        };
        (
            paper.map_or(default_paper, rgb),
            surrounding.map_or(Color32::from_gray(91), rgb),
        )
    }
}

fn rgb([red, green, blue]: [u8; 3]) -> Color32 {
    Color32::from_rgb(red, green, blue)
}

pub(super) fn editor_surrounding(
    preferences: &PageViewPreferences,
    visuals: &egui::Visuals,
) -> Color32 {
    Surface::Editor.colors(preferences, visuals).1
}

pub(super) fn fixed_width_surrounding(
    preferences: &PageViewPreferences,
    visuals: &egui::Visuals,
    fade: f32,
) -> Color32 {
    preferences
        .fixed_width_background
        .map_or_else(|| visuals.panel_fill.gamma_multiply(1.0 - fade * 0.8), rgb)
}

fn color_option(ui: &mut Ui, label: &str, color: &mut Option<[u8; 3]>, default: Color32) {
    let mut value = color.unwrap_or([default.r(), default.g(), default.b()]);
    ui.horizontal(|ui| {
        ui.label(label);
        if ui.color_edit_button_srgb(&mut value).changed() {
            *color = Some(value);
        }
    });
}

fn accept_spacing(spacing: &mut u16, text: &str) -> bool {
    let Ok(value) = text.trim().parse::<u16>() else {
        return false;
    };
    if value > MAX_SPACING {
        return false;
    }
    *spacing = value;
    true
}

fn spacing_option(ui: &mut Ui, spacing: &mut u16) {
    let id = ui.make_persistent_id("page spacing");
    let (mut text, mut invalid) = ui.data_mut(|data| {
        data.remove_temp::<(String, bool)>(id)
            .unwrap_or_else(|| (spacing.to_string(), false))
    });
    ui.horizontal(|ui| {
        ui.label("Page spacing (pt)");
        let response = ui.add(
            egui::TextEdit::singleline(&mut text)
                .id(id)
                .desired_width(48.0),
        );
        if response.changed() {
            invalid = false;
        }
        if response.lost_focus() {
            invalid = !accept_spacing(spacing, &text);
            text = spacing.to_string();
        }
        if invalid {
            ui.label(format!("Enter a whole number from 0 to {MAX_SPACING}."));
        }
    });
    ui.data_mut(|data| data.insert_temp(id, (text, invalid)));
}

pub(super) fn paper(project: &Project, compile_dimensions: bool) -> PageLayout {
    if compile_dimensions {
        if let Some(settings) = &project.compile_settings
            && settings.format.has_paper_dimensions()
        {
            return settings.resolved_page_layout(project);
        }
        if let Some(paper) = &project.last_compile_page_layout {
            return paper.clone();
        }
    }
    project.direct_page_layout.clone()
}

pub(super) fn preferences(ui: &mut Ui, preferences: &mut PageViewPreferences) -> bool {
    let previous = preferences.clone();
    ui.collapsing("Page View", |ui| {
        ui.checkbox(
            &mut preferences.new_project.enabled,
            "Use Page View in new projects",
        );
        ui.checkbox(
            &mut preferences.new_project.facing,
            "Two Pages Across in new projects",
        );
        ui.checkbox(
            &mut preferences.compile_dimensions,
            "Use Compile dimensions",
        );
        ui.checkbox(&mut preferences.centered, "Center pages");
        ui.checkbox(&mut preferences.margin_guides, "Show margin guides");
        ui.checkbox(&mut preferences.shadow, "Show page shadows");
        spacing_option(ui, &mut preferences.spacing);
        let (paper, surrounding) = Surface::Editor.colors(preferences, ui.visuals());
        let (reference_paper, reference_surrounding) =
            Surface::QuickReference.colors(preferences, ui.visuals());
        let fixed_width = fixed_width_surrounding(preferences, ui.visuals(), 0.65);
        color_option(ui, "Editor paper", &mut preferences.paper_color, paper);
        color_option(
            ui,
            "Editor surroundings",
            &mut preferences.background,
            surrounding,
        );
        color_option(
            ui,
            "Quick Reference paper",
            &mut preferences.reference_paper_color,
            reference_paper,
        );
        color_option(
            ui,
            "Quick Reference surroundings",
            &mut preferences.reference_background,
            reference_surrounding,
        );
        color_option(
            ui,
            "Fixed-width surroundings",
            &mut preferences.fixed_width_background,
            fixed_width,
        );
        ui.checkbox(&mut preferences.footer, "Show editor footer");
        ui.add_enabled_ui(preferences.footer, |ui| {
            ui.checkbox(&mut preferences.page_status, "Show page status");
            ui.checkbox(&mut preferences.words, "Show word count");
            ui.checkbox(&mut preferences.characters, "Show character count");
        });
    });
    previous != *preferences
}

#[derive(Clone, Copy)]
struct Status {
    first: usize,
    last: usize,
    total: usize,
    columns: usize,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            first: 0,
            last: 0,
            total: 1,
            columns: 1,
        }
    }
}

pub(super) fn footer(
    ui: &mut Ui,
    id: Id,
    text: &str,
    preferences: &PageViewPreferences,
    paginated: bool,
    controls: impl FnOnce(&mut Ui),
) {
    footer_with(ui, id, text, preferences, paginated, false, controls);
}

pub(super) fn footer_with(
    ui: &mut Ui,
    id: Id,
    text: &str,
    preferences: &PageViewPreferences,
    paginated: bool,
    script: bool,
    content: impl FnOnce(&mut Ui),
) {
    footer_layout(ui, id, preferences, paginated, script, content, |ui| {
        if !script && preferences.words {
            ui.label(format!("{} words", writing::word_count(text)));
        }
        if !script && preferences.characters {
            ui.label(format!("{} characters", text.chars().count()));
        }
    });
}

pub(super) fn footer_layout(
    ui: &mut Ui,
    id: Id,
    preferences: &PageViewPreferences,
    paginated: bool,
    script: bool,
    content: impl FnOnce(&mut Ui),
    counts: impl FnOnce(&mut Ui),
) {
    if !script && !preferences.footer {
        content(ui);
        return;
    }
    egui::Panel::bottom(id.with("footer")).show_inside(ui, |ui| {
        ui.horizontal(|ui| {
            content(ui);
            if paginated && preferences.page_status {
                let status = ui.data(|data| data.get_temp::<Status>(id).unwrap_or_default());
                let first = status.first + 1;
                let last = status.last + 1;
                let total = status.total;
                let previous = ui
                    .add_enabled(first > 1, egui::Button::new("‹"))
                    .on_hover_text("Previous page")
                    .clicked();
                if first == last {
                    ui.label(format!("Page {first} of {total}"));
                } else {
                    ui.label(format!("Pages {first}–{last} of {total}"));
                }
                let next = ui
                    .add_enabled(last < total, egui::Button::new("›"))
                    .on_hover_text("Next page")
                    .clicked();
                if previous || next {
                    let target = if previous {
                        status.first.saturating_sub(status.columns)
                    } else {
                        (status.first + status.columns).min(status.total - 1)
                    };
                    ui.data_mut(|data| data.insert_temp(id.with("navigate"), target));
                }
            }
            counts(ui);
        });
    });
}

#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    page: Vec2,
    text_offset: Vec2,
    text_size: Vec2,
    gap: f32,
    columns: usize,
    offset: f32,
    canvas_width: f32,
    scale: f32,
}

impl Geometry {
    fn new(view: View<'_>, viewport: Vec2, zoom: Zoom) -> Self {
        let (width, height) = view.paper.dimensions();
        let paper = vec2(width as f32, height as f32);
        let gap = f32::from(view.preferences.spacing.min(MAX_SPACING));
        let width_fit = (viewport.x - 2.0 * PAGE_INSET).max(24.0) / paper.x;
        let height_fit = (viewport.y - 2.0 * PAGE_INSET).max(24.0) / paper.y;
        let facing_min_scale = match zoom {
            Zoom::Actual => 1.0,
            Zoom::Scale(scale) => scale,
            Zoom::Width => (320.0 / paper.x).min(1.0),
            Zoom::Page => width_fit.min(height_fit).min(1.0),
        };
        let columns = if view.choice.facing
            && 2.0 * paper.x * facing_min_scale + 3.0 * PAGE_INSET <= viewport.x
        {
            2
        } else {
            1
        };
        let width_fit = if columns == 2 {
            (viewport.x - 3.0 * PAGE_INSET).max(24.0) / (2.0 * paper.x)
        } else {
            width_fit
        };
        let scale = match zoom {
            Zoom::Actual => 1.0,
            Zoom::Scale(scale) => scale,
            Zoom::Width => width_fit,
            Zoom::Page => width_fit.min(height_fit),
        };
        let [top, right, bottom, left] = if view.paper.margins.is_some() {
            view.paper.fitted_margins().map(|points| points as f32)
        } else {
            let uniform = f32::from(view.paper.margin_points).min(paper.min_elem() / 2.0 - 12.0);
            [uniform; 4]
        };
        let page = paper * scale;
        let text_offset = vec2(left, top) * scale;
        let text_size = (paper - vec2(left + right, top + bottom)) * scale;
        let occupied = page.x * columns as f32 + PAGE_INSET * (columns + 1) as f32;
        let offset = if view.preferences.centered {
            (viewport.x - occupied).max(0.0) / 2.0
        } else {
            0.0
        };
        Self {
            page,
            text_offset,
            text_size,
            gap,
            columns,
            offset,
            canvas_width: viewport.x.max(occupied),
            scale,
        }
    }

    fn sheet(self, index: usize) -> Rect {
        let col = (index % self.columns) as f32;
        let row = (index / self.columns) as f32;
        Rect::from_min_size(
            pos2(
                self.offset + PAGE_INSET + col * (self.page.x + PAGE_INSET),
                PAGE_INSET + row * (self.page.y + self.gap),
            ),
            self.page,
        )
    }

    fn text_area(self, index: usize) -> Rect {
        Rect::from_min_size(self.sheet(index).min + self.text_offset, self.text_size)
    }

    fn sheet_left(self, x: f32) -> f32 {
        if self.columns > 1 && x >= self.sheet(1).left() - PAGE_INSET / 2.0 {
            self.sheet(1).left()
        } else {
            self.sheet(0).left()
        }
    }

    fn sheet_index(self, x: f32, y: f32) -> usize {
        let column = usize::from(self.sheet_left(x) > self.sheet(0).left());
        let row = ((y - PAGE_INSET + self.gap / 2.0) / (self.page.y + self.gap))
            .floor()
            .max(0.0) as usize;
        row * self.columns + column
    }

    fn paginate(
        self,
        galley: &mut Galley,
        text: &str,
        rich: Option<&scribbler::rich_text::RichText>,
        protected: bool,
        slots: &mut [&mut crate::rich_view::inline_tables::Slot],
    ) -> usize {
        use scribbler::print::keep_with_next::{Line, page_end};

        let mut authored = text.char_indices();
        let mut start = 0;
        let mut paragraph_start = true;
        let mut break_before = false;
        let mut lines = Vec::with_capacity(galley.rows.len() + slots.len());
        let mut rows = Vec::with_capacity(lines.capacity());
        let mut next_slot = 0;
        for row_index in 0..=galley.rows.len() {
            while let Some(slot) = slots.get(next_slot).filter(|slot| slot.row == row_index) {
                lines.push(Line {
                    height: f64::from(slot.height),
                    paragraph_start: true,
                    keep: Default::default(),
                    break_before: std::mem::take(&mut break_before),
                });
                rows.push(Err(next_slot));
                next_slot += 1;
            }
            let Some(row) = galley.rows.get(row_index) else {
                break;
            };
            let keep = rich
                .filter(|_| paragraph_start)
                .and_then(|rich| rich.paragraph_style_at(start))
                .map_or(Default::default(), |style| style.keep_with_next);
            lines.push(Line {
                height: f64::from(row.size.y),
                paragraph_start,
                keep,
                break_before,
            });
            rows.push(Ok(row_index));
            let separator = row
                .char_count_including_newline()
                .checked_sub(1)
                .and_then(|index| authored.nth(index));
            start = separator.map_or(start, |(at, ch)| at + ch.len_utf8());
            break_before = row.ends_with_newline && separator.is_some_and(|(_, ch)| ch == '\u{c}');
            paragraph_start = row.ends_with_newline
                && !separator.is_some_and(|(at, _)| {
                    rich.is_some_and(|rich| rich.soft_breaks().binary_search(&at).is_ok())
                });
        }
        let mut page = 0;
        let mut offset = 0;
        let mut bounds = Rect::NOTHING;
        while offset < lines.len() {
            let end = offset + page_end(&lines[offset..], f64::from(self.text_size.y), protected);
            let mut height = 0.0;
            for &entry in &rows[offset..end] {
                let origin = self.text_area(page).min;
                match entry {
                    Ok(index) => {
                        let row = &mut galley.rows[index];
                        row.pos = origin + vec2(row.pos.x, height);
                        height += row.size.y;
                        bounds = bounds.union(row.visuals.mesh_bounds.translate(row.pos.to_vec2()));
                    }
                    Err(index) => {
                        slots[index].pos = origin + vec2(0.0, height);
                        slots[index].width = self.text_size.x;
                        height += slots[index].height;
                    }
                }
            }
            offset = end;
            if height > self.text_size.y && rows[offset - 1].is_err() {
                // An oversized grid stays editable as a single block. Reserve
                // enough sheet rows to keep later manuscript text out of it.
                let occupied_rows = (height / (self.page.y + self.gap)).ceil() as usize;
                let first_unoccupied = (page / self.columns + occupied_rows) * self.columns;
                page = first_unoccupied - usize::from(offset == lines.len());
            } else {
                page += usize::from(offset < lines.len());
            }
        }
        galley.mesh_bounds = bounds;
        galley.rect = Rect::from_min_max(
            Pos2::ZERO,
            pos2(self.canvas_width, self.sheet(page).bottom() + PAGE_INSET),
        );
        page + 1
    }
}

pub(super) struct Canvas<'a> {
    view: View<'a>,
    geometry: Geometry,
    viewport: Rect,
    total: Cell<usize>,
}

impl Canvas<'_> {
    pub fn text_width(&self) -> f32 {
        self.geometry.text_size.x
    }

    #[cfg(test)]
    fn layout(
        &self,
        ui: &Ui,
        job: LayoutJob,
        authored: &str,
        rich: Option<&scribbler::rich_text::RichText>,
    ) -> Arc<Galley> {
        let mut galley = self.layout_job(ui, job);
        self.paginate(Arc::make_mut(&mut galley), authored, rich, &mut []);
        galley
    }

    pub(super) fn layout_job(&self, ui: &Ui, mut job: LayoutJob) -> Arc<Galley> {
        // Form feed occupies one character and one byte, as does the temporary newline.
        job.text = job.text.replace(MANUSCRIPT_PAGE_BREAK, "\n");
        job.wrap.max_width = self.text_width();
        crate::editor_zoom::scale_job(&mut job, self.scale());
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    }

    pub(super) fn paginate(
        &self,
        galley: &mut Galley,
        authored: &str,
        rich: Option<&scribbler::rich_text::RichText>,
        slots: &mut [&mut crate::rich_view::inline_tables::Slot],
    ) {
        self.total.set(self.geometry.paginate(
            galley,
            authored,
            rich,
            self.view.paper.widow_orphan_protection,
            slots,
        ));
    }

    pub fn scale(&self) -> f32 {
        self.geometry.scale
    }

    /// Galley rows are in reading order. Preserve the column relative to the
    /// sheet when native vertical movement crosses between facing pages.
    pub fn prepare(&self, ui: &Ui, id: Id, text: &str) -> (TextCursorState, bool) {
        let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
        let Some(mut range) = state.cursor.char_range() else {
            return (state.cursor, false);
        };
        if self.geometry.columns == 1
            || !ui.memory(|memory| memory.has_focus(id))
            || !ui
                .input(|input| input.key_pressed(Key::ArrowUp) || input.key_pressed(Key::ArrowDown))
        {
            return (state.cursor, false);
        }
        let Some((geometry, galley)) = ui
            .data(|data| data.get_temp::<(Geometry, Arc<Galley>)>(id.with("galley")))
            .filter(|(geometry, galley)| {
                *geometry == self.geometry
                    && galley.text().chars().eq(text.chars().map(|character| {
                        if character == '\u{c}' {
                            '\n'
                        } else {
                            character
                        }
                    }))
            })
        else {
            return (state.cursor, false);
        };

        let changed = ui.input_mut(|input| {
            let mut changed = false;
            let mut earlier_input = false;
            input.events.retain(|event| {
                let Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    ..
                } = event
                else {
                    earlier_input |= matches!(event, Event::Text(_) | Event::Paste(_) | Event::Cut);
                    return true;
                };
                if earlier_input
                    || modifiers.alt
                    || modifiers.ctrl
                    || modifiers.command
                    || !matches!(key, Key::ArrowUp | Key::ArrowDown)
                {
                    earlier_input = true;
                    return true;
                }
                let row = galley.layout_from_cursor(range.primary).row;
                let next = match key {
                    Key::ArrowUp => row.checked_sub(1),
                    _ => Some(row + 1),
                };
                let offset = next
                    .and_then(|next| galley.rows.get(next))
                    .map_or(0.0, |next| {
                        geometry.sheet_left(next.pos.x)
                            - geometry.sheet_left(galley.rows[row].pos.x)
                    });
                let h_pos = range
                    .h_pos
                    .unwrap_or_else(|| galley.pos_from_cursor(range.primary).center().x);
                let move_cursor = if *key == Key::ArrowUp {
                    Galley::cursor_up_one_row
                } else {
                    Galley::cursor_down_one_row
                };
                (range.primary, range.h_pos) =
                    move_cursor(&galley, &range.primary, Some(h_pos + offset));
                if !modifiers.shift {
                    range.secondary = range.primary;
                }
                changed = true;
                false
            });
            changed
        });
        if changed {
            state.cursor.set_char_range(Some(range));
            state.clone().store(ui.ctx(), id);
        }
        (state.cursor, changed)
    }

    pub fn finish(
        &self,
        ui: &mut Ui,
        id: Id,
        output: &mut egui::text_edit::TextEditOutput,
        background: egui::layers::ShapeIdx,
        (mut selection, moved): (TextCursorState, bool),
    ) {
        let origin = output.galley_pos.to_vec2();
        let total = self.total.get();
        let mut shapes = Vec::new();
        let (paper, _) = self
            .view
            .surface
            .colors(self.view.preferences, ui.visuals());
        let mut first = None;
        let mut last = 0;
        let canvas_viewport = self.viewport.translate(-origin);
        let first_row = ((canvas_viewport.top() - PAGE_INSET - self.geometry.gap)
            / (self.geometry.page.y + self.geometry.gap))
            .floor()
            .max(0.0) as usize;
        let last_row = ((canvas_viewport.bottom() - PAGE_INSET)
            / (self.geometry.page.y + self.geometry.gap))
            .floor()
            .max(0.0) as usize;
        for index in first_row.saturating_mul(self.geometry.columns)
            ..total.min(
                last_row
                    .saturating_add(1)
                    .saturating_mul(self.geometry.columns),
            )
        {
            let sheet = self.geometry.sheet(index).translate(origin);
            let visible = sheet.intersect(self.viewport);
            if visible.width() <= 0.0 || visible.height() <= 0.0 {
                continue;
            }
            first.get_or_insert(index);
            last = index;
            if self.view.preferences.shadow && self.geometry.gap > 0.0 {
                shapes.push(Shape::rect_filled(
                    Rect::from_min_max(
                        sheet.min,
                        sheet.max + vec2(3.0, self.geometry.gap.min(4.0)),
                    ),
                    0.0,
                    Color32::from_black_alpha(100),
                ));
            }
            shapes.push(Shape::rect_filled(sheet, 0.0, paper));
            if self.view.preferences.margin_guides {
                shapes.push(Shape::rect_stroke(
                    self.geometry.text_area(index).translate(origin),
                    0.0,
                    Stroke::new(0.5_f32, ui.visuals().weak_text_color()),
                    StrokeKind::Inside,
                ));
            }
        }
        ui.painter().set(background, Shape::Vec(shapes));
        let previous = ui
            .data(|data| data.get_temp::<Status>(id))
            .unwrap_or_default();
        let first = first.unwrap_or((first_row * self.geometry.columns).min(total - 1));
        let status = Status {
            first,
            last: last.max(first),
            total,
            columns: self.geometry.columns,
        };
        ui.data_mut(|data| data.insert_temp(id, status));
        if (previous.first, previous.last, previous.total)
            != (status.first, status.last, status.total)
        {
            ui.ctx().request_repaint();
        }

        if self.geometry.columns > 1 {
            ui.data_mut(|data| {
                data.insert_temp(id.with("galley"), (self.geometry, output.galley.clone()));
            });
            if let Some(pointer) = output.response.interact_pointer_pos() {
                let cursor = self.cursor_at(&output.galley, pointer - output.galley_pos);
                let dragged = ui.is_being_dragged(id);
                if selection.pointer_interaction(
                    ui,
                    &output.response,
                    cursor,
                    &output.galley,
                    dragged,
                ) {
                    output.cursor_range = selection.char_range();
                    output.state.cursor = selection;
                    output.state.clone().store(ui.ctx(), id);
                    ui.ctx().request_repaint();
                }
            }
        } else {
            ui.data_mut(|data| data.remove::<(Geometry, Arc<Galley>)>(id.with("galley")));
        }
        if moved && let Some(range) = output.cursor_range {
            let caret = output
                .galley
                .pos_from_cursor(range.primary)
                .translate(origin);
            ui.scroll_to_rect(caret, None);
        }
    }

    fn cursor_at(&self, galley: &Galley, pos: Vec2) -> CCursor {
        let target = self.geometry.sheet_index(pos.x, pos.y);
        let mut index = 0;
        let mut closest = (f32::INFINITY, CCursor::default());
        for row in &galley.rows {
            let matches_sheet = self.geometry.sheet_index(row.pos.x, row.pos.y) == target;
            let distance = if pos.y < row.min_y() {
                row.min_y() - pos.y
            } else {
                (pos.y - row.max_y()).max(0.0)
            } + if matches_sheet {
                0.0
            } else {
                self.geometry.page.y
            };

            if distance < closest.0 {
                let (glyph, prefer_next_row) = row.char_at_with_affinity(pos.x - row.pos.x);
                closest = (
                    distance,
                    CCursor {
                        index: index + glyph,
                        prefer_next_row,
                    },
                );
            }
            index += row.char_count_including_newline();
        }
        closest.1
    }
}

#[cfg(target_os = "macos")]
pub(super) fn window_zoom_width(ctx: &egui::Context, id: Id) -> Option<f64> {
    let width = ctx.data(|data| data.get_temp::<f32>(id.with("scaled paper width")))?;
    (width.is_finite() && width > 0.0).then(|| f64::from(width * ctx.zoom_factor()) + 80.0)
}

pub(super) fn draw(ui: &mut Ui, id: Id, view: View<'_>, body: impl FnOnce(&mut Ui, &Canvas<'_>)) {
    let zoom = match crate::editor_zoom::configured(ui, id) {
        Some((scale, crate::editor_zoom::Mode::Scale)) => Zoom::Scale(scale),
        Some((_, crate::editor_zoom::Mode::Width)) => Zoom::Width,
        Some((_, crate::editor_zoom::Mode::Page)) => Zoom::Page,
        None => Zoom::Actual,
    };
    let available = ui.available_size();
    let viewport = vec2(available.x.max(24.0), available.y.max(24.0));
    let geometry = Geometry::new(view, viewport, zoom);
    let (_, surrounding) = view.surface.colors(view.preferences, ui.visuals());
    ui.painter()
        .rect_filled(ui.available_rect_before_wrap(), 0.0, surrounding);
    ui.data_mut(|data| data.insert_temp(id.with("fit magnification"), geometry.scale * 100.0));
    #[cfg(target_os = "macos")]
    ui.data_mut(|data| data.insert_temp(id.with("scaled paper width"), geometry.page.x));
    let navigation = ui.data_mut(|data| data.remove_temp::<usize>(id.with("navigate")));
    let mut scroll = egui::ScrollArea::both()
        .id_salt(id.with("virtual pages"))
        .auto_shrink([false, false]);
    if let Some(target) = navigation {
        scroll =
            scroll.vertical_scroll_offset((geometry.sheet(target).top() - PAGE_INSET).max(0.0));
    }
    scroll.show_viewport(ui, |ui, viewport| {
        let viewport = viewport
            .translate(ui.max_rect().min.to_vec2())
            .intersect(ui.clip_rect());
        let canvas = Canvas {
            view,
            geometry,
            viewport,
            total: Cell::new(1),
        };
        ui.set_width(geometry.canvas_width);
        body(ui, &canvas);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::egui::{Context, FontId, Modifiers, PointerButton, RawInput, TextEdit};
    use scribbler::print::PageMargins;

    const MANUSCRIPT: &str = "abcde\nvwxyz\u{c}ABCDE\nVWXYZ\u{c}\u{c}";

    struct Editor {
        context: Context,
        body: Id,
        text: String,
        positions: Vec<Pos2>,
        viewport: Vec2,
        paper: PageLayout,
    }

    impl Editor {
        fn new(text: &str) -> Self {
            Self {
                context: Context::default(),
                body: Id::new("page editor test"),
                text: text.into(),
                positions: Vec::new(),
                viewport: vec2(1350.0, 1000.0),
                paper: PageLayout::default(),
            }
        }

        fn frame(&mut self, events: Vec<Event>, time: f64) {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.viewport)),
                time: Some(time),
                modifiers: events
                    .iter()
                    .find_map(|event| match event {
                        Event::Key { modifiers, .. } | Event::PointerButton { modifiers, .. } => {
                            Some(*modifiers)
                        }
                        _ => None,
                    })
                    .unwrap_or_default(),
                events,
                ..Default::default()
            };
            let _ = self.context.run_ui(input, |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    let preferences = PageViewPreferences::default();
                    let choice = PageViewChoice {
                        enabled: true,
                        facing: true,
                    };
                    let view = View {
                        choice,
                        paper: &self.paper,
                        preferences: &preferences,
                        surface: Surface::Editor,
                    };
                    footer(ui, self.body, &self.text, &preferences, true, |_| {});
                    draw(ui, self.body, view, |ui, canvas| {
                        let background = ui.painter().add(Shape::Noop);
                        let selection = canvas.prepare(ui, self.body, &self.text);
                        let mut output = TextEdit::multiline(&mut self.text)
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::ZERO)
                            .desired_width(f32::INFINITY)
                            .id(self.body)
                            .layouter(&mut |ui, buffer, _| {
                                let text = buffer.as_str();
                                canvas.layout(
                                    ui,
                                    LayoutJob::simple(
                                        text.into(),
                                        FontId::monospace(16.0),
                                        Color32::BLACK,
                                        canvas.text_width(),
                                    ),
                                    text,
                                    None,
                                )
                            })
                            .show(ui);
                        canvas.finish(ui, self.body, &mut output, background, selection);
                        self.positions = (0..=self.text.chars().count())
                            .map(|index| {
                                output.galley_pos
                                    + output
                                        .galley
                                        .pos_from_cursor(CCursor::new(index))
                                        .center()
                                        .to_vec2()
                            })
                            .collect();
                    });
                });
            });
        }

        fn focus_at(&self, index: usize) {
            let mut state = TextEditState::load(&self.context, self.body).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(CCursor::new(index))));
            state.store(&self.context, self.body);
            self.context
                .memory_mut(|memory| memory.request_focus(self.body));
        }

        fn selection(&self) -> std::ops::Range<usize> {
            TextEditState::load(&self.context, self.body)
                .unwrap()
                .cursor
                .char_range()
                .unwrap()
                .as_sorted_char_range()
        }

        fn status(&self) -> Status {
            self.context.data(|data| data.get_temp(self.body).unwrap())
        }

        fn pointer(&mut self, index: usize, pressed: bool, time: f64) {
            let position = self.positions[index];
            self.frame(
                vec![
                    Event::PointerMoved(position),
                    Event::PointerButton {
                        pos: position,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
                time,
            );
        }
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    const ASYMMETRIC: PageMargins = PageMargins {
        top: 48,
        right: 72,
        bottom: 96,
        left: 36,
    };

    #[test]
    fn skn_t01_to_t05_page_view_uses_wrapped_rows_and_explicit_breaks() {
        use scribbler::rich_text::{ParagraphFormat, ParagraphKeep, ParagraphKeep::*, RichText};

        let words: Vec<_> = (1..=10)
            .map(|index| format!("Line{index:02}Witness"))
            .collect();
        type PaginationCase<'a> = (&'a [(usize, ParagraphKeep, bool)], bool, &'a [usize]);
        let cases: &[PaginationCase<'_>] = &[
            (
                &[(5, Off, false), (1, Atomic, false), (3, Off, false)],
                false,
                &[5, 4],
            ),
            (
                &[(5, Off, false), (1, Off, false), (3, Off, false)],
                false,
                &[6, 3],
            ),
            (
                &[(4, Off, false), (1, Atomic, false), (3, Off, false)],
                false,
                &[6, 2],
            ),
            (
                &[(4, Off, false), (1, Atomic, false), (3, Off, false)],
                true,
                &[4, 4],
            ),
            (
                &[(3, Off, false), (1, Atomic, false), (3, Off, false)],
                true,
                &[3, 4],
            ),
            (
                &[
                    (4, Off, false),
                    (1, Atomic, false),
                    (1, Atomic, false),
                    (1, Off, false),
                ],
                false,
                &[4, 3],
            ),
            (
                &[(3, Off, false), (4, Atomic, false), (1, Off, false)],
                false,
                &[3, 5],
            ),
            (
                &[(3, Off, false), (4, Splittable, false), (1, Off, false)],
                false,
                &[6, 2],
            ),
            (
                &[(3, Off, false), (4, Splittable, false), (1, Off, false)],
                true,
                &[5, 3],
            ),
            (
                &[(1, Off, false), (8, Atomic, false), (1, Off, false)],
                false,
                &[6, 4],
            ),
            (
                &[
                    (5, Off, false),
                    (1, Atomic, false),
                    (1, Off, true),
                    (1, Atomic, false),
                ],
                false,
                &[6, 2],
            ),
        ];
        let context = Context::default();
        let _ = context.run_ui(RawInput::default(), |ui| {
            let font = FontId::monospace(12.0);
            let width = 126.0;
            let sample = ui.fonts_mut(|fonts| {
                fonts.layout_job(LayoutJob::simple(
                    words[0].clone(),
                    font.clone(),
                    Color32::BLACK,
                    width,
                ))
            });
            let height = sample.rows[0].size.y * 6.5;
            for &(groups, protection, expected) in cases {
                let mut text = String::new();
                let mut rich = RichText::default();
                let mut written = 0;
                for &(count, keep, page_break) in groups {
                    if written > 0 {
                        text.push(if page_break { '\u{c}' } else { '\n' });
                    }
                    rich.apply_paragraph_style(
                        text.len(),
                        ParagraphFormat {
                            keep_with_next: keep,
                            ..Default::default()
                        },
                    );
                    text.push_str(&words[written..written + count].join(" "));
                    written += count;
                }
                let paper = PageLayout {
                    paper_size_millipoints: Some([146_000, ((height + 20.0) * 1000.0) as u32]),
                    margins: Some(PageMargins::uniform(10)),
                    widow_orphan_protection: protection,
                    ..Default::default()
                };
                let preferences = PageViewPreferences::default();
                let view = View {
                    choice: PageViewChoice {
                        enabled: true,
                        facing: false,
                    },
                    paper: &paper,
                    preferences: &preferences,
                    surface: Surface::Editor,
                };
                let geometry = Geometry::new(view, vec2(600.0, 600.0), Zoom::Actual);
                let canvas = Canvas {
                    view,
                    geometry,
                    viewport: ui.max_rect(),
                    total: Cell::new(1),
                };
                let galley = canvas.layout(
                    ui,
                    LayoutJob::simple(text.clone(), font.clone(), Color32::BLACK, width),
                    &text,
                    Some(&rich),
                );
                assert_eq!(galley.rows.len(), written);
                let mut pages = vec![0; canvas.total.get()];
                for row in &galley.rows {
                    pages[geometry.sheet_index(row.pos.x, row.pos.y)] += 1;
                }
                assert_eq!(pages, expected, "{groups:?}, protection={protection}");
            }
        });
    }

    #[test]
    fn page_view_margins_a01_text_area_and_guides() {
        let line = "a word ".repeat(7);
        let manuscript = format!("{}\u{c}Last page", format!("{line}\n").repeat(400));
        let mut editor = Editor::new(&manuscript);
        editor.paper.margins = Some(ASYMMETRIC);
        editor.viewport.x = 900.0;
        let preferences = PageViewPreferences::default();
        let geometry = |paper: &PageLayout| {
            Geometry::new(
                View {
                    choice: PageViewChoice::default(),
                    paper,
                    preferences: &preferences,
                    surface: Surface::Editor,
                },
                vec2(900.0, 1000.0),
                Zoom::Actual,
            )
        };
        let start = geometry(&editor.paper).text_area(0);
        assert_eq!(start.size(), vec2(504.0, 648.0));
        editor.frame(vec![], 0.0);
        let original_pages = editor.status().total;
        let first_character = editor.positions[0];
        let sample = 45;
        let original_line_y = editor.positions[sample].y;

        editor.paper.margins.as_mut().unwrap().right = 144;
        let narrowed = geometry(&editor.paper).text_area(0);
        assert_eq!(narrowed.min, start.min);
        assert_eq!(narrowed.size(), vec2(432.0, 648.0));
        editor.frame(vec![], 0.1);
        assert_eq!(editor.positions[0], first_character);
        assert!(editor.positions[sample].y > original_line_y);

        editor.paper.margins.as_mut().unwrap().right = ASYMMETRIC.right;
        editor.paper.margins.as_mut().unwrap().bottom = 144;
        let shortened = geometry(&editor.paper).text_area(0);
        assert_eq!(shortened.min, start.min);
        assert_eq!(shortened.size(), vec2(504.0, 600.0));
        editor.frame(vec![], 0.2);
        assert!(editor.status().total > original_pages);
        let line_height = editor.positions[line.len() + 1].y - first_character.y;
        let boundary = editor
            .positions
            .windows(2)
            .position(|pair| pair[1].y - pair[0].y > line_height * 2.0)
            .unwrap()
            + 1;
        let index = boundary - 1;
        editor.focus_at(index);
        editor.frame(vec![Event::Text("Edited".into())], 0.3);
        let mut expected = manuscript;
        expected.insert_str(index, "Edited");
        assert_eq!(editor.text, expected);
        assert_eq!(editor.text.matches(MANUSCRIPT_PAGE_BREAK).count(), 1);
    }

    #[test]
    fn page_view_margins_a02_facing_pages_keep_physical_edges() {
        let (mut workspace, document) = appearance_workspace();
        let context = Context::default();
        let color = [186, 218, 127];
        workspace.project.direct_page_layout.margins = Some(ASYMMETRIC);
        workspace.preferences.page_view.paper_color = Some(color);
        workspace.preferences.page_view.margin_guides = true;
        workspace.preferences.page_view.shadow = false;
        for scale in [1.0, 0.75] {
            workspace.project.editor_magnification.panes[0] = Some((scale * 10_000.0) as u32);
            for facing in [false, true] {
                workspace.set_page_choice(
                    false,
                    PageViewChoice {
                        enabled: true,
                        facing,
                    },
                );
                let shapes =
                    appearance_frame(&context, |ui| workspace.edit_text_item(ui, document, false));
                let sheets = filled(&shapes, color);
                assert_eq!(sheets.len(), 4);
                assert_eq!(sheets[0].top() == sheets[1].top(), facing);
                for sheet in sheets {
                    assert_eq!(sheet.size(), vec2(612.0, 792.0) * scale);
                    let guide = Rect::from_min_max(
                        sheet.min + vec2(36.0, 48.0) * scale,
                        sheet.max - vec2(72.0, 96.0) * scale,
                    );
                    assert!(
                        shapes
                            .iter()
                            .any(|shape| { shape.stroke.width == 0.5 && shape.rect == guide }),
                        "guide missing for sheet {sheet:?} at {scale}"
                    );
                }
            }
        }
        assert_eq!(
            &workspace.project.get(document).unwrap().text,
            APPEARANCE_TEXT
        );
    }

    #[test]
    fn facing_pages_preserve_editing_and_consecutive_breaks() {
        let mut editor = Editor::new(MANUSCRIPT);
        editor.frame(Vec::new(), 0.0);
        editor.frame(Vec::new(), 0.1);
        assert_eq!(editor.status().total, 4);
        assert_eq!(editor.status().columns, 2);
        assert!(editor.positions[12].x > editor.positions[6].x);
        assert!(editor.positions[12].y < editor.positions[6].y);

        editor.focus_at(8);
        editor.frame(vec![key(Key::ArrowDown, Modifiers::NONE)], 0.2);
        assert_eq!(editor.selection(), 14..14);
        editor.frame(vec![key(Key::ArrowUp, Modifiers::NONE)], 0.3);
        assert_eq!(editor.selection(), 8..8);

        editor.pointer(13, true, 0.4);
        editor.pointer(13, false, 0.5);
        assert_eq!(editor.selection(), 13..13);
        editor.pointer(13, true, 1.0);
        editor.frame(vec![Event::PointerMoved(editor.positions[16])], 1.1);
        editor.pointer(16, false, 1.2);
        assert_eq!(editor.selection(), 13..16);

        editor.focus_at(14);
        editor.frame(vec![Event::Text("!".into())], 1.3);
        assert_eq!(editor.text, "abcde\nvwxyz\u{c}AB!CDE\nVWXYZ\u{c}\u{c}");
        editor.frame(Vec::new(), 2.0);
        editor.frame(vec![key(Key::Z, Modifiers::COMMAND)], 2.1);
        assert_eq!(editor.text, MANUSCRIPT);
        editor.frame(
            vec![key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT)],
            2.2,
        );
        assert_eq!(editor.text, "abcde\nvwxyz\u{c}AB!CDE\nVWXYZ\u{c}\u{c}");
        editor.frame(vec![key(Key::Tab, Modifiers::NONE)], 2.3);
        assert_eq!(editor.text, "abcde\nvwxyz\u{c}AB!CDE\nVWXYZ\u{c}\u{c}");

        editor.viewport.x = 850.0;
        editor.frame(Vec::new(), 2.4);
        assert_eq!(editor.status().columns, 1);
        editor.viewport.x = 1350.0;
        editor.frame(Vec::new(), 2.5);
        assert_eq!(editor.status().columns, 2);
    }

    #[test]
    fn automatic_overflow_and_status_update_after_editing_and_navigation() {
        let mut editor = Editor::new(&"line\n".repeat(125));
        editor.viewport.y = 650.0;
        editor.frame(Vec::new(), 0.0);
        editor.frame(Vec::new(), 0.1);
        let status = editor.status();
        assert!(status.total > 2);
        assert_eq!((status.first, status.last), (0, 1));

        editor
            .context
            .data_mut(|data| data.insert_temp(editor.body.with("navigate"), 2_usize));
        editor.frame(Vec::new(), 0.2);
        assert_eq!(editor.status().first, 2);

        editor.focus_at(0);
        editor.frame(
            vec![
                key(Key::A, Modifiers::COMMAND),
                Event::Text("only one page".into()),
            ],
            0.3,
        );
        assert_eq!(editor.text, "only one page");
        editor.frame(Vec::new(), 0.4);
        assert_eq!(editor.status().total, 1);
    }

    #[test]
    fn separate_pane_choices_and_split_restore_from_saved_project() {
        use super::super::{FocusView, Workspace};
        use scribbler::project::{Item, Kind};
        use uuid::Uuid;

        let path = std::env::temp_dir().join(format!("page-view-{}.scbr", Uuid::new_v4()));
        let mut editor = Workspace::blank();
        let first = editor.selected.unwrap();
        let second = editor
            .project
            .add_relative(Item::new("Second", Kind::Text), Some(first))
            .unwrap();
        editor.project.write(&path).unwrap();
        editor.path = Some(path.clone());
        editor.saved = editor.project.clone();
        editor.secondary = Some(second);
        editor.stacked = true;

        let primary = PageViewChoice {
            enabled: true,
            facing: false,
        };
        let secondary = PageViewChoice {
            enabled: false,
            facing: true,
        };
        editor.set_page_choice(false, primary);
        editor.set_page_choice(true, secondary);
        editor.focus = Some(FocusView {
            previous_fullscreen: false,
            paper_width: 700.0,
            dim: 0.65,
        });
        assert!(!editor.page_choice(false).enabled);
        editor.set_page_choice(
            false,
            PageViewChoice {
                enabled: true,
                facing: true,
            },
        );
        editor.focus = None;
        assert_eq!(editor.page_choice(false), primary);
        assert_eq!(editor.page_choice(true), secondary);

        assert!(editor.save(false), "{:?}", editor.problem);
        let saved = Project::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let mut reopened = Workspace::blank();
        reopened.load(saved, path);
        assert_eq!(reopened.selected, Some(first));
        assert_eq!(reopened.secondary, Some(second));
        assert!(reopened.stacked);
        assert_eq!(reopened.page_choice(false), primary);
        assert_eq!(reopened.page_choice(true), secondary);
    }

    const APPEARANCE_TEXT: &str = "One\u{c}Two\u{c}Three\u{c}Four";

    fn appearance_frame(
        context: &Context,
        mut render: impl FnMut(&mut Ui),
    ) -> Vec<egui::epaint::RectShape> {
        fn collect(shape: Shape, rects: &mut Vec<egui::epaint::RectShape>) {
            match shape {
                Shape::Rect(rect) => rects.push(rect),
                Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, rects);
                    }
                }
                _ => {}
            }
        }
        let output = context.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 4000.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| render(ui));
            },
        );
        let mut result = Vec::new();
        for shape in output.shapes {
            collect(shape.shape, &mut result);
        }
        result
    }

    fn appearance_workspace() -> (crate::Workspace, uuid::Uuid) {
        let mut workspace = crate::Workspace::blank();
        let document = workspace.selected.unwrap();
        workspace.project.get_mut(document).unwrap().text = APPEARANCE_TEXT.into();
        (workspace, document)
    }

    fn filled(rects: &[egui::epaint::RectShape], color: [u8; 3]) -> Vec<Rect> {
        rects
            .iter()
            .filter(|shape| shape.fill == rgb(color))
            .map(|shape| shape.rect)
            .collect()
    }

    #[test]
    fn pva_t01_main_paper_surroundings_and_fixed_width() {
        let (mut workspace, document) = appearance_workspace();
        let ctx = Context::default();
        workspace.apply_appearance(&ctx);
        let (paper, surround, fixed) = ([218, 181, 111], [29, 72, 128], [104, 30, 71]);
        for secondary in [false, true] {
            workspace.set_page_choice(
                secondary,
                PageViewChoice {
                    enabled: true,
                    facing: false,
                },
            );
        }
        workspace.preferences.page_view.background = Some(surround);
        let first = appearance_frame(&ctx, |ui| workspace.edit_text_item(ui, document, false));
        assert_eq!(filled(&first, surround).len(), 1);
        assert_eq!(
            filled(&first, [255; 3])
                .iter()
                .filter(|rect| rect.size() == vec2(612.0, 792.0))
                .count(),
            4
        );

        workspace.preferences.page_view.paper_color = Some(paper);
        workspace.preferences.page_view.fixed_width_background = Some(fixed);
        for secondary in [false, true] {
            let shapes =
                appearance_frame(&ctx, |ui| workspace.edit_text_item(ui, document, secondary));
            let sheets = filled(&shapes, paper);
            assert_eq!(sheets.len(), 4);
            let exposed = filled(&shapes, surround)[0];
            for sheet in sheets {
                assert_eq!(sheet.size(), vec2(612.0, 792.0));
                assert!(
                    exposed.contains_rect(sheet),
                    "{exposed:?} does not contain {sheet:?}"
                );
                assert!(exposed.left() < sheet.left());
                assert!(!sheet.contains(exposed.left_center()));
            }
            assert!(filled(&shapes, fixed).is_empty());
        }

        workspace.focus = Some(crate::FocusView {
            previous_fullscreen: false,
            paper_width: 700.0,
            dim: 0.65,
        });
        workspace.selected = Some(document);
        let output = appearance_frame(&ctx, |ui| workspace.focus_view(ui));
        assert_eq!(filled(&output, fixed).len(), 1);
        assert!(filled(&output, paper).is_empty());
        assert!(filled(&output, surround).is_empty());
        assert_eq!(
            workspace.project.get(document).unwrap().text,
            APPEARANCE_TEXT
        );
    }

    #[test]
    fn pva_t02_reference_colors_and_preference_reload() {
        use scribbler::preferences::Preferences;
        let (mut workspace, document) = appearance_workspace();
        let ctx = Context::default();
        workspace.apply_appearance(&ctx);
        let main = [209, 188, 90];
        let (paper, surround) = ([153, 218, 190], [68, 31, 149]);
        let choice = PageViewChoice {
            enabled: true,
            facing: false,
        };
        let panels = [
            Id::new("reference one"),
            Id::new("reference two"),
            Id::new("reference three"),
        ];
        let reference = |workspace: &mut crate::Workspace, ctx: &Context, body| {
            appearance_frame(ctx, |ui| {
                workspace.draw_reference_body(
                    ui,
                    document,
                    body,
                    false,
                    false,
                    crate::ReferenceBodyView::QuickReference(choice, &mut false),
                )
            })
        };
        for panel in &panels[..2] {
            let default = reference(&mut workspace, &ctx, *panel);
            assert_eq!(filled(&default, [91; 3]).len(), 1);
            assert_eq!(
                filled(&default, [255; 3])
                    .iter()
                    .filter(|rect| rect.size() == vec2(612.0, 792.0))
                    .count(),
                4
            );
        }
        workspace.preferences.page_view.paper_color = Some(main);
        workspace.preferences.page_view.reference_paper_color = Some(paper);
        workspace.preferences.page_view.reference_background = Some(surround);
        workspace.preferences.page_view.centered = false;
        workspace.preferences.page_view.margin_guides = true;
        workspace.preferences.page_view.shadow = false;
        workspace.preferences.page_view.spacing = 16;
        let check = |workspace: &mut crate::Workspace, ctx: &Context, panel| {
            let shapes = reference(workspace, ctx, panel);
            assert_eq!(filled(&shapes, paper).len(), 4);
            assert_eq!(filled(&shapes, surround).len(), 1);
            assert!(filled(&shapes, main).is_empty());
        };
        for panel in panels {
            check(&mut workspace, &ctx, panel);
        }
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!(".page-appearance-test-{}", uuid::Uuid::new_v4()));
        let settings = root.join("preferences.json");
        let project_file = root.join("Test.scbr");
        workspace.preferences.write(&settings).unwrap();
        workspace.project.write(&project_file).unwrap();
        for reopened in [false, true] {
            if reopened {
                let mut relaunched = crate::Workspace::blank();
                relaunched.preferences = Preferences::read(&settings).unwrap();
                assert_eq!(
                    relaunched.preferences.page_view,
                    workspace.preferences.page_view
                );
                workspace = relaunched;
            }
            workspace.load(Project::read(&project_file).unwrap(), project_file.clone());
            let context = Context::default();
            workspace.apply_appearance(&context);
            check(&mut workspace, &context, panels[0]);
            workspace.set_page_choice(false, choice);
            let shapes =
                appearance_frame(&context, |ui| workspace.edit_text_item(ui, document, false));
            assert_eq!(filled(&shapes, main).len(), 4);
            assert!(filled(&shapes, paper).is_empty());
        }
        std::fs::remove_dir_all(root).unwrap();

        let old: Preferences =
            serde_json::from_str(r#"{"page_view":{"background":[5,6,7],"spacing":33}}"#).unwrap();
        assert_eq!(old.page_view.background, Some([5, 6, 7]));
        assert_eq!(old.page_view.spacing, 33);
        assert_eq!(old.page_view.reference_background, None);
        assert_eq!(old.page_view.paper_color, None);
    }

    #[test]
    fn pva_t03_alignment_guides_and_pagination() {
        let (mut workspace, document) = appearance_workspace();
        let ctx = Context::default();
        let preferences = &mut workspace.preferences.page_view;
        let paper = [186, 218, 127];
        preferences.paper_color = Some(paper);
        preferences.shadow = false;
        workspace.project.direct_page_layout.margin_points = 91;
        let layout = workspace.project.direct_page_layout.clone();
        #[cfg(target_os = "macos")]
        let export_before =
            scribbler::print::count_compiled_pages(APPEARANCE_TEXT, &[], &[], &layout).unwrap();

        for facing in [false, true] {
            workspace.set_page_choice(
                false,
                PageViewChoice {
                    enabled: true,
                    facing,
                },
            );
            let mut x = [0.0; 2];
            for (index, centered) in [false, true].into_iter().enumerate() {
                workspace.preferences.page_view.centered = centered;
                for guides in [false, true] {
                    workspace.preferences.page_view.margin_guides = guides;
                    let shapes =
                        appearance_frame(&ctx, |ui| workspace.edit_text_item(ui, document, false));
                    let sheets = filled(&shapes, paper);
                    assert_eq!(sheets.len(), 4);
                    assert_eq!(sheets[0].top() == sheets[1].top(), facing);
                    assert_eq!(sheets[0].size(), vec2(612.0, 792.0));
                    if !guides {
                        x[index] = sheets[0].left();
                    }
                    assert_eq!(sheets[0].left(), x[index]);
                    for sheet in sheets {
                        assert_eq!(
                            shapes.iter().any(|shape| shape.rect == sheet.shrink(91.0)
                                && shape.stroke.width == 0.5),
                            guides,
                        );
                    }
                }
            }
            assert!(x[0] < x[1]);
        }
        assert_eq!(workspace.project.direct_page_layout, layout);
        let text = &workspace.project.get(document).unwrap().text;
        assert_eq!(text, APPEARANCE_TEXT);
        #[cfg(target_os = "macos")]
        assert_eq!(
            scribbler::print::count_compiled_pages(text, &[], &[], &layout).unwrap(),
            export_before
        );
    }

    #[test]
    fn pva_t04_spacing_shadows_and_invalid_entries() {
        let (mut workspace, document) = appearance_workspace();
        let ctx = Context::default();
        let paper = [220, 198, 123];
        let preferences = &mut workspace.preferences.page_view;
        preferences.paper_color = Some(paper);
        preferences.background = Some([43, 83, 138]);
        for facing in [false, true] {
            workspace.set_page_choice(
                false,
                PageViewChoice {
                    enabled: true,
                    facing,
                },
            );
            for spacing in [0, 1, 16] {
                workspace.preferences.page_view.spacing = spacing;
                for shadow in [false, true] {
                    workspace.preferences.page_view.shadow = shadow;
                    for guides in [false, true] {
                        workspace.preferences.page_view.margin_guides = guides;
                        let shapes = appearance_frame(&ctx, |ui| {
                            workspace.edit_text_item(ui, document, false)
                        });
                        let sheets = filled(&shapes, paper);
                        assert_eq!(sheets.len(), 4);
                        let next_row = if facing { 2 } else { 1 };
                        assert_eq!(
                            sheets[next_row].top() - sheets[0].bottom(),
                            f32::from(spacing)
                        );
                        if facing {
                            assert_eq!(sheets[1].left() - sheets[0].right(), PAGE_INSET);
                        }
                        assert_eq!(
                            shapes
                                .iter()
                                .filter(|shape| shape.fill == Color32::from_black_alpha(100))
                                .count(),
                            if shadow && spacing > 0 { 4 } else { 0 },
                        );
                        if shadow && spacing == 1 {
                            assert!(
                                shapes
                                    .iter()
                                    .any(|shape| shape.fill == Color32::from_black_alpha(100)
                                        && shape.rect.bottom() - sheets[0].bottom() == 1.0)
                            );
                        }
                        assert_eq!(
                            shapes
                                .iter()
                                .any(|shape| shape.rect == sheets[0].shrink(72.0)
                                    && shape.stroke.width == 0.5),
                            guides,
                        );
                    }
                }
            }
        }
        let preferences = &mut workspace.preferences.page_view;
        let mut spacing = preferences.spacing;
        let input_context = Context::default();
        let mut field = Id::NULL;
        let _ = input_context.run_ui(RawInput::default(), |ui| {
            field = ui.make_persistent_id("page spacing");
            spacing_option(ui, &mut spacing);
        });
        for (entry, expected, invalid) in [
            ("-1", 16, true),
            ("1.5", 16, true),
            ("", 16, true),
            ("text", 16, true),
            ("97", 16, true),
            ("1", 1, false),
            ("16", 16, false),
        ] {
            input_context.memory_mut(|memory| memory.request_focus(field));
            let mut text_state = TextEditState::load(&input_context, field).unwrap_or_default();
            text_state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    CCursor::new(0),
                    CCursor::new(spacing.to_string().len()),
                )));
            text_state.store(&input_context, field);
            let mut events = vec![key(Key::Backspace, Modifiers::NONE)];
            if !entry.is_empty() {
                events.push(Event::Text(entry.into()));
            }
            events.push(key(Key::Enter, Modifiers::NONE));
            let _ = input_context.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    spacing_option(ui, &mut spacing);
                },
            );
            assert_eq!(spacing, expected, "unexpected value after typing {entry:?}");
            assert_eq!(
                input_context.data(|data| data.get_temp::<(String, bool)>(field)),
                Some((expected.to_string(), invalid)),
                "unexpected validation state after typing {entry:?}",
            );
        }
        preferences.spacing = spacing;
        let view = View {
            choice: PageViewChoice {
                enabled: true,
                facing: true,
            },
            paper: &workspace.project.direct_page_layout,
            preferences,
            surface: Surface::Editor,
        };
        for zoom in [Zoom::Actual, Zoom::Scale(0.5)] {
            let geometry = Geometry::new(view, vec2(1600.0, 1800.0), zoom);
            assert_eq!(geometry.sheet(2).top() - geometry.sheet(0).bottom(), 16.0);
            assert_eq!(
                geometry.sheet(1).left() - geometry.sheet(0).right(),
                PAGE_INSET
            );
            assert_eq!(geometry.sheet(0).top(), PAGE_INSET);
        }
    }

    #[test]
    fn editor_magnification_a03_page_fit_uses_full_sheet_at_each_viewport() {
        let mut project = Project::new("Pages");
        project.direct_page_layout.paper = scribbler::print::Paper::Legal;
        project.direct_page_layout.margin_points = 100;
        assert_eq!(paper(&project, true), project.direct_page_layout);

        let mut compile = scribbler::compile::CompileSettings::default();
        compile.format = scribbler::compile::CompileFormat::Pdf;
        compile.page_layout.landscape = true;
        compile.page_layout.margin_points = 40;
        project.compile_settings = Some(compile.clone());
        assert_eq!(paper(&project, false), project.direct_page_layout);
        assert_eq!(paper(&project, true), compile.page_layout);
        project.last_compile_page_layout = Some(compile.page_layout.clone());
        project.compile_settings.as_mut().unwrap().format = scribbler::compile::CompileFormat::Ebook;
        assert_eq!(paper(&project, true), compile.page_layout);

        let preferences = PageViewPreferences::default();
        let view = View {
            choice: PageViewChoice::default(),
            paper: &paper(&project, true),
            preferences: &preferences,
            surface: Surface::Editor,
        };
        let available = vec2(400.0, 200.0);
        let width = Geometry::new(view, available, Zoom::Width);
        assert!((width.sheet(0).right() + PAGE_INSET - available.x).abs() < 0.01);
        assert!(width.text_offset.x > 0.0);
        let page = Geometry::new(view, available, Zoom::Page);
        assert!(page.sheet(0).right() + PAGE_INSET <= available.x + 0.01);
        assert!(page.sheet(0).bottom() + PAGE_INSET <= available.y + 0.01);
        assert!(page.scale < width.scale);

        let resized = vec2(540.0, 310.0);
        let wider_page = Geometry::new(view, resized, Zoom::Width);
        assert!((wider_page.sheet(0).right() + PAGE_INSET - resized.x).abs() < 0.01);
        let taller_page = Geometry::new(view, resized, Zoom::Page);
        assert!(taller_page.scale > page.scale);
        assert!(taller_page.sheet(0).bottom() + PAGE_INSET <= resized.y + 0.01);
    }
}
