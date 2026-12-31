use super::*;
use crate::ui_language::tr;
mod tables;

#[derive(Clone, Copy)]
pub(in crate::find_view) struct Target {
    viewport: egui::ViewportId,
    editor: Id,
}

#[derive(Clone, Copy)]
pub(crate) enum Command {
    Open,
    Selection,
    Navigate(FindDirection),
    Replace,
    ReplaceAndFind,
    ReplaceAll,
}

pub(crate) enum ScriveningsCommand {
    ReplaceAll {
        selection_only: bool,
    },
    Navigate {
        direction: FindDirection,
        enter: bool,
        ordinary: bool,
    },
}

#[derive(Default)]
pub(in crate::find_view) struct Focus {
    target: Option<Target>,
    observed: bool,
    pending: Option<(Target, Command, bool)>,
    text: String,
    selection: Range<usize>,
    editable: bool,
    bulk_editable: bool,
    spanning_selection: bool,
    auto_close: bool,
    focus_window: bool,
    linked_body: Option<Id>,
    linked_cursor: Option<(Id, uuid::Uuid, Range<usize>, Range<usize>)>,
    linked_match: Option<(Id, uuid::Uuid, Range<usize>)>,
    pub(super) publish_query: bool,
}

pub(super) fn direction_shortcut(ctx: &egui::Context) -> Option<FindDirection> {
    use egui::{Key, Modifiers};
    ctx.input_mut(|input| {
        if input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::G) {
            Some(FindDirection::Backward)
        } else if input.consume_key(Modifiers::COMMAND, Key::G) {
            Some(FindDirection::Forward)
        } else {
            None
        }
    })
}

fn near_text_input(ctx: &egui::Context, id: Id, text: &str) {
    select_and_scroll(ctx, id, text, 0..text.len(), true);
}

impl FindView {
    pub(crate) fn swap_session(&mut self, other: &mut Self) {
        std::mem::swap(self, other);
        std::mem::swap(&mut self.regex_undo, &mut other.regex_undo);
    }

    pub(crate) fn begin_window(&mut self, ctx: &egui::Context) {
        if window_focused(ctx) {
            self.focused.observed = false;
            self.focused.spanning_selection = false;
        }
    }

