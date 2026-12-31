use crate::{
    egui::{self, FontId, Id, Key, Modifiers, Pos2, Rect, Stroke, StrokeKind, Ui},
    rich_view,
};
use scribbler::{
    preferences::{PageViewPreferences, ScriveningsDivider as Divider, ScriveningsPreferences},
    print::PageLayout,
    project::{Item, Kind, Project},
};
use uuid::Uuid;

mod replace;

#[derive(Clone, Copy)]
pub(super) struct Section {
    pub id: Uuid,
    pub depth: u8,
}

pub(super) fn sections(group: &Item, include_group: bool) -> Vec<Section> {
    let mut result = Vec::new();
    if include_group && (group.kind != Kind::Text || has_manuscript(group)) {
        result.push(Section {
            id: group.id,
            depth: 0,
        });
    }
    append_children(&group.children, 1, group.kind != Kind::Text, &mut result);
    result
}

pub(super) fn has_manuscript(item: &Item) -> bool {
    item.external_media.is_none() && (item.attachments.is_empty() || !item.text.is_empty())
}

fn append_children(items: &[Item], depth: u8, include_folders: bool, result: &mut Vec<Section>) {
    for item in items {
        if (item.kind == Kind::Text || (include_folders && item.kind == Kind::Folder))
            && has_manuscript(item)
        {
            result.push(Section { id: item.id, depth });
        }
        append_children(&item.children, depth.saturating_add(1), include_folders, result);
    }
}

pub(super) fn options(ui: &mut Ui, settings: &mut ScriveningsPreferences) {
    ui.checkbox(
        &mut settings.include_group_text,
        "Include enclosing folder text in Combined Editor",
    );
    ui.checkbox(&mut settings.show_titles, "Show Titles in Combined Editor");
    ui.add_enabled_ui(settings.show_titles, |ui| {
        ui.checkbox(&mut settings.folders_only, "Show Titles for Folders Only");
        ui.add(egui::Slider::new(&mut settings.title_size, 12..=36).text("Title size"));
        ui.add(
            egui::Slider::new(&mut settings.title_depth_step, 0..=5)
                .text("Size reduction per level"),
        );
    });
    divider_options(ui, "Prose divider", &mut settings.prose_divider);
    divider_options(ui, "Script divider", &mut settings.script_divider);
    ui.label("Page View breaks");
    ui.checkbox(&mut settings.page_break_folders, "Before Folders");
    ui.checkbox(&mut settings.page_break_text, "Before Text Documents");
}

fn divider_options(ui: &mut Ui, label: &str, divider: &mut Divider) {
    let name = |style| match style {
        Divider::Divider => "Divider",
        Divider::DashedLine => "Dashed Line",
        Divider::Corner => "Corner",
        Divider::Bookish => "Bookish",
    };
    egui::ComboBox::from_label(label)
        .selected_text(name(*divider))
        .show_ui(ui, |ui| {
            for style in [
                Divider::Divider,
                Divider::DashedLine,
                Divider::Corner,
                Divider::Bookish,
            ] {
                ui.selectable_value(divider, style, name(style));
            }
        });
}

#[derive(PartialEq, Eq)]
pub(super) enum SectionBreak {
    Page,
    Divider(Divider),
    Title,
}

impl SectionBreak {
    fn text(&self) -> &'static str {
        match self {
            Self::Page => "\n\u{c}",
            Self::Divider(Divider::Corner) | Self::Title => "\n",
            Self::Divider(_) => "\n\n",
        }
    }
}

pub(super) fn section_break(
    item: &Item,
    settings: ScriveningsPreferences,
    paged: bool,
    divider: Divider,
) -> SectionBreak {
    let break_before = if is_folder(item) {
        settings.page_break_folders
    } else {
        settings.page_break_text
    };
    if paged && break_before {
        SectionBreak::Page
    } else if shows_title(item, settings) && !item.title.trim().is_empty() {
        SectionBreak::Title
    } else {
        SectionBreak::Divider(divider)
    }
}

pub(super) fn shows_title(item: &Item, settings: ScriveningsPreferences) -> bool {
    settings.show_titles && (!settings.folders_only || is_folder(item))
}

