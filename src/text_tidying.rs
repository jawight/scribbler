use crate::{Workspace, rich_view, scrivenings};
use eframe::egui::{self, Id};
use scribbler::{
    project::{Item, Kind},
    rich_text::RichText,
};
use std::ops::Range;
use uuid::Uuid;

mod link_titles;
mod renumber;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Spaces,
    EmptyLines,
    LeadingTabs,
    StruckText,
    Gremlins,
    Renumber,
    PageBreaks,
    LinkTitles,
}

impl Command {
    const ALL: [Self; 8] = [
        Self::Spaces,
        Self::EmptyLines,
        Self::LeadingTabs,
        Self::StruckText,
        Self::Gremlins,
        Self::Renumber,
        Self::PageBreaks,
        Self::LinkTitles,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Spaces => "Replace Multiple Spaces with Single Spaces",
            Self::EmptyLines => "Remove Empty Lines Between Paragraphs",
            Self::LeadingTabs => "Strip Leading Tabs",
            Self::StruckText => "Delete Struck-Through Text",
            Self::Gremlins => "Zap Gremlins",
            Self::Renumber => "Renumber Paragraphs",
            Self::PageBreaks => "Remove Page Breaks",
            Self::LinkTitles => "Update Document Link Titles",
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::Spaces => "Clean Spaces",
            Self::EmptyLines => "Clean Line Breaks",
            Self::LeadingTabs
            | Self::StruckText
            | Self::Gremlins
            | Self::Renumber
            | Self::PageBreaks
            | Self::LinkTitles => self.label(),
        }
    }

    fn scans_whole_editor(self) -> bool {
        matches!(self, Self::Gremlins | Self::PageBreaks)
    }
}

fn is_newline(character: char) -> bool {
    // Scribbler stores manuscript page breaks as U+000C, without a separate marker.
    matches!(
        character,
        '\n' | '\r' | '\u{b}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

fn runs(
    text: &str,
    scope: Range<usize>,
    mut matches: impl FnMut(usize, char) -> bool,
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = None;
    for (offset, character) in text[scope.clone()].char_indices() {
        let at = scope.start + offset;
        if matches(at, character) {
            start.get_or_insert(at);
        } else if let Some(start) = start.take() {
            ranges.push(start..at);
        }
    }
    if let Some(start) = start {
        ranges.push(start..scope.end);
    }
    ranges
}

fn protected_line_break(rich: &RichText, at: usize) -> bool {
    rich.soft_breaks().contains(&at)
        || rich
            .tables()
            .iter()
            .any(|table| table.anchor() == Some(at + 1))
}

fn permits_deletion(rich: Option<&RichText>, range: &Range<usize>) -> bool {
    let covers = |anchor: &Range<usize>| range.start <= anchor.start && anchor.end <= range.end;
    rich.is_none_or(|rich| {
        !rich.annotations().iter().any(|note| covers(&note.range))
            && !rich.links().iter().any(|link| covers(&link.range))
            && !rich
                .images()
                .iter()
                .any(|image| range.contains(&image.anchor))
            && !rich
                .tables()
                .iter()
                .any(|table| table.anchor().is_some_and(|anchor| range.contains(&anchor)))
            && !rich
                .list_prefixes()
                .iter()
                .any(|prefix| prefix.range.start < range.end && range.start < prefix.range.end)
    })
}

fn touched_paragraphs(item: &Item, scope: Range<usize>) -> impl Iterator<Item = Range<usize>> + '_ {
    // CRLF is one delimiter. An authored soft break stays within its paragraph.
    let text = &item.text;
    text.match_indices(['\r', '\n', '\u{2029}'])
        .filter_map(|(at, delimiter)| {
            let next_is_lf = text.as_bytes().get(at + 1) == Some(&b'\n');
            if (delimiter == "\r" && next_is_lf)
                || item
                    .rich_text
                    .as_ref()
                    .is_some_and(|rich| rich.soft_breaks().contains(&at))
            {
                return None;
            }
            Some(at + delimiter.len())
        })
        .chain(std::iter::once(text.len()))
        .scan(0, |start, end| Some(std::mem::replace(start, end)..end))
        .take_while(move |paragraph| paragraph.start < scope.end)
        .filter(move |paragraph| scope.start < paragraph.end && !paragraph.is_empty())
}

fn leading_tab_prefixes(item: &Item, scope: Range<usize>) -> Vec<Range<usize>> {
    touched_paragraphs(item, scope)
        .filter_map(|paragraph| {
            let start = paragraph.start;
            let length = item.text.as_bytes()[paragraph]
                .iter()
                .take_while(|&&b| b == b'\t')
                .count();
            (length != 0).then_some(start..start + length)
        })
        .collect()
}

fn struck_ranges(
    item: &Item,
    scope: Range<usize>,
) -> impl DoubleEndedIterator<Item = Range<usize>> + '_ {
    item.rich_text
        .iter()
        .flat_map(|rich| rich.spans().iter())
        .filter_map(move |span| {
            let intersection = span.range.start.max(scope.start)..span.range.end.min(scope.end);
            (span.format.strikethrough
                && !intersection.is_empty()
                && item.text.get(intersection.clone()).is_some())
            .then_some(intersection)
        })
}