    pub(crate) fn end_window(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if window_focused(ctx) {
            direction_shortcut(ctx);
            ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::E));
            if self.focused.observed {
                if let Some(target) = self.focused.target.filter(|_| self.focused.editable) {
                    self.focused.selection =
                        editor_selection(ctx, target.editor, &self.focused.text);
                }
            } else {
                self.focused.target = None;
                self.focused.editable = false;
                self.focused.bulk_editable = false;
            }
        }
        if self
            .focused
            .pending
            .is_some_and(|(target, _, _)| target.viewport == ctx.viewport_id())
        {
            self.focused.pending = None;
        }
    }

    pub(crate) fn open_window(&mut self, ctx: &egui::Context) {
        self.sync_query();
        self.open();
        self.focused.focus_window = true;
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    pub(crate) fn window_open_shortcut(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::F)) {
            self.open_window(ctx);
        }
    }

    pub(crate) fn menu(&mut self, ui: &mut egui::Ui) {
        for (label, key, command) in [
            ("Find in Document…", "⌘F", Command::Open),
            ("Find Next", "⌘G", Command::Navigate(FindDirection::Forward)),
            (
                "Find Previous",
                "⇧⌘G",
                Command::Navigate(FindDirection::Backward),
            ),
            ("Use Selection for Find", "⌘E", Command::Selection),
        ] {
            if ui
                .add(egui::Button::new(tr(label)).shortcut_text(key))
                .clicked()
            {
                if matches!(command, Command::Open) {
                    self.open_window(ui.ctx());
                } else if self
                    .focused
                    .target
                    .is_some_and(|target| target.viewport == ui.ctx().viewport_id())
                {
                    self.queue(ui.ctx(), command, false);
                }
                ui.close();
            }
        }
    }

    fn queue(&mut self, ctx: &egui::Context, command: Command, from_return: bool) {
        if matches!(command, Command::Navigate(_)) {
            self.sync_query();
            if self.query.is_empty() && self.mode != FindMode::Formatting {
                self.focus |= from_return;
                return;
            }
        }
        if let Some(target) = self.focused.target {
            self.focused.pending = Some((target, command, from_return));
            ctx.request_repaint_of(target.viewport);
        } else {
            self.focus |= from_return;
        }
    }

    pub(crate) fn take_scrivenings_command(
        &mut self,
        ui: &egui::Ui,
        contains: impl Fn(Id) -> bool,
    ) -> Option<(Id, ScriveningsCommand)> {
        if !ui.is_enabled() {
            return None;
        }
        let ctx = ui.ctx();
        let ordinary = matches!(self.mode, FindMode::Contains | FindMode::WholeWords);
        let navigates_view = ordinary || self.mode == FindMode::Regex;
        if let Some((target, command, enter)) = self.focused.pending
            && target.viewport == ctx.viewport_id()
            && contains(target.editor)
        {
            let command = match command {
                Command::ReplaceAll => ScriveningsCommand::ReplaceAll {
                    selection_only: self.selection_only,
                },
                Command::Navigate(direction) if navigates_view => ScriveningsCommand::Navigate {
                    direction,
                    enter,
                    ordinary,
                },
                _ => return None,
            };
            self.focused.pending = None;
            self.sync_query();
            if self.query.is_empty()
                && matches!(command, ScriveningsCommand::Navigate { ordinary: true, .. })
            {
                self.focus |= enter;
                return None;
            }
            return Some((target.editor, command));
        }
        if navigates_view
            && window_focused(ctx)
            && let Some(editor) = ui
                .memory(|memory| memory.focused())
                .filter(|id| contains(*id))
            && let Some(direction) = direction_shortcut(ctx)
        {
            self.sync_query();
            return (!ordinary || !self.query.is_empty()).then_some((
                editor,
                ScriveningsCommand::Navigate {
                    direction,
                    enter: false,
                    ordinary,
                },
            ));
        }
        None
    }

    pub(crate) fn retarget_scrivenings_match(
        &mut self,
        ctx: &egui::Context,
        editor: Id,
        text: &str,
    ) {
        self.focused.target = Some(Target {
            viewport: ctx.viewport_id(),
            editor,
        });
        self.focused.observed = true;
        self.focused.editable = true;
        self.focused.bulk_editable = true;
        self.refresh(ctx, editor, text);
    }

    pub(crate) fn report_scrivenings_match(
        &mut self,
        ctx: &egui::Context,
        matched: Option<Range<usize>>,
        enter: bool,
    ) {
        self.last_match = matched;
        self.message = if self.last_match.is_some() {
            tr("Match selected").into()
        } else {
            crate::beep();
            tr("Not found").into()
        };
        self.after_return(ctx, enter);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    pub(crate) fn observe_scrivenings_selection(&mut self, ui: &egui::Ui, editor: Id) {
        if self.focused.target.is_some_and(|target| {
            target.viewport == ui.ctx().viewport_id() && target.editor == editor
        }) {
            self.focused.spanning_selection = true;
        }
    }

    pub(crate) fn scrivenings_matches(&self, text: &str, scope: Range<usize>) -> Vec<regex::Match> {
        self.edits(text, scope, Command::ReplaceAll)
    }

    pub(crate) fn report_scrivenings_replacements(&mut self, ctx: &egui::Context, count: usize) {
        self.last_match = None;
        self.message = if count == 0 {
            crate::beep();
            tr("Not found").into()
        } else {
            tr("{count} replaced").replace("{count}", &count.to_string())
        };
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    fn observe(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        text: &str,
        editable: bool,
        bulk_editable: bool,
    ) -> Option<(Command, bool)> {
        use egui::{Key, Modifiers};
        if !ui.is_enabled() {
            return None;
        }
        let ctx = ui.ctx();
        let viewport = ctx.viewport_id();
        if self
            .focused
            .pending
            .is_some_and(|(target, _, _)| target.viewport == viewport && target.editor == id)
        {
            return self
                .focused
                .pending
                .take()
                .map(|(_, command, enter)| (command, enter));
        }
        if !window_focused(ctx) || !ui.memory(|memory| memory.has_focus(id)) {
            return None;
        }
        self.focused.observed = true;
        self.focused.target = Some(Target {
            viewport,
            editor: id,
        });
        self.focused.selection = editor_selection(ctx, id, text);
        self.focused.text.clear();
        self.focused.text.push_str(text);
        self.focused.editable = editable;
        self.focused.bulk_editable = bulk_editable;
        if let Some(direction) = direction_shortcut(ctx) {
            Some((Command::Navigate(direction), false))
        } else if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::E)) {
            Some((Command::Selection, false))
        } else {
            None
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn native_read_only(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        focused: bool,
        command: Option<Command>,
    ) -> Option<(Command, bool, String, bool)> {
        let ctx = ui.ctx();
        if focused {
            self.focused.observed = true;
            self.focused.target = Some(Target {
                viewport: ctx.viewport_id(),
                editor: id,
            });
            self.focused.editable = false;
            self.focused.bulk_editable = false;
        }
        let (command, enter) = self
            .observe(ui, id, "", false, false)
            .or_else(|| command.map(|command| (command, false)))?;
        if matches!(command, Command::Open) {
            self.open_window(ctx);
            return None;
        }
        self.sync_query();
        if matches!(command, Command::Navigate(_)) && self.query.is_empty() {
            return None;
        }
        Some((
            command,
            enter,
            self.query.clone(),
            self.options.case_sensitive,
        ))
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn capture_native_selection(&mut self, selection: String) {
        if !selection.is_empty() {
            self.query = selection;
            self.focused.publish_query = true;
            self.sync_query();
            self.clear_match();
        }
    }

    pub(crate) fn read_only(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        selected: Option<&str>,
        search: impl FnOnce(&str, bool, FindDirection) -> bool,
    ) {
        let Some((command, enter)) = self.observe(ui, id, "", false, false) else {
            return;
        };
        match command {
            Command::Navigate(direction) => {
                self.sync_query();
                if self.query.is_empty() {
                    return;
                }
                let found = search(&self.query, self.options.case_sensitive, direction);
                self.report_read_only(ui.ctx(), found, enter);
            }
            Command::Selection => {
                if let Some(text) = selected.filter(|text| !text.is_empty()) {
                    self.query = text.to_owned();
                    self.focused.publish_query = true;
                    self.sync_query();
                    self.clear_match();
                }
            }
            _ => {}
        }
    }

    pub(crate) fn report_read_only(&mut self, ctx: &egui::Context, found: bool, enter: bool) {
        if found {
            self.message = tr("Match selected").into();
            if enter && self.focused.auto_close {
                self.close_window(ctx);
            }
        } else {
            self.message = tr("Not found").into();
            crate::beep();
            self.focus |= enter;
        }
        self.last_match = None;
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    pub(crate) fn include_linked(&mut self, body: Id) {
        self.focused.linked_body = Some(body);
    }

    pub(crate) fn take_linked_match(&mut self, body: Id) -> Option<(uuid::Uuid, Range<usize>)> {
        if self.focused.linked_body == Some(body) {
            self.focused.linked_body = None;
        }
        let (editor, note, range) = self.focused.linked_match.take()?;
        (editor == body).then_some((note, range))
    }

    fn navigate_linked(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        item: &Item,
        direction: FindDirection,
    ) {
        self.sync_query();
        if self.query.is_empty() {
            return;
        }
        let selection = editor_selection(ctx, id, &item.text);
        let cursor = self
            .focused
            .linked_cursor
            .take()
            .filter(|(editor, _, _, previous)| *editor == id && *previous == selection);
        let pattern = self.regex_pattern();
        let ranges = |text: &str| {
            self.search_matches(pattern.as_ref(), text, 0..text.len(), Bounds::Context, "")
                .into_iter()
                .map(|matched| matched.range)
                .filter(|range| !range.is_empty())
        };
        let mut matches: Vec<_> = ranges(&item.text)
            .map(|range| (range.start, None, range))
            .collect();
        for note in item
            .rich_text
            .iter()
            .flat_map(RichText::annotations)
            .filter(|note| !note.kind.is_inline() && item.text.get(note.range.clone()).is_some())
        {
            matches
                .extend(ranges(&note.body).map(|range| (note.range.start, Some(note.id), range)));
        }
        matches.sort_by_key(|(anchor, note, range)| (*anchor, *note, range.start));
        let backwards = direction == FindDirection::Backward;
        let current = cursor.and_then(|(_, note, range, _)| {
            matches
                .iter()
                .position(|(_, id, matched)| *id == Some(note) && *matched == range)
        });
        let mut indices: Vec<_> = (0..matches.len()).collect();
        if backwards {
            indices.reverse();
        }
        let found = indices
            .iter()
            .copied()
            .find(|&index| {
                if let Some(current) = current {
                    return if backwards {
                        index < current
                    } else {
                        index > current
                    };
                }
                let (anchor, note, range) = &matches[index];
                if backwards {
                    note.map_or(range.end <= selection.start, |_| *anchor < selection.start)
                } else {
                    *anchor >= selection.end
                }
            })
            .or_else(|| indices.first().copied());
        match found.map(|index| &matches[index]) {
            Some((_, Some(note), range)) => {
                self.focused.linked_cursor = Some((id, *note, range.clone(), selection));
                self.focused.linked_match = Some((id, *note, range.clone()));
                self.last_match = Some(range.clone());
                self.message = tr("Match selected").into();
            }
            matched => {
                self.finish_navigation(
                    ctx,
                    id,
                    &item.text,
                    matched.map(|(_, _, range)| range.clone()),
                    false,
                );
            }
        }
    }

    pub(crate) fn body(&mut self, ui: &egui::Ui, id: Id, item: &mut Item) -> bool {
        let Some((command, enter)) = self.observe(ui, id, &item.text, true, true) else {
            return false;
        };
        let ctx = ui.ctx();
        let mut changed = false;
        match command {
            Command::Navigate(direction) => {
                if self.focused.linked_body == Some(id) && self.mode != FindMode::Formatting {
                    self.navigate_linked(ctx, id, item, direction);
                } else {
                    self.navigate(ctx, id, item, direction, !enter);
                }
            }
            Command::Selection => self.capture(ctx, id, &item.text),
            Command::Replace | Command::ReplaceAndFind | Command::ReplaceAll => {
                self.sync_query();
                let selection = editor_selection(ctx, id, &item.text);
                let edits = self.edits(&item.text, selection.clone(), command);
                if !edits.is_empty() {
                    let anchor = replacement_anchor(&edits, &selection, command);
                    changed = apply_regex_edits(
                        ctx,
                        id,
                        item,
                        &edits,
                        selection,
                        anchor,
                        &mut self.regex_undo,
                    );
                    self.message = tr("{count} replaced").replace("{count}", &edits.len().to_string());
                    self.last_match = None;
                    if matches!(command, Command::ReplaceAndFind) {
                        self.navigate(ctx, id, item, FindDirection::Forward, false);
                    }
                }
            }
            Command::Open => {}
        }
        self.refresh(ctx, id, &item.text);
        self.after_return(ctx, enter);
        changed
    }

    pub(crate) fn metadata(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        text: &mut String,
        bulk_editable: bool,
    ) -> bool {
        let Some((command, enter)) = self.observe(ui, id, text, true, bulk_editable) else {
            return false;
        };
        let ctx = ui.ctx();
        let mut changed = false;
        match command {
            Command::Navigate(direction) => self.navigate_text(ctx, id, text, direction, !enter),
            Command::Selection => self.capture(ctx, id, text),
            Command::Replace | Command::ReplaceAndFind | Command::ReplaceAll => {
                self.sync_query();
                let selection = editor_selection(ctx, id, text);
                let edits = self.edits(text, selection.clone(), command);
                if !edits.is_empty() {
                    let anchor = replacement_anchor(&edits, &selection, command);
                    let original = text.clone();
                    let previous = character_cursor(text, selection);
                    for edit in edits.iter().rev() {
                        text.replace_range(edit.range.clone(), &edit.replacement);
                    }
                    changed = *text != original;
                    let anchor = text.floor_char_boundary(anchor.min(text.len()));
                    let cursor = character_cursor(text, anchor..anchor);
                    let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
                    let mut undoer = state.undoer();
                    undoer.add_undo(&(previous, original));
                    undoer.add_undo(&(cursor, text.clone()));
                    state.set_undoer(undoer);
                    state.cursor.set_char_range(Some(cursor));
                    state.store(ctx, id);
                    self.last_match = None;
                    self.message = tr("{count} replaced").replace("{count}", &edits.len().to_string());
                    if matches!(command, Command::ReplaceAndFind) {
                        self.navigate_text(ctx, id, text, FindDirection::Forward, false);
                    }
                }
            }
            Command::Open => {}
        }
        self.refresh(ctx, id, text);
        self.after_return(ctx, enter);
        changed
    }

    pub(in crate::find_view) fn navigate(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        item: &Item,
        direction: FindDirection,
        focus: bool,
    ) {
        if self.mode == FindMode::Formatting {
            let color = self
                .revision_settings
                .color(self.revision_level.unwrap_or(RevisionLevel::First));
            let range = find_revision(
                item,
                color,
                editor_selection(ctx, id, &item.text),
                direction,
                true,
            );
            self.finish_navigation(ctx, id, &item.text, range, focus);
        } else {
            self.navigate_text(ctx, id, &item.text, direction, focus);
        }
    }

    fn navigate_text(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        text: &str,
        direction: FindDirection,
        focus: bool,
    ) {
        self.sync_query();
        if self.query.is_empty() {
            return;
        }
        let selection = editor_selection(ctx, id, text);
        let range = self.text_navigation_match(text, selection, direction);
        self.finish_navigation(ctx, id, text, range, focus);
    }

    pub(crate) fn text_navigation_match(
        &self,
        text: &str,
        selection: Range<usize>,
        direction: FindDirection,
    ) -> Option<Range<usize>> {
        if self.mode.uses_pattern() || self.uses_literal_diacritic_matching() {
            let pattern = self.regex_pattern();
            find_direction(text, selection, direction, true, |scope| {
                self.search_matches(pattern.as_ref(), text, scope, Bounds::Context, "")
            })
            .map(|(range, _)| range)
        } else {
            writing::document_find(
                text,
                &self.query,
                Some(selection),
                direction,
                None,
                self.options,
            )
        }
    }

    fn finish_navigation(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        text: &str,
        range: Option<Range<usize>>,
        focus: bool,
    ) {
        if let Some(range) = &range {
            select_and_scroll(ctx, id, text, range.clone(), focus);
            self.message = tr("Match selected").into();
        } else {
            self.message = tr("Not found").into();
            crate::beep();
        }
        self.last_match = range;
    }

    fn capture(&mut self, ctx: &egui::Context, id: Id, text: &str) {
        if let Some(selection) = text
            .get(editor_selection(ctx, id, text))
            .filter(|text| !text.is_empty())
        {
            self.query = selection.to_owned();
            self.focused.publish_query = true;
            self.sync_query();
            self.clear_match();
        }
    }

    fn refresh(&mut self, ctx: &egui::Context, id: Id, text: &str) {
        self.focused.text.clear();
        self.focused.text.push_str(text);
        self.focused.selection = editor_selection(ctx, id, text);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    fn edits(&self, text: &str, selection: Range<usize>, command: Command) -> Vec<regex::Match> {
        if self.query.is_empty() || self.mode == FindMode::Formatting {
            return Vec::new();
        }
        let all = matches!(command, Command::ReplaceAll);
        if (!all && self.replacement.is_empty())
            || ((!all || self.selection_only) && selection.is_empty())
        {
            return Vec::new();
        }
        let scope = if all && !self.selection_only {
            0..text.len()
        } else {
            selection.clone()
        };
        let mut edits = self.search_matches(
            self.regex_pattern().as_ref(),
            text,
            scope,
            if all { Bounds::Scoped } else { Bounds::Context },
            &self.replacement,
        );
        if !all {
            edits.retain(|edit| edit.range == selection);
        }
        edits
    }

    fn after_return(&mut self, ctx: &egui::Context, enter: bool) {
        if enter {
            if self.last_match.is_some() {
                if self.focused.auto_close {
                    self.close_window(ctx);
                }
            } else {
                self.focus = true;
            }
        }
    }

    fn close_window(&mut self, ctx: &egui::Context) {
        self.visible = false;
        ctx.send_viewport_cmd_to(window_id(), egui::ViewportCommand::Close);
        if let Some(target) = self.focused.target {
            ctx.send_viewport_cmd_to(target.viewport, egui::ViewportCommand::Focus);
        }
    }

    pub(crate) fn draw_window(&mut self, ctx: &egui::Context, auto_close: &mut bool) -> bool {
        use egui::{Key, Modifiers, ViewportBuilder, ViewportCommand};
        if !self.visible {
            return false;
        }
        self.focused.auto_close = *auto_close;
        let old_auto_close = *auto_close;
        ctx.show_viewport_immediate(
            window_id(),
            ViewportBuilder::default()
                .with_title(tr("Find"))
                .with_inner_size([490.0, 170.0])
                .with_resizable(false),
            |ui, class| {
                let ctx = ui.ctx().clone();
                if std::mem::take(&mut self.focused.focus_window)
                    && class == egui::ViewportClass::Immediate
                {
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                if ui.input(|input| input.viewport().close_requested())
                    || ui.input_mut(|input| {
                        input.consume_key(Modifiers::NONE, Key::Escape)
                            || input.consume_key(Modifiers::COMMAND, Key::W)
                    })
                {
                    self.close_window(&ctx);
                    return;
                }
                let enter = ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
                let selection = ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::E));
                let repeat = direction_shortcut(&ctx);
                ui.horizontal(|ui| {
                    ui.label(tr("Find"));
                    let query = Id::new("shared find query");
                    let replacement = Id::new("shared find replacement");
                    if std::mem::take(&mut self.focus) {
                        near_text_input(&ctx, query, &self.query);
                    }
                    if selection {
                        if ui.memory(|memory| memory.has_focus(replacement)) {
                            near_text_input(&ctx, replacement, &self.replacement);
                        } else {
                            near_text_input(&ctx, query, &self.query);
                        }
                    }
                    if ui
                        .add(
                            TextEdit::singleline(&mut self.query)
                                .id(query)
                                .desired_width(190.0),
                        )
                        .changed()
                    {
                        self.focused.publish_query = true;
                        self.clear_match();
                    }
                    let enabled = self.focused.target.is_some();
                    let previous = ui
                        .add_enabled(enabled, egui::Button::new(tr("Previous")))
                        .clicked();
                    let next = ui
                        .add_enabled(enabled, egui::Button::new(tr("Next")))
                        .clicked();
                    if let Some(direction) = repeat.or({
                        if previous {
                            Some(FindDirection::Backward)
                        } else if enter || next {
                            Some(FindDirection::Forward)
                        } else {
                            None
                        }
                    }) {
                        self.queue(&ctx, Command::Navigate(direction), enter);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Replace"));
                    ui.add(
                        TextEdit::singleline(&mut self.replacement)
                            .id(Id::new("shared find replacement"))
                            .desired_width(150.0),
                    );
                    let enabled = self.focused.target.is_some() && self.focused.editable;
                    let single = enabled
                        && !self
                            .edits(
                                &self.focused.text,
                                self.focused.selection.clone(),
                                Command::Replace,
                            )
                            .is_empty();
                    for (label, command, available) in [
                        ("Replace", Command::Replace, single),
                        ("Replace & Find", Command::ReplaceAndFind, single),
                        (
                            "Replace All",
                            Command::ReplaceAll,
                            enabled
                                && self.focused.bulk_editable
                                && self.mode != FindMode::Formatting
                                && !self.query.is_empty()
                                && (!self.selection_only
                                    || self.focused.spanning_selection
                                    || !self.focused.selection.is_empty()),
                        ),
                    ] {
                        if ui
                            .add_enabled(available, egui::Button::new(tr(label)))
                            .clicked()
                        {
                            self.queue(&ctx, command, false);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(
                        self.focused.target.is_none() || self.focused.editable,
                        |ui| {
                            let mut ignore_case = !self.options.case_sensitive;
                            if ui.checkbox(&mut ignore_case, tr("Ignore Case")).changed() {
                                self.options.case_sensitive = !ignore_case;
                                self.clear_match();
                            }
                            let old_mode = self.mode;
                            egui::ComboBox::from_id_salt("shared find mode")
                                .selected_text(tr(self.mode.name()))
                                .show_ui(ui, |ui| {
                                    for mode in [
                                        FindMode::Contains,
                                        FindMode::WholeWords,
                                        FindMode::Formatting,
                                    ] {
                                        ui.selectable_value(&mut self.mode, mode, tr(mode.name()));
                                    }
                                    ui.add_enabled_ui(cfg!(target_os = "macos"), |ui| {
                                        for mode in [
                                            FindMode::StartsWith,
                                            FindMode::EndsWith,
                                            FindMode::Regex,
                                        ] {
                                            ui.selectable_value(&mut self.mode, mode, tr(mode.name()));
                                        }
                                    });
                                });
                            self.options.whole_word = self.mode == FindMode::WholeWords;
                            if self.mode != old_mode {
                                self.clear_match();
                            }
                            if self.mode == FindMode::Formatting {
                                egui::ComboBox::from_id_salt("shared find revision")
                                    .selected_text(
                                        self.revision_level.unwrap_or(RevisionLevel::First).title(),
                                    )
                                    .show_ui(ui, |ui| {
                                        for level in RevisionLevel::ALL {
                                            ui.selectable_value(
                                                &mut self.revision_level,
                                                Some(level),
                                                level.title(),
                                            );
                                        }
                                    });
                            } else if ui
                                .add_enabled(
                                    cfg!(target_os = "macos") && self.mode != FindMode::Regex,
                                    egui::Checkbox::new(
                                        &mut self.ignore_diacritics,
                                        tr("Ignore Diacritics"),
                                    ),
                                )
                                .changed()
                            {
                                self.clear_match();
                            }
                        },
                    );
                    ui.add_enabled_ui(
                        self.focused.target.is_some() && self.focused.bulk_editable,
                        |ui| {
                            egui::ComboBox::from_id_salt("shared replace scope")
                                .selected_text(if self.selection_only {
                                    tr("Selected Text")
                                } else {
                                    tr("Entire Document")
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.selection_only,
                                        false,
                                        tr("Entire Document"),
                                    );
                                    ui.selectable_value(
                                        &mut self.selection_only,
                                        true,
                                        tr("Selected Text"),
                                    );
                                });
                        },
                    );
                });
                ui.checkbox(auto_close, tr("Close Find after a match on Return"));
                if !self.message.is_empty() {
                    ui.label(&self.message);
                }
            },
        );
        old_auto_close != *auto_close
    }

    fn sync_query(&mut self) {
        #[cfg(all(target_os = "macos", not(test)))]
        {
            use objc2_app_kit::{NSPasteboard, NSPasteboardNameFind, NSPasteboardTypeString};
            use objc2_foundation::NSString;

            let (name, text_type) = unsafe { (NSPasteboardNameFind, NSPasteboardTypeString) };
            let pasteboard = NSPasteboard::pasteboardWithName(name);
            if self.focused.publish_query {
                pasteboard.clearContents();
                let _ = pasteboard.setString_forType(&NSString::from_str(&self.query), text_type);
            } else if let Some(query) = pasteboard.stringForType(text_type) {
                let query = query.to_string();
                if self.query != query {
                    self.query = query;
                    self.clear_match();
                }
            }
        }
        self.focused.publish_query = false;
    }
}

fn window_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("shared document Find")
}

fn replacement_anchor(edits: &[regex::Match], selection: &Range<usize>, command: Command) -> usize {
    if matches!(command, Command::ReplaceAll) {
        selection.start
    } else {
        edits[0].range.start + edits[0].replacement.len()
    }
}

pub(crate) fn search_field(ui: &egui::Ui, id: Id, text: &str) {
    use egui::{Key, Modifiers};
    if ui.input(|input| input.focused)
        && ui.memory(|memory| memory.has_focus(id))
        && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::E))
    {
        near_text_input(ui.ctx(), id, text);
    }
}

fn window_focused(ctx: &egui::Context) -> bool {
    ctx.input(|input| input.viewport().focused.unwrap_or(input.focused))
}

#[cfg(test)]
mod tests;