pub(super) fn title_size(
    item: &Item,
    section: Section,
    settings: ScriveningsPreferences,
) -> Option<u8> {
    shows_title(item, settings).then(|| {
        settings
            .title_size
            .saturating_sub(section.depth.saturating_mul(settings.title_depth_step))
            .max(11)
    })
}

pub(super) fn has_ordinary_edit_input(ui: &Ui) -> bool {
    ui.input(|input| {
        input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Text(_)
                    | egui::Event::Cut
                    | egui::Event::Paste(_)
                    | egui::Event::Ime(egui::ImeEvent::Commit(_))
                    | egui::Event::Key {
                        key: Key::Backspace | Key::Delete | Key::Enter | Key::Tab,
                        pressed: true,
                        ..
                    }
            )
        })
    })
}

pub(super) fn is_folder(item: &Item) -> bool {
    item.kind != Kind::Text
}

pub(super) fn adaptive_title(item: &Item) -> &str {
    item.text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Untitled")
}

pub(super) fn title_editor(ui: &mut Ui, item: &mut Item, id: Id, size: f32) -> egui::Response {
    let hint = item
        .title
        .trim()
        .is_empty()
        .then(|| adaptive_title(item).chars().take(80).collect::<String>());
    let output = egui::TextEdit::singleline(&mut item.title)
        .id(id)
        .font(FontId::proportional(size))
        .frame(egui::Frame::NONE)
        .desired_width(f32::INFINITY)
        .hint_text(hint.unwrap_or_default())
        .show(ui);
    crate::find_view::scroll_to_match(ui, &output);
    output.response.response
}