fn permits_removing_text(item: &Item, command: Command, range: &Range<usize>) -> bool {
    let Some(text) = item.text.get(range.clone()) else {
        return false;
    };
    if text.contains(scribbler::print::MANUSCRIPT_PAGE_BREAK)
        || text.contains(scribbler::rich_text::IMAGE_MARKER)
    {
        return false;
    }
    item.rich_text.as_ref().is_none_or(|rich| {
        !rich.list_prefixes().iter().any(|prefix| {
            (prefix.range.start < range.end && range.start < prefix.range.end)
                || (prefix.range.start == range.end && text.ends_with('\n'))
        }) && (command == Command::LeadingTabs
            || (!rich.soft_breaks().iter().any(|at| range.contains(at))
                && !rich.tables().iter().any(|table| {
                    table.anchor().is_some_and(|anchor| {
                        range.contains(&anchor) || (anchor == range.end && text.ends_with('\n'))
                    })
                })))
    })
}

fn remove_marked_ranges(
    item: &mut Item,
    command: Command,
    scope: Range<usize>,
    permits_change: impl Fn(&Range<usize>) -> bool,
) -> bool {
    let candidates: Vec<_> = match command {
        Command::LeadingTabs => {
            let mut prefixes = leading_tab_prefixes(item, scope);
            prefixes.reverse();
            prefixes
        }
        Command::StruckText => struck_ranges(item, scope).rev().collect(),
        Command::Spaces
        | Command::EmptyLines
        | Command::Gremlins
        | Command::Renumber
        | Command::PageBreaks
        | Command::LinkTitles => {
            unreachable!()
        }
    };
    let mut changed = false;
    for remove in candidates {
        if !permits_change(&remove) || !permits_removing_text(item, command, &remove) {
            continue;
        }
        if let Some(rich) = &mut item.rich_text {
            rich.reconcile_edit(&item.text, remove.clone(), "");
        }
        item.text.replace_range(remove, "");
        changed = true;
    }
    if changed && let Some(rich) = &mut item.rich_text {
        rich.validate_ranges(&item.text);
    }
    changed
}

fn is_gremlin(byte: u8) -> bool {
    matches!(byte, 0..=8 | 11 | 14..=31 | 127)
}

fn delete_characters(
    item: &mut Item,
    matches: impl Fn(u8) -> bool,
    permits_change: impl Fn(&Range<usize>) -> bool,
) -> bool {
    let candidates: Vec<_> = item
        .text
        .bytes()
        .enumerate()
        .filter_map(|(at, byte)| matches(byte).then_some(at))
        .collect();
    let mut removed = 0;
    for at in candidates {
        let at = at - removed;
        let range = at..at + 1;
        if !permits_change(&range) || !permits_deletion(item.rich_text.as_ref(), &range) {
            continue;
        }
        if let Some(rich) = &mut item.rich_text {
            rich.reconcile_edit(&item.text, range.clone(), "");
        }
        item.text.replace_range(range, "");
        removed += 1;
    }
    if removed != 0
        && let Some(rich) = &mut item.rich_text
    {
        rich.validate_ranges(&item.text);
    }
    removed != 0
}

fn tidy_range(
    item: &mut Item,
    command: Command,
    scope: Range<usize>,
    permits_change: impl Fn(&Range<usize>) -> bool,
) -> bool {
    let mut changed = false;
    let mut scope = scope;
    let passes: &[char] = match command {
        Command::Spaces => &[' ', '\u{a0}'],
        Command::EmptyLines => &['\n'],
        Command::LeadingTabs | Command::StruckText => {
            return remove_marked_ranges(item, command, scope, permits_change);
        }
        Command::Gremlins => return delete_characters(item, is_gremlin, permits_change),
        Command::PageBreaks => {
            return delete_characters(item, |byte| byte == b'\x0c', permits_change);
        }
        Command::Renumber | Command::LinkTitles => {
            unreachable!("command needs the full selection scope")
        }
    };
    for &character in passes {
        let matches = runs(&item.text, scope.clone(), |at, candidate| match command {
            Command::Spaces => candidate == character,
            Command::EmptyLines => {
                is_newline(candidate)
                    && !item
                        .rich_text
                        .as_ref()
                        .is_some_and(|rich| protected_line_break(rich, at))
            }
            Command::LeadingTabs
            | Command::StruckText
            | Command::Gremlins
            | Command::Renumber
            | Command::PageBreaks
            | Command::LinkTitles => {
                unreachable!()
            }
        });
        let mut deletions: Vec<Range<usize>> = Vec::new();
        for matched in matches.into_iter().rev() {
            let first_len = item.text[matched.clone()]
                .chars()
                .next()
                .unwrap()
                .len_utf8();
            let can_delete =
                |range: &Range<usize>| permits_deletion(item.rich_text.as_ref(), range);
            if command == Command::EmptyLines {
                let remove = if matched.start == scope.start || matched.end == scope.end {
                    matched.clone()
                } else {
                    matched.start + first_len..matched.end
                };
                if !remove.is_empty() && permits_change(&matched) && can_delete(&remove) {
                    deletions.push(remove);
                }
                continue;
            }

            let mut preserve = None;
            for start in (matched.start + first_len..matched.end)
                .step_by(first_len)
                .rev()
            {
                let remove = start..start + first_len;
                let pair = start - first_len..remove.end;
                if !permits_change(&pair) || !can_delete(&remove) {
                    preserve = Some(pair.start);
                    continue;
                }
                if preserve == Some(remove.start) {
                    continue;
                }
                if let Some(last) = deletions.last_mut()
                    && last.start == remove.end
                    && can_delete(&(remove.start..last.end))
                {
                    last.start = remove.start;
                } else {
                    deletions.push(remove);
                }
            }
        }
        for remove in deletions {
            // Recheck against the current anchors after applying later edits.
            if !permits_deletion(item.rich_text.as_ref(), &remove) {
                continue;
            }
            if let Some(rich) = &mut item.rich_text {
                match command {
                    Command::Spaces => {
                        rich.reconcile_edit(&item.text, remove.clone(), "");
                    }
                    Command::EmptyLines => {
                        rich.reconcile_blank_line_deletion(&item.text, remove.clone());
                    }
                    Command::LeadingTabs
                    | Command::StruckText
                    | Command::Gremlins
                    | Command::Renumber
                    | Command::PageBreaks
                    | Command::LinkTitles => {
                        unreachable!()
                    }
                }
            }
            scope.end -= remove.len();
            item.text.replace_range(remove, "");
            changed = true;
        }
    }
    if changed && let Some(rich) = &mut item.rich_text {
        rich.validate_ranges(&item.text);
    }
    changed
}

#[derive(Clone, Copy)]
struct Editor {
    project: Uuid,
    document: Uuid,
    body: Id,
    continuous: Option<bool>,
    writable: bool,
    observed: u64,
}

#[derive(Clone)]
pub(super) struct Scope {
    pub(super) document: Uuid,
    pub(super) body: Id,
    pub(super) range: Range<usize>,
    includes_title: bool,
}

fn link_context_key(body: Id) -> Id {
    body.with("selected document links in Scrivenings")
}

fn link_request_key(body: Id) -> Id {
    body.with("update selected document links")
}

fn selected_context_links(ui: &egui::Ui, body: Id, item: &Item) -> Vec<Scope> {
    if !eligible(item) {
        return Vec::new();
    }
    if let Some(scopes) = ui.data(|data| data.get_temp::<Vec<Scope>>(link_context_key(body))) {
        return scopes;
    }
    rich_view::selected_bytes(ui.ctx(), body, &item.text)
        .filter(|range| link_titles::has_link(item, range))
        .map(|range| Scope {
            document: item.id,
            body,
            range,
            includes_title: false,
        })
        .into_iter()
        .collect()
}