pub(super) fn divider(ui: &mut Ui, style: Divider, titled: bool) {
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    let baseline = ui.cursor().top();
    if style == Divider::Corner {
        let rect = ui.max_rect();
        let left = Pos2::new(rect.left() - 3.0, baseline);
        let right = Pos2::new(rect.right() + 3.0, baseline);
        for (at, direction) in [(left, 1.0), (right, -1.0)] {
            ui.painter()
                .line_segment([at, at + egui::vec2(direction * 7.0, 0.0)], stroke);
            ui.painter()
                .line_segment([at, at + egui::vec2(0.0, 6.0)], stroke);
        }
        return;
    }
    let height = match style {
        Divider::Divider => 16.0,
        Divider::DashedLine => 12.0,
        Divider::Bookish => 20.0,
        Divider::Corner => unreachable!(),
    };
    let (response, painter) = ui.allocate_painter(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let rect = response.rect;
    let y = rect.center().y;
    let line = |x, end| painter.line_segment([Pos2::new(x, y), Pos2::new(end, y)], stroke);
    match style {
        Divider::Divider => {
            line(rect.left(), rect.right());
        }
        Divider::DashedLine => {
            let mut x = rect.left();
            while x < rect.right() {
                line(x, (x + 6.0).min(rect.right()));
                x += 10.0;
            }
        }
        Divider::Bookish if titled => {
            line(rect.center().x - 14.0, rect.center().x + 14.0);
        }
        Divider::Bookish => {
            painter.circle_filled(rect.center(), 2.5, ui.visuals().text_color());
        }
        Divider::Corner => unreachable!(),
    }
}

pub(super) fn page_break(
    ui: &mut Ui,
    paper: &PageLayout,
    preferences: &PageViewPreferences,
    page_start: &mut f32,
) {
    let (width, height) = paper.dimensions();
    let [top, _, bottom, _] = paper.fitted_margins();
    let scale = (ui.available_width() / width as f32).min(1.0);
    let usable = (((height - top - bottom) as f32) * scale).max(40.0);
    let used = (ui.cursor().top() - *page_start).max(0.0);
    let remaining = (usable - used.rem_euclid(usable)).min(usable);
    ui.add_space(remaining + bottom as f32 * scale);
    let (gap, painter) = ui.allocate_painter(
        egui::vec2(
            ui.available_width(),
            f32::from(preferences.spacing).max(8.0),
        ),
        egui::Sense::hover(),
    );
    painter.rect_filled(
        gap.rect,
        0.0,
        crate::page_view::editor_surrounding(preferences, ui.visuals()),
    );
    painter.rect_stroke(
        gap.rect,
        0.0,
        Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
        StrokeKind::Inside,
    );
    ui.add_space(top as f32 * scale);
    *page_start = ui.cursor().top();
}

pub(super) fn body_id(id: Uuid, secondary: bool) -> Id {
    Id::new(("body", id, secondary))
}

pub(super) fn title_id(id: Uuid, secondary: bool) -> Id {
    Id::new(("scrivenings title", id, secondary))
}

#[derive(Clone)]
struct BodyLayout {
    origin: Pos2,
    galley: std::sync::Arc<egui::Galley>,
}

pub(super) fn remember_body_layout(ui: &Ui, body: Id, output: &egui::text_edit::TextEditOutput) {
    ui.data_mut(|data| {
        data.insert_temp(
            body.with("section layout"),
            BodyLayout {
                origin: output.galley_pos,
                galley: output.galley.clone(),
            },
        )
    });
}

pub(super) fn center_component_start(ui: &Ui, body: Id, section: Rect) {
    let caret = ui
        .data(|data| data.get_temp::<BodyLayout>(body.with("section layout")))
        .map_or(Rect::from_min_size(section.min, egui::vec2(1.0, 1.0)), |layout| {
            layout
                .galley
                .pos_from_cursor(egui::text::CCursor::new(0))
                .translate(layout.origin.to_vec2())
        });
    ui.scroll_to_rect(caret, Some(egui::Align::Center));
}

#[derive(Clone, Copy)]
pub(super) struct ConversionSelection {
    pub start: (Uuid, usize),
    pub end: (Uuid, usize),
}

#[derive(PartialEq, Eq)]
struct HistoryPresentation {
    members: Vec<MemberPresentation>,
    paper: Option<(PageLayout, u16)>,
    script_mode: bool,
}

#[derive(PartialEq, Eq)]
struct MemberPresentation {
    document: Uuid,
    title_size: Option<u8>,
    break_before: Option<SectionBreak>,
}

#[derive(Default)]
pub(super) struct Session {
    scope: Option<Id>,
    history_presentation: Option<HistoryPresentation>,
    pub history: rich_view::EditHistory,
    pub current: Option<Uuid>,
    drag_origin: Option<Id>,
    spanning: bool,
    drag_start: Option<(Uuid, usize)>,
    span_end: Option<(Uuid, usize)>,
    actions_menu: Option<(Rect, bool)>,
    edit_menu: Option<(Rect, bool)>,
    text_toolbar: Option<Rect>,
}

impl Session {
    pub(super) fn scope(&self) -> Option<Id> {
        self.scope
    }

    pub fn prepare(&mut self, ui: &Ui, scope: Id, sections: &[Section], secondary: bool) {
        if self.scope != Some(scope) {
            *self = Self {
                scope: Some(scope),
                ..Self::default()
            };
        }
        self.current = self
            .focused(ui, sections, secondary)
            .or(self.current)
            .filter(|id| sections.iter().any(|section| section.id == *id))
            .or_else(|| sections.first().map(|section| section.id));

        let widgets = || {
            sections.iter().flat_map(|section| {
                [
                    body_id(section.id, secondary),
                    title_id(section.id, secondary),
                ]
            })
        };
        let hit = |pos| {
            widgets().find(|id| {
                ui.ctx().read_response(*id).is_some_and(|response| {
                    response.rect.contains(pos) && response.interact_rect.contains(pos)
                })
            })
        };
        let pointer_events = ui.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        ..
                    } => Some((*pos, Some(*pressed))),
                    egui::Event::PointerMoved(pos) => Some((*pos, None)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        let body_at = |widget, pos| {
            let section = sections
                .iter()
                .find(|section| body_id(section.id, secondary) == widget)?;
            let layout =
                ui.data(|data| data.get_temp::<BodyLayout>(widget.with("section layout")))?;
            Some((
                section.id,
                layout.galley.cursor_from_pos(pos - layout.origin).index,
            ))
        };
        for (pos, pressed) in pointer_events {
            match pressed {
                Some(true)
                    if self.text_toolbar.is_some_and(|bounds| bounds.contains(pos)) || self
                        .actions_menu
                        .into_iter()
                        .chain(self.edit_menu)
                        .any(|(button, open)| open || button.contains(pos)) => {}
                Some(true) => {
                    self.drag_origin = hit(pos);
                    self.drag_start = self.drag_origin.and_then(|widget| body_at(widget, pos));
                    self.span_end = None;
                    self.spanning = false;
                }
                None if self.drag_origin.is_some() => {
                    if let Some(widget) = hit(pos) {
                        self.spanning = self.drag_origin != Some(widget);
                        self.span_end = self.spanning.then(|| body_at(widget, pos)).flatten();
                    }
                }
                Some(false) => self.drag_origin = None,
                None => {}
            }
        }
    }

    pub fn clear_history_for(&mut self, document: Uuid) {
        if self
            .history_presentation
            .as_ref()
            .is_some_and(|presentation| {
                presentation
                    .members
                    .iter()
                    .any(|member| member.document == document)
            })
        {
            self.history = Default::default();
        }
    }

    pub fn prepare_history(
        &mut self,
        project: &Project,
        sections: &[Section],
        settings: ScriveningsPreferences,
        divider: Divider,
        paper: Option<(PageLayout, u16)>,
        script_mode: bool,
    ) {
        let members = sections
            .iter()
            .enumerate()
            .filter_map(|(index, section)| {
                let item = project.get(section.id)?;
                Some(MemberPresentation {
                    document: section.id,
                    title_size: title_size(item, *section, settings),
                    break_before: (index > 0)
                        .then(|| section_break(item, settings, paper.is_some(), divider)),
                })
            })
            .collect::<Vec<_>>();
        let page_dividers = members
            .iter()
            .any(|member| member.break_before == Some(SectionBreak::Page));
        let presentation = HistoryPresentation {
            members,
            paper: paper.filter(|_| page_dividers),
            script_mode,
        };
        if self.history_presentation.as_ref() != Some(&presentation) {
            self.history = Default::default();
            self.history_presentation = Some(presentation);
        }
    }

    pub fn navigate_title(
        &mut self,
        ui: &Ui,
        project: &Project,
        settings: ScriveningsPreferences,
        secondary: bool,
    ) {
        let Some(current) = self.current else { return };
        let Some(item) = project
            .get(current)
            .filter(|item| shows_title(item, settings))
        else {
            return;
        };
        if !ui.is_enabled()
            || self.spanning
            || !ui.memory(|memory| memory.has_focus(title_id(current, secondary)))
        {
            return;
        }
        if crate::script_view::consume_exact(ui, Modifiers::NONE, Key::Enter)
            || crate::script_view::consume_exact(ui, Modifiers::NONE, Key::Tab)
        {
            ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
            let body = body_id(current, secondary);
            if item.text.is_empty() {
                ui.data_mut(|data| data.remove::<bool>(body.with("preserve typing")));
            }
            self.select(ui, body, 0, 0);
        }
    }

    pub fn conversion_selection(
        &self,
        ctx: &egui::Context,
        sections: &[Uuid],
        secondary: bool,
    ) -> Option<ConversionSelection> {
        if !self.spanning {
            return None;
        }
        let first = self.drag_start?;
        let mut last = self.span_end?;
        if self.drag_origin.is_none()
            && self.current == Some(last.0)
            && let Some(cursor) = egui::TextEdit::load_state(ctx, body_id(last.0, secondary))
                .and_then(|state| state.cursor.char_range())
        {
            last.1 = cursor.primary.index;
        }
        let index = |id| sections.iter().position(|section| *section == id);
        if index(first.0)? < index(last.0)? {
            Some(ConversionSelection {
                start: first,
                end: last,
            })
        } else {
            Some(ConversionSelection {
                start: last,
                end: first,
            })
        }
    }

    pub fn protect_spanning_selection(&self, ui: &Ui, sections: &[Section], secondary: bool) {
        if self.spanning && self.focused(ui, sections, secondary).is_some() {
            ui.input_mut(|input| {
                input.events.retain(|event| {
                    !matches!(
                        event,
                        egui::Event::Text(_)
                            | egui::Event::Paste(_)
                            | egui::Event::Cut
                            | egui::Event::Ime(_)
                            | egui::Event::Key {
                                key: Key::Backspace | Key::Delete | Key::Enter | Key::Tab,
                                ..
                            }
                            | egui::Event::Key {
                                key: Key::X | Key::V,
                                modifiers: Modifiers { command: true, .. },
                                ..
                            }
                    )
                })
            });
        }
    }

    pub fn focused(&self, ui: &Ui, sections: &[Section], secondary: bool) -> Option<Uuid> {
        let focused = ui.memory(|memory| memory.focused())?;
        sections.iter().find_map(|section| {
            let id = section.id;
            (focused == body_id(id, secondary) || focused == title_id(id, secondary)).then_some(id)
        })
    }

    pub fn navigate(&mut self, ui: &Ui, sections: &[Section], project: &Project, secondary: bool) {
        let Some(current) = self.current else { return };
        let body = body_id(current, secondary);
        if !ui.memory(|memory| memory.has_focus(body)) {
            return;
        }
        let Some(cursor) =
            egui::TextEdit::load_state(ui.ctx(), body).and_then(|state| state.cursor.char_range())
        else {
            return;
        };
        let index = sections
            .iter()
            .position(|section| section.id == current)
            .expect("current section exists");
        let length = project
            .get(current)
            .map_or(0, |item| item.text.chars().count());
        let movement = ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key: key @ (Key::ArrowLeft | Key::ArrowRight),
                    modifiers,
                    pressed: true,
                    ..
                } if !modifiers.command && !modifiers.ctrl && !modifiers.alt => {
                    Some((*key, *modifiers))
                }
                _ => None,
            })
        });
        let Some((key, modifiers)) = movement else {
            return;
        };
        if self.spanning && !modifiers.shift {
            // Collapse the unsupported spanning selection inside its starting body.
            self.select(ui, body, cursor.primary.index, cursor.primary.index);
            return;
        }
        if !modifiers.shift && !cursor.is_empty() {
            return;
        }
        let adjacent = match key {
            Key::ArrowLeft if cursor.primary.index == 0 => index.checked_sub(1),
            Key::ArrowRight if cursor.primary.index == length => Some(index + 1),
            _ => None,
        };
        let Some(next) = adjacent.and_then(|index| sections.get(index)) else {
            return;
        };
        ui.input_mut(|input| input.consume_key(modifiers, key));
        if modifiers.shift {
            let first = self.drag_start.unwrap_or((current, cursor.secondary.index));
            let at = if key == Key::ArrowLeft {
                project
                    .get(next.id)
                    .map_or(0, |item| item.text.chars().count())
            } else {
                0
            };
            self.select(ui, body_id(next.id, secondary), at, at);
            self.current = Some(next.id);
            self.drag_start = Some(first);
            self.span_end = Some((next.id, at));
            self.spanning = first.0 != next.id;
        } else {
            let at = if key == Key::ArrowLeft {
                project
                    .get(next.id)
                    .map_or(0, |item| item.text.chars().count())
            } else {
                0
            };
            self.select(ui, body_id(next.id, secondary), at, at);
            self.current = Some(next.id);
        }
    }

    pub fn select(&mut self, ui: &Ui, body: Id, start: usize, end: usize) {
        let mut state = egui::TextEdit::load_state(ui.ctx(), body).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(start),
                egui::text::CCursor::new(end),
            )));
        state.store(ui.ctx(), body);
        ui.memory_mut(|memory| memory.request_focus(body));
        self.clear_spanning_selection();
    }

    pub fn remember_actions_menu(&mut self, button: Rect, open: bool) {
        self.actions_menu = Some((button, open));
    }

    pub fn remember_edit_menu(&mut self, button: Rect, open: bool) {
        self.edit_menu = Some((button, open));
    }

    pub fn remember_text_toolbar(&mut self, bounds: Rect) {
        self.text_toolbar = Some(bounds);
    }

    pub fn has_spanning_selection(&self) -> bool {
        self.spanning
    }

    pub fn clear_spanning_selection(&mut self) {
        self.spanning = false;
        self.drag_origin = None;
        self.drag_start = None;
        self.span_end = None;
    }
}

pub(super) fn binder_indicator(ui: &Ui, rect: Rect) {
    ui.painter().circle_filled(
        rect.left_center() + egui::vec2(-3.0, 0.0),
        2.5,
        ui.visuals().selection.bg_fill,
    );
}

#[cfg(test)]
mod tests;