pub(super) fn can_update_link_context(ui: &egui::Ui, body: Id, item: &Item) -> bool {
    !selected_context_links(ui, body, item).is_empty()
}

pub(super) fn request_link_context_update(ui: &egui::Ui, body: Id, item: &Item) {
    let scopes = selected_context_links(ui, body, item);
    if !scopes.is_empty() {
        ui.data_mut(|data| data.insert_temp(link_request_key(body), scopes));
        ui.ctx().request_repaint();
    }
}

fn editor_key(ui: &egui::Ui) -> Id {
    Id::new(("text tidying editor", ui.ctx().viewport_id()))
}

fn eligible(item: &Item) -> bool {
    matches!(item.kind, Kind::Text | Kind::Folder)
        && !item.script_mode()
        && item.external_media.is_none()
}

impl Workspace {
    pub(super) fn observe_text_tidying_editor(
        &self,
        ui: &egui::Ui,
        document: Uuid,
        body: Id,
        continuous: Option<bool>,
    ) {
        let key = editor_key(ui);
        let focused = ui.memory(|memory| memory.focused());
        // Opening Edit moves keyboard focus away from the body while its selection remains available.
        let observing_open_menu = focused.is_none()
            && (egui::Popup::is_any_open(ui.ctx()) || ui.input(|input| input.pointer.any_down()));
        let observed = ui.ctx().cumulative_frame_nr();
        ui.data_mut(|data| {
            if focused == Some(body)
                || (observing_open_menu
                    && data.get_temp::<Editor>(key).is_some_and(|editor| {
                        editor.body == body
                            && editor.project == self.project.id
                            && observed.saturating_sub(editor.observed) <= 1
                    }))
            {
                data.insert_temp(
                    key,
                    Editor {
                        project: self.project.id,
                        document,
                        body,
                        continuous,
                        writable: ui.is_enabled(),
                        observed,
                    },
                );
            }
        });
    }

    fn text_tidying_target(&self, ui: &egui::Ui) -> Option<Editor> {
        let key = editor_key(ui);
        let editor = ui.data(|data| data.get_temp::<Editor>(key))?;
        let focused = ui.memory(|memory| memory.focused());
        let menu_has_focus = focused.is_none() && egui::Popup::is_any_open(ui.ctx());
        (editor.writable
            && ui.is_enabled()
            && editor.project == self.project.id
            && ui
                .ctx()
                .cumulative_frame_nr()
                .saturating_sub(editor.observed)
                <= 1
            && (focused == Some(editor.body) || menu_has_focus)
            && self
                .project
                .get(editor.document)
                .is_some_and(|item| eligible(item) && !item.text.is_empty()))
        .then_some(editor)
    }

    pub(super) fn prepare_link_title_context(
        &mut self,
        ui: &egui::Ui,
        document: Uuid,
        body: Id,
        continuous: Option<bool>,
    ) {
        let editor = Editor {
            project: self.project.id,
            document,
            body,
            continuous,
            writable: ui.is_enabled(),
            observed: ui.ctx().cumulative_frame_nr(),
        };
        if let Some(scopes) =
            ui.data_mut(|data| data.remove_temp::<Vec<Scope>>(link_request_key(body)))
            && self.apply_tidying(ui, editor, Command::LinkTitles, scopes)
        {
            ui.memory_mut(|memory| memory.request_focus(body));
        }
        // Keep the selection that opened the contextual menu even when clicking it drops
        // the combined editor's spanning selection.
        if ui
            .ctx()
            .read_response(body)
            .is_some_and(|response| response.context_menu_opened())
        {
            return;
        }
        let key = link_context_key(body);
        let spanning = continuous.is_some_and(|secondary| {
            self.scrivenings_sessions[usize::from(secondary)].has_spanning_selection()
        });
        if spanning {
            let scopes = if self.can_tidy(ui, editor, Command::LinkTitles) {
                self.tidying_scopes(ui, editor, Command::LinkTitles)
            } else {
                Vec::new()
            };
            ui.data_mut(|data| data.insert_temp(key, scopes));
        } else {
            ui.data_mut(|data| data.remove::<Vec<Scope>>(key));
        }
    }

    pub(super) fn append_selection_ranges(
        &self,
        ui: &egui::Ui,
        local_body: Option<Id>,
    ) -> Vec<(Uuid, Range<usize>)> {
        let Some(editor) = self
            .text_tidying_target(ui)
            .filter(|editor| local_body.is_none_or(|body| editor.body == body))
        else {
            return Vec::new();
        };
        if let Some(secondary) = editor.continuous
            && self.scrivenings_sessions[usize::from(secondary)].has_spanning_selection()
        {
            let members = &self.formatting_editors.previous_continuous[usize::from(secondary)];
            if !members.contains(&editor.document) {
                return Vec::new();
            }
            return self
                .spanning_text_scopes(ui, members, secondary, false)
                .into_iter()
                .map(|scope| (scope.document, scope.range))
                .collect();
        }
        self.project
            .get(editor.document)
            .and_then(|item| rich_view::selected_bytes(ui.ctx(), editor.body, &item.text))
            .map(|range| (editor.document, range))
            .into_iter()
            .collect()
    }

    pub(super) fn text_tidying_menu(&mut self, ui: &mut egui::Ui, local_body: Option<Id>) {
        let target = self
            .text_tidying_target(ui)
            .filter(|editor| local_body.is_none_or(|body| editor.body == body));
        ui.menu_button("Text Tidying", |ui| {
            for command in Command::ALL {
                let enabled = target.is_some_and(|editor| self.can_tidy(ui, editor, command));
                if ui
                    .add_enabled(enabled, egui::Button::new(command.label()))
                    .clicked()
                    && let Some(editor) = target
                {
                    self.tidy_text(ui, editor, command);
                    ui.memory_mut(|memory| memory.request_focus(editor.body));
                    ui.close();
                }
            }
        });
    }

    fn can_tidy(&self, ui: &egui::Ui, editor: Editor, command: Command) -> bool {
        if crate::style_selection::active(ui.ctx(), editor.body) {
            return false;
        }
        if !matches!(command, Command::StruckText | Command::LinkTitles) {
            return true;
        }
        self.tidying_scopes(ui, editor, command)
            .into_iter()
            .any(|scope| {
                self.project.get(scope.document).is_some_and(|item| {
                    eligible(item)
                        && match command {
                            Command::StruckText => {
                                struck_ranges(item, scope.range).next().is_some()
                            }
                            Command::LinkTitles => link_titles::has_link(item, &scope.range),
                            _ => unreachable!(),
                        }
                })
            })
    }

    fn tidying_scopes(&self, ui: &egui::Ui, editor: Editor, command: Command) -> Vec<Scope> {
        let Some(focused) = self.project.get(editor.document) else {
            return Vec::new();
        };
        let local = if command.scans_whole_editor() {
            None
        } else {
            rich_view::selected_bytes(ui.ctx(), editor.body, &focused.text)
        };
        if let Some(secondary) = editor.continuous {
            let pane = usize::from(secondary);
            let members = &self.formatting_editors.previous_continuous[pane];
            if !members.contains(&editor.document) {
                return Vec::new();
            }
            let session = &self.scrivenings_sessions[pane];
            if !command.scans_whole_editor() && session.has_spanning_selection() {
                if !matches!(
                    command,
                    Command::LeadingTabs
                        | Command::StruckText
                        | Command::Renumber
                        | Command::LinkTitles
                ) {
                    return Vec::new();
                }
                return self.spanning_text_scopes(
                    ui,
                    members,
                    secondary,
                    command == Command::Renumber,
                );
            }
            if command.scans_whole_editor()
                || (matches!(
                    command,
                    Command::EmptyLines | Command::LeadingTabs | Command::Renumber
                ) && local.is_none())
            {
                return members
                    .iter()
                    .filter_map(|&document| {
                        let item = self.project.get(document)?;
                        Some(Scope {
                            document,
                            body: scrivenings::body_id(document, secondary),
                            range: 0..item.text.len(),
                            includes_title: true,
                        })
                    })
                    .collect();
            }
        }
        let range = match (local, command) {
            (Some(range), _) => range,
            (None, Command::StruckText | Command::LinkTitles) => return Vec::new(),
            (None, _) => 0..focused.text.len(),
        };
        vec![Scope {
            document: editor.document,
            body: editor.body,
            range,
            includes_title: false,
        }]
    }

    pub(super) fn spanning_text_scopes(
        &self,
        ui: &egui::Ui,
        members: &[Uuid],
        secondary: bool,
        include_empty: bool,
    ) -> Vec<Scope> {
        let Some(selection) = self.scrivenings_sessions[usize::from(secondary)]
            .conversion_selection(ui.ctx(), members, secondary)
        else {
            return Vec::new();
        };
        let mut selected = false;
        let mut scopes = Vec::new();
        for &document in members {
            selected |= document == selection.start.0;
            if !selected {
                continue;
            }
            if let Some(item) = self.project.get(document) {
                let endpoint = |(owner, index), fallback| {
                    if owner == document {
                        crate::char_byte(&item.text, index)
                    } else {
                        Some(fallback)
                    }
                };
                if let Some(start) = endpoint(selection.start, 0)
                    && let Some(end) = endpoint(selection.end, item.text.len())
                    && (start < end || (start == end && include_empty))
                {
                    scopes.push(Scope {
                        document,
                        body: scrivenings::body_id(document, secondary),
                        range: start..end,
                        includes_title: document != selection.start.0,
                    });
                }
            }
            if document == selection.end.0 {
                break;
            }
        }
        scopes
    }

    fn tidy_text(&mut self, ui: &egui::Ui, editor: Editor, command: Command) -> bool {
        let scopes = self.tidying_scopes(ui, editor, command);
        self.apply_tidying(ui, editor, command, scopes)
    }

    fn apply_tidying(
        &mut self,
        ui: &egui::Ui,
        editor: Editor,
        command: Command,
        mut scopes: Vec<Scope>,
    ) -> bool {
        if command == Command::StruckText
            && (scopes.is_empty() || !editor.writable || !ui.is_enabled())
        {
            crate::beep();
            return false;
        }
        let mut link_updates = if command == Command::LinkTitles {
            let Some(updates) = link_titles::stage(&self.project, &scopes, |_, _| {
                editor.writable && ui.is_enabled()
            }) else {
                return false;
            };
            if updates.is_empty() {
                return false;
            }
            updates
        } else {
            Default::default()
        };
        if !command.scans_whole_editor() && command != Command::Renumber {
            scopes.reverse();
        }
        let mut numbering = renumber::Numbering::default();
        let mut entries = Vec::new();
        let mut targets = self.project.targets.take();
        for Scope {
            document,
            body,
            range,
            includes_title,
        } in scopes
        {
            let in_writing = self.project.binder_parent_is_in_draft(document);
            let Some(item) = self.project.get_mut(document) else {
                continue;
            };
            if command == Command::Renumber
                && includes_title
                && scrivenings::shows_title(item, self.preferences.scrivenings)
            {
                numbering.skip_title(&item.title);
            }
            if range.is_empty() || !ui.is_enabled() {
                continue;
            }
            if !eligible(item) {
                if command == Command::Renumber {
                    numbering.rewrite(item, range, |_| false);
                }
                continue;
            }
            let before = rich_view::TextSnapshot::capture(ui.ctx(), body, item);
            let previous = item.text.clone();
            let changed = match command {
                Command::Renumber => numbering.rewrite(item, range, |_| ui.is_enabled()),
                Command::LinkTitles => {
                    let Some(update) = link_updates.remove(&document) else {
                        continue;
                    };
                    item.text = update.text;
                    item.rich_text = Some(update.rich);
                    true
                }
                _ => tidy_range(item, command, range, |_| ui.is_enabled()),
            };
            if !changed {
                continue;
            }
            if let Some(script) = &mut item.script {
                script.reconcile_text(&previous, &item.text);
            }
            item.mark_body_modified();
            entries.push((document, body, before));
            let old = scribbler::progress::Document {
                id: document,
                text: &previous,
                is_in_writing: in_writing,
                included: item.included,
            };
            let updated = scribbler::progress::Document {
                text: &item.text,
                ..old
            };
            targets
                .get_or_insert_with(Default::default)
                .record_edit(&old, &updated);
        }
        self.project.targets = targets;
        if entries.is_empty() {
            return false;
        }
        if !entries
            .iter()
            .any(|(document, _, _)| *document == editor.document)
            && let Some(item) = self.project.get(editor.document)
        {
            entries.push((
                editor.document,
                editor.body,
                rich_view::TextSnapshot::capture(ui.ctx(), editor.body, item),
            ));
        }
        self.shared_text_history
            .record_group(ui, &self.project, entries, command.action());
        if let Some(secondary) = editor.continuous {
            self.scrivenings_sessions[usize::from(secondary)].clear_spanning_selection();
        }
        self.find.clear_match();
        self.edited();
        ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
        true
    }
}

#[cfg(test)]
mod tests;
