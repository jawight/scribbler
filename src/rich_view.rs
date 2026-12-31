pub(super) mod inline_tables;
mod next_style;
pub(crate) mod ordinal;
pub(super) mod paragraph_movement;
pub(crate) mod sentence_capitalization;
pub(super) mod table_structure;

use crate::ToolbarIcon;
use crate::ui_language::tr;
use crate::page_view::Canvas;
use std::{
    collections::{HashMap, VecDeque},
    io::{self, Cursor},
    ops::Range,
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use uuid::Uuid;

use crate::{
    find_view::{RegexUndoHistory, RichUndoState},
    linguistic_focus, smart_clipboard,
};

use eframe::egui::{self, Color32, FontFamily, FontId, Id, Stroke, TextEdit, Ui, text::LayoutJob};
use scribbler::preferences::LineNumberSettings;
use scribbler::{
    organization::ReferenceTarget,
    preferences::TextPalette,
    project::Item,
    rich_text::{
        Annotation, AnnotationKind, CharacterFormat, DEFAULT_INLINE_ANNOTATION_COLOR, Equation,
        FormatChange, FormattingLibrary, IMAGE_MARKER, ImageSource, InlineImage, MAX_IMAGE_BYTES,
        ParagraphAlignment, ParagraphFormat, RevisionLevel, RevisionSettings, RichText, StyleKind,
        TableAlignment, TextColor, read_image_file,
    },
};

const BOLD_FAMILY: &str = "document-bold";
pub(super) const SCREENPLAY_FAMILY: &str = "screenplay";

pub(super) fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    #[cfg(target_os = "macos")]
    if let Ok(font) = std::fs::read("/System/Library/Fonts/Supplemental/Arial.ttf") {
        let fallback = "document-unicode-fallback";
        fonts
            .font_data
            .insert(fallback.into(), Arc::new(egui::FontData::from_owned(font)));
        for family in fonts.families.values_mut() {
            family.push(fallback.into());
        }
    }
    // The default emoji face predates some characters in imported manuscripts.
    // Use outlines here because the editor rasterizer does not draw bitmap emoji.
    let emoji = "document-outline-emoji";
    fonts.font_data.insert(
        emoji.into(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../resources/fonts/NotoEmoji.ttf"
        ))),
    );
    for family in fonts.families.values_mut() {
        family.push(emoji.into());
    }

    #[cfg(target_os = "macos")]
    if let Ok(font) = std::fs::read("/System/Library/Fonts/Supplemental/Arial Unicode.ttf") {
        let fallback = "document-cjk-fallback";
        fonts
            .font_data
            .insert(fallback.into(), Arc::new(egui::FontData::from_owned(font)));
        for family in fonts.families.values_mut() {
            family.push(fallback.into());
        }
    }

    if let Ok(font) = std::fs::read("/System/Library/Fonts/Supplemental/Arial Bold.ttf") {
        fonts.font_data.insert(
            BOLD_FAMILY.into(),
            Arc::new(egui::FontData::from_owned(font)),
        );
        let mut fallback = fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        fallback.insert(0, BOLD_FAMILY.into());
        fonts
            .families
            .insert(FontFamily::Name(BOLD_FAMILY.into()), fallback);
    }

    #[cfg(target_os = "macos")]
    {
        let directories = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .map(|home| home.join("Library/Fonts"))
            .into_iter()
            .chain([
                "/Library/Fonts".into(),
                "/System/Library/Fonts".into(),
                "/System/Library/Fonts/Supplemental".into(),
            ])
            .collect::<Vec<_>>();
        let font = [
            "Courier Prime.ttf",
            "CourierPrime-Regular.ttf",
            "Courier Prime.otf",
            "Courier.ttc",
            "Courier.ttf",
            "Courier New.ttf",
        ]
        .into_iter()
        .find_map(|name| {
            directories
                .iter()
                .find_map(|directory| std::fs::read(directory.join(name)).ok())
        });
        if let Some(font) = font {
            fonts.font_data.insert(
                SCREENPLAY_FAMILY.into(),
                Arc::new(egui::FontData::from_owned(font)),
            );
            let mut fallback = fonts.families[&FontFamily::Monospace].clone();
            fallback.insert(0, SCREENPLAY_FAMILY.into());
            fonts
                .families
                .insert(FontFamily::Name(SCREENPLAY_FAMILY.into()), fallback);
        }
    }

    ctx.set_fonts(fonts);
}

#[derive(Default)]
pub(super) struct RichEditor {
    annotation_body: String,
    annotation_footnote: bool,
    annotation_document: Option<Uuid>,
    inline_typing: Option<(Uuid, Id, AnnotationKind)>,
    equation_document: Option<Uuid>,
    equation_source: String,
    equation_edit: Option<EquationEdit>,
    equation_undo: RegexUndoHistory,
    pub(super) spelling: crate::spell_check::Session,
    pub(super) substitutions: scribbler::preferences::Substitutions,
    pub(super) superscript_ordinals: bool,
    pub(super) capitalize_sentences: bool,
    images: HashMap<Uuid, ImagePreview>,
    binder_image_documents: Option<Vec<scribbler::project::BinderImageDocument>>,
    pub(super) binder_image_action: Option<BinderImageAction>,
    image_error: Option<String>,
    pub(super) revision: Option<RevisionLevel>,
    pub(super) revision_settings: RevisionSettings,
    pub(super) session_revision_removal: Option<FormatChange>,
    pub(super) hide_markup: bool,
    style_name: String,
    style_kind: Option<StyleKind>,
    new_style: next_style::Settings,
    swatch_name: String,
    swatch_error: Option<String>,
    swatch_color: Option<[u8; 4]>,
}

pub(super) enum BinderImageAction {
    Insert {
        source: Uuid,
        range: Range<usize>,
        dropped: bool,
    },
    Reveal(Uuid),
    Reload(Uuid),
}

#[derive(Clone, Copy, Default)]
struct ReviewDisplay<'a> {
    hide_markup: bool,
    revision_settings: RevisionSettings,
    focus: Option<(&'a [Range<usize>], f32)>,
}

#[derive(Default)]
pub(super) struct TextHistory(HashMap<Uuid, EditHistory>);

#[derive(Default)]
pub(super) struct EditHistory {
    undo: VecDeque<TextEditEntry>,
    redo: Vec<TextEditEntry>,
}

struct TextEditEntry {
    document: Uuid,
    before: TextSnapshot,
    after: TextSnapshot,
    editor: Id,
    time: f64,
    action: Option<&'static str>,
    group: Option<std::sync::Arc<[(Uuid, Id)]>>,
    session_peers: Vec<TextEditEntry>,
}

impl TextEditEntry {
    fn matches(&self, item: &Item, redo: bool) -> bool {
        let current = if redo { &self.before } else { &self.after };
        self.document == item.id && current.matches(item)
    }
}

#[derive(Default)]
pub(super) struct AutomaticEdits {
    before_ordinal: Option<TextSnapshot>,
    before_spelling: Option<TextSnapshot>,
    before_capitalization: Option<TextSnapshot>,
}

impl AutomaticEdits {
    pub(super) fn reconcile_script(&mut self, before: &str) {
        for snapshot in [
            &mut self.before_ordinal,
            &mut self.before_spelling,
            &mut self.before_capitalization,
        ]
        .into_iter()
        .flatten()
        {
            snapshot.reconcile_script(before);
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct TextSnapshot {
    title: Option<String>,
    text: String,
    rich: Option<RichText>,
    script: Option<scribbler::scriptwriting::ScriptDocument>,
    cursor: Option<egui::text::CCursorRange>,
}

impl TextSnapshot {
    fn matches(&self, item: &Item) -> bool {
        self.title.as_ref().is_none_or(|title| *title == item.title)
            && self.text == item.text
            && self.rich == item.rich_text
            && self.script == item.script
    }

    pub(super) fn capture(ctx: &egui::Context, id: Id, item: &Item) -> Self {
        Self {
            title: None,
            text: item.text.clone(),
            rich: item.rich_text.clone(),
            script: item.script.clone(),
            cursor: TextEdit::load_state(ctx, id).and_then(|state| state.cursor.char_range()),
        }
    }

    pub(super) fn reconcile_script(&mut self, before: &str) {
        if let Some(script) = &mut self.script {
            script.reconcile_text(before, &self.text);
        }
    }

    pub(super) fn with_title(mut self, item: &Item) -> Self {
        self.title = Some(item.title.clone());
        self
    }

    fn capture_after(&self, ctx: &egui::Context, editor: Id, item: &Item) -> Self {
        let mut after = Self::capture(ctx, editor, item);
        if self.title.is_some() {
            after = after.with_title(item);
        }
        after
    }
}

impl TextHistory {
    pub(super) fn clear_document(&mut self, id: Uuid) {
        self.0.remove(&id);
    }

    pub(super) fn contains(&self, id: Uuid) -> bool {
        self.0.contains_key(&id)
    }

    pub(super) fn record(&mut self, ui: &egui::Ui, id: Id, item: &Item, before: TextSnapshot) {
        self.record_action(ui, id, item, before, None);
    }

    pub(super) fn record_action(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        item: &Item,
        before: TextSnapshot,
        action: Option<&'static str>,
    ) {
        self.record_frame(ui, id, item, before, action, AutomaticEdits::default());
    }

    pub(super) fn record_frame(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        item: &Item,
        before: TextSnapshot,
        action: Option<&'static str>,
        automatic_edits: AutomaticEdits,
    ) {
        if !before.matches(item)
            || automatic_edits.before_ordinal.is_some()
            || automatic_edits.before_spelling.is_some()
            || automatic_edits.before_capitalization.is_some()
        {
            self.0.entry(item.id).or_default().record_frame(
                ui,
                id,
                item,
                before,
                action,
                automatic_edits,
            );
        }
    }

    pub(super) fn record_group(
        &mut self,
        ui: &egui::Ui,
        project: &scribbler::project::Project,
        entries: Vec<(Uuid, Id, TextSnapshot)>,
        action: &'static str,
    ) {
        if entries.len() == 1 {
            let (document, editor, before) = entries.into_iter().next().unwrap();
            self.record_action(
                ui,
                editor,
                project.get(document).unwrap(),
                before,
                Some(action),
            );
            return;
        }
        let group: std::sync::Arc<[_]> = entries
            .iter()
            .map(|(id, editor, _)| (*id, *editor))
            .collect();
        let time = ui.input(|input| input.time);
        for (document, editor, before) in entries {
            let after = before.capture_after(ui.ctx(), editor, project.get(document).unwrap());
            let history = self.0.entry(document).or_default();
            if history.undo.len() == egui::util::undoer::Settings::default().max_undos {
                history.undo.pop_front();
            }
            history.redo.clear();
            history.undo.push_back(TextEditEntry {
                document,
                before,
                after,
                editor,
                time,
                action: Some(action),
                group: Some(group.clone()),
                session_peers: Vec::new(),
            });
        }
    }

    fn next(&self, document: Uuid, redo: bool) -> Option<&TextEditEntry> {
        self.0.get(&document)?.next(redo)
    }

    pub(super) fn grouped(&self, document: Uuid, redo: bool) -> bool {
        self.next(document, redo)
            .is_some_and(|entry| entry.group.is_some())
    }

    pub(super) fn can_replay_group(
        &self,
        project: &scribbler::project::Project,
        document: Uuid,
        redo: bool,
    ) -> bool {
        let Some(group) = self
            .next(document, redo)
            .and_then(|entry| entry.group.as_ref())
        else {
            return false;
        };
        group.iter().all(|(id, _)| {
            self.next(*id, redo)
                .and_then(|entry| entry.group.as_ref())
                .is_some_and(|other| std::sync::Arc::ptr_eq(group, other))
                && project
                    .get(*id)
                    .is_some_and(|item| self.can_replay(item, redo))
        })
    }

    pub(super) fn replay_group(
        &mut self,
        ui: &egui::Ui,
        project: &mut scribbler::project::Project,
        document: Uuid,
        redo: bool,
    ) -> bool {
        if !self.can_replay_group(project, document, redo) {
            return false;
        }
        let group = self.next(document, redo).unwrap().group.clone().unwrap();
        for (id, editor) in group.iter().copied() {
            let item = project.get_mut(id).unwrap();
            self.replay_entry(ui, editor, item, redo);
            item.mark_body_modified();
        }
        true
    }

    pub(super) fn action(&self, item: &Item, redo: bool) -> Option<&'static str> {
        self.0.get(&item.id)?.action(item, redo)
    }

    pub(super) fn can_replay(&self, item: &Item, redo: bool) -> bool {
        self.0
            .get(&item.id)
            .is_some_and(|history| history.can_replay(item, redo))
    }

    pub(super) fn replay(&mut self, ui: &egui::Ui, id: Id, item: &mut Item, redo: bool) -> bool {
        if self.grouped(item.id, redo) || !self.can_replay(item, redo) {
            return false;
        }
        self.replay_entry(ui, id, item, redo);
        true
    }

    fn replay_entry(&mut self, ui: &egui::Ui, id: Id, item: &mut Item, redo: bool) {
        self.0
            .get_mut(&item.id)
            .expect("history checked")
            .replay(ui, id, item, redo);
    }
}

impl EditHistory {
    pub(super) fn clear_document(&mut self, document: Uuid) {
        let separate = |entry: &TextEditEntry| {
            entry.document != document
                && entry
                    .session_peers
                    .iter()
                    .all(|peer| peer.document != document)
        };
        self.undo.retain(separate);
        self.redo.retain(separate);
    }

    pub(super) fn record_frame(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        item: &Item,
        before: TextSnapshot,
        action: Option<&'static str>,
        automatic_edits: AutomaticEdits,
    ) {
        let after = before.capture_after(ui.ctx(), id, item);
        let mut previous = before;
        let mut previous_action = action;
        for (snapshot, action) in [
            (automatic_edits.before_ordinal, ordinal::ACTION),
            (automatic_edits.before_spelling, "Spelling Correction"),
            (
                automatic_edits.before_capitalization,
                sentence_capitalization::ACTION,
            ),
        ] {
            if let Some(snapshot) = snapshot {
                self.record_transition(
                    ui,
                    id,
                    item.id,
                    previous,
                    snapshot.clone(),
                    previous_action,
                );
                previous = snapshot;
                previous_action = Some(action);
            }
        }
        self.record_transition(ui, id, item.id, previous, after, previous_action);
    }

    fn record_transition(
        &mut self,
        ui: &egui::Ui,
        id: Id,
        document: Uuid,
        before: TextSnapshot,
        after: TextSnapshot,
        action: Option<&'static str>,
    ) {
        if before.text == after.text
            && before.rich == after.rich
            && before.script == after.script
            && before.title == after.title
        {
            return;
        }
        let time = ui.input(|input| input.time);
        let continues_typing = action.is_none()
            && before.text != after.text
            && self.redo.is_empty()
            && ui.input(|input| {
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Text(_)))
            });
        self.redo.clear();
        if continues_typing
            && let Some(entry) = self.undo.back_mut()
            && entry.action.is_none()
            && entry.document == document
            && entry.editor == id
            && entry.before.text != entry.after.text
            && time - entry.time < 1.0
            && entry.after == before
        {
            entry.after = after;
            entry.time = time;
        } else {
            if self.undo.len() == egui::util::undoer::Settings::default().max_undos {
                self.undo.pop_front();
            }
            self.undo.push_back(TextEditEntry {
                document,
                before,
                after,
                editor: id,
                time,
                action,
                group: None,
                session_peers: Vec::new(),
            });
        }
    }

    pub(super) fn record_session_group(
        &mut self,
        ui: &egui::Ui,
        project: &scribbler::project::Project,
        entries: Vec<(Uuid, Id, TextSnapshot)>,
        action: &'static str,
    ) {
        let time = ui.input(|input| input.time);
        let mut entries = entries
            .into_iter()
            .map(|(document, editor, before)| TextEditEntry {
                after: before.capture_after(ui.ctx(), editor, project.get(document).unwrap()),
                document,
                editor,
                before,
                time,
                action: Some(action),
                group: None,
                session_peers: Vec::new(),
            });
        let Some(mut entry) = entries.next() else {
            return;
        };
        entry.session_peers = entries.collect();
        self.redo.clear();
        if self.undo.len() == egui::util::undoer::Settings::default().max_undos {
            self.undo.pop_front();
        }
        self.undo.push_back(entry);
    }

    pub(super) fn can_replay_session(
        &self,
        project: &scribbler::project::Project,
        redo: bool,
    ) -> bool {
        self.next(redo).is_some_and(|entry| {
            std::iter::once(entry)
                .chain(&entry.session_peers)
                .all(|entry| {
                    project
                        .get(entry.document)
                        .is_some_and(|item| entry.matches(item, redo))
                })
        })
    }

    pub(super) fn replay_session_group(
        &mut self,
        ui: &egui::Ui,
        project: &mut scribbler::project::Project,
        redo: bool,
    ) -> bool {
        if self
            .next(redo)
            .is_none_or(|entry| entry.session_peers.is_empty())
            || !self.can_replay_session(project, redo)
        {
            return false;
        }
        let entry = self.pop_replay(redo);
        for entry in std::iter::once(&entry).chain(&entry.session_peers) {
            let item = project.get_mut(entry.document).unwrap();
            entry.restore(ui, entry.editor, item, redo);
            item.mark_body_modified();
        }
        self.finish_replay(entry, redo);
        true
    }

    fn next(&self, redo: bool) -> Option<&TextEditEntry> {
        if redo {
            self.redo.last()
        } else {
            self.undo.back()
        }
    }

    pub(super) fn document(&self, redo: bool) -> Option<Uuid> {
        Some(self.next(redo)?.document)
    }

    pub(super) fn action(&self, item: &Item, redo: bool) -> Option<&'static str> {
        self.next(redo)
            .filter(|entry| entry.matches(item, redo))?
            .action
    }

    pub(super) fn can_replay(&self, item: &Item, redo: bool) -> bool {
        self.next(redo)
            .is_some_and(|entry| entry.matches(item, redo))
    }

    pub(super) fn replay(&mut self, ui: &egui::Ui, id: Id, item: &mut Item, redo: bool) {
        let entry = self.pop_replay(redo);
        entry.restore(ui, id, item, redo);
        self.finish_replay(entry, redo);
    }

    fn pop_replay(&mut self, redo: bool) -> TextEditEntry {
        if redo {
            self.redo.pop().expect("redo checked")
        } else {
            self.undo.pop_back().expect("undo checked")
        }
    }

    fn finish_replay(&mut self, entry: TextEditEntry, redo: bool) {
        if redo {
            self.undo.push_back(entry);
        } else {
            self.redo.push(entry);
        }
    }
}

impl TextEditEntry {
    fn restore(&self, ui: &egui::Ui, id: Id, item: &mut Item, redo: bool) {
        let target = if redo { &self.after } else { &self.before };
        if let Some(title) = &target.title {
            item.title.clone_from(title);
        }
        item.text.clone_from(&target.text);
        item.rich_text.clone_from(&target.rich);
        item.script.clone_from(&target.script);
        let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(target.cursor);
        state.clear_undoer();
        state.store(ui.ctx(), id);
        table_structure::restore_focus(ui, id, item.rich_text.as_ref());
    }
}

pub(super) enum PreservationCommand {
    Toggle(Range<usize>),
    DefaultFormatting,
}

impl PreservationCommand {
    pub(super) fn apply(self, ui: &egui::Ui, body: Id, item: &mut Item) -> bool {
        if !ui.is_enabled() || item.kind != scribbler::project::Kind::Text {
            return false;
        }
        let changed = match self {
            Self::Toggle(range) if range.is_empty() => {
                let marked = caret_preservation(ui.ctx(), body).unwrap_or_else(|| {
                    range.start.checked_sub(1).is_some_and(|byte| {
                        item.rich_text
                            .as_ref()
                            .is_some_and(|rich| rich.preserves_formatting_at(byte))
                    })
                });
                ui.data_mut(|data| data.insert_temp(body.with("preserve typing"), !marked));
                false
            }
            Self::Toggle(range) => item
                .rich_text
                .get_or_insert_with(Default::default)
                .toggle_preserved_formatting(&item.text, &[range]),
            Self::DefaultFormatting => item
                .rich_text
                .as_mut()
                .is_some_and(|rich| rich.convert_to_default_formatting(&item.text)),
        };
        ui.memory_mut(|memory| memory.request_focus(body));
        changed
    }
}

fn insert_menu(
    ui: &mut egui::Ui,
    contents: impl FnOnce(&mut egui::Ui, &dyn Fn(egui::Response) -> bool),
) {
    let button = ui.add(egui::Button::new("").min_size(egui::vec2(26.0, 0.0)));
    ToolbarIcon::Plus.paint(ui, &button);
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), "Insert")
    });
    let button = button.on_hover_text(tr("Insert"));
    let gesture_id = button.id.with("press menu");
    let (press_position, release_position) = ui.input(|input| {
        let mut press_position = None;
        let mut release_position = None;
        for event in &input.events {
            if let egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                ..
            } = event
            {
                if *pressed {
                    press_position = Some(*pos);
                    release_position = None;
                } else {
                    release_position = Some(*pos);
                }
            }
        }
        (press_position, release_position)
    });
    // A frame can receive pointer motion after either edge of the gesture.
    let pointer_open = button.enabled()
        && press_position.is_some_and(|pos| {
            button.interact_rect.contains(pos)
                && ui.ctx().layer_id_at(pos) == Some(button.layer_id)
        });
    let opened_by_press = ui.data_mut(|data| {
        if press_position.is_some() {
            data.insert_temp(gesture_id, pointer_open);
        }
        let tracked = data.get_temp::<bool>(gesture_id).unwrap_or(false);
        if release_position.is_some() {
            data.remove::<bool>(gesture_id);
        }
        tracked
    });
    let pending_drop = gesture_id.with("drop after sizing");
    let pass = ui.ctx().cumulative_pass_nr();
    let pending = ui.data_mut(|data| data.remove_temp::<(u64, egui::Pos2)>(pending_drop));
    let drag_release = release_position.filter(|_| opened_by_press).or_else(|| {
        pending
            .filter(|(sizing_pass, _)| *sizing_pass + 1 == pass && press_position.is_none())
            .map(|(_, position)| position)
    });
    let open = (pointer_open || (button.clicked() && !opened_by_press))
        .then_some(egui::SetOpenCommand::Toggle);
    let ctx = ui.ctx().clone();
    egui::Popup::menu(&button)
        .open_memory(open)
        .close_behavior(if drag_release.is_some() {
            egui::PopupCloseBehavior::IgnoreClicks
        } else {
            egui::PopupCloseBehavior::CloseOnClickOutside
        })
        .show(|ui| {
            // The popup's first layout is invisible and cannot receive a drop.
            if ui.is_sizing_pass() && let Some(pos) = drag_release {
                ui.data_mut(|data| data.insert_temp(pending_drop, (pass, pos)));
                ui.ctx().request_repaint();
            }
            let drop_position = std::cell::Cell::new(drag_release);
            contents(ui, &|choice| {
                let dropped = choice.enabled()
                    && drop_position.get().is_some_and(|pos| {
                        choice.interact_rect.contains(pos)
                            && (pointer_open || ctx.layer_id_at(pos) == Some(choice.layer_id))
                    });
                if dropped {
                    drop_position.set(None);
                }
                choice.clicked() || dropped
            });
        });
}

pub(super) fn preservation_menu(
    ui: &mut egui::Ui,
    body: Id,
    item: &Item,
) -> Option<PreservationCommand> {
    let cursor = cursor_bytes(ui.ctx(), body, &item.text);
    crate::editor_icon_menu(ui, ToolbarIcon::TextInitial, "Formatting", |ui| {
        let marked = cursor.as_ref().is_some_and(|range| {
            let preservation = |byte| {
                item.rich_text
                    .as_ref()
                    .is_some_and(|rich| rich.preserves_formatting_at(byte))
            };
            if range.is_empty() {
                caret_preservation(ui.ctx(), body)
                    .unwrap_or_else(|| range.start.checked_sub(1).is_some_and(preservation))
            } else {
                preservation(range.start)
            }
        });
        let editable = item.kind == scribbler::project::Kind::Text;
        let mut command = None;
        if ui
            .add_enabled(
                editable && cursor.is_some(),
                egui::Button::selectable(marked, tr("Preserve Formatting")),
            )
            .clicked()
        {
            command = cursor.map(PreservationCommand::Toggle);
        }
        if ui
            .add_enabled(
                editable && item.rich_text.is_some(),
                egui::Button::new(tr("Convert to Default Formatting")),
            )
            .clicked()
        {
            command = Some(PreservationCommand::DefaultFormatting);
        }
        if command.is_some() {
            ui.close();
        }
        command
    })
    .inner
    .flatten()
}

pub(super) fn caret_preservation(ctx: &egui::Context, body: Id) -> Option<bool> {
    ctx.data(|data| data.get_temp(body.with("preserve typing")))
}

pub(super) fn paint_preserved_formatting(
    ui: &egui::Ui,
    text: &str,
    rich: Option<&RichText>,
    output: &egui::text_edit::TextEditOutput,
    hide_markup: bool,
) {
    if hide_markup {
        return;
    }
    let Some(rich) = rich.filter(|rich| !rich.preserved_ranges().is_empty()) else {
        return;
    };
    let painter = ui.painter().with_clip_rect(output.text_clip_rect);
    let stroke = egui::Stroke::new(1.0_f32, ui.visuals().weak_text_color());
    let mut ranges = rich
        .preserved_ranges()
        .iter()
        .filter_map(|range| {
            let first = text.get(..range.start)?.chars().count();
            let len = text.get(range.clone())?.chars().count();
            Some(first..first + len)
        })
        .peekable();
    let mut start = 0;
    for row in &output.galley.rows {
        let end = start + row.char_count_excluding_newline();
        while let Some(range) = ranges.peek().filter(|range| range.start < end) {
            let from = range.start.max(start);
            let to = range.end.min(end);
            if from < to {
                let spans = if row.is_bidirectional() {
                    row.bidi_selection_spans((from - start)..(to - start))
                } else {
                    vec![row.x_offset(from - start)..row.x_offset(to - start)]
                };
                for span in spans {
                    let rect = egui::Rect::from_min_max(
                        egui::pos2(row.pos.x + span.start, row.min_y()),
                        egui::pos2(row.pos.x + span.end, row.max_y()),
                    )
                    .translate(output.galley_pos.to_vec2());
                    painter.rect_stroke(rect, 1.0, stroke, egui::StrokeKind::Inside);
                }
            }
            if range.end > end {
                break;
            }
            ranges.next();
        }
        start += row.char_count_including_newline();
    }
}

pub(super) fn history_shortcut(ui: &egui::Ui) -> Option<bool> {
    use egui::{Key, Modifiers};
    ui.input_mut(|input| {
        if input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || (!cfg!(target_os = "macos") && input.consume_key(Modifiers::COMMAND, Key::Y))
        {
            Some(true)
        } else if input.consume_key(Modifiers::COMMAND, Key::Z) {
            Some(false)
        } else {
            None
        }
    })
}

pub(super) enum EditorToolbar<'a> {
    Inline,
    Hidden,
    Shared(&'a mut Ui),
}

impl EditorToolbar<'_> {
    pub(super) fn show<R>(
        &mut self,
        inline: &mut Ui,
        add_contents: impl FnOnce(&mut Ui) -> R,
    ) -> Option<R> {
        match self {
            Self::Inline => Some(add_contents(inline)),
            Self::Shared(toolbar) => Some(add_contents(toolbar)),
            Self::Hidden => None,
        }
    }

    fn show_wrapped<R>(
        &mut self,
        inline: &mut Ui,
        add_contents: impl FnOnce(&mut Ui, &ToolbarLayout) -> R,
    ) -> Option<R> {
        self.show(inline, |ui| {
            let layout = ToolbarLayout::new(ui);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
                |ui| {
                    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                    add_contents(ui, &layout)
                },
            )
            .inner
        })
    }
}

// The editor lays out its title before the body draws the toolbar controls.
pub(super) struct ToolbarSlot {
    height_id: Id,
    reserved_height: f32,
    pub(super) ui: Ui,
}

impl ToolbarSlot {
    pub(super) fn reserve(ui: &mut Ui, id: Id, document: Uuid, script: bool) -> Self {
        let width = ui.available_width();
        let height_id = id.with((width.to_bits(), script));
        let reserved_height = ui.data(|data| data.get_temp::<f32>(height_id)).unwrap_or_else(|| {
            if script {
                ui.spacing().interact_size.y
            } else {
                prose_toolbar_height(ui)
            }
        });
        let (_, rect) = ui.allocate_space(egui::vec2(width, reserved_height));
        let toolbar = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("text toolbar", document))
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        Self { height_id, reserved_height, ui: toolbar }
    }

    pub(super) fn finish(self) -> egui::Rect {
        let rect = self.ui.min_rect();
        if (self.reserved_height - rect.height()).abs() > 0.5 {
            self.ui.data_mut(|data| data.insert_temp(self.height_id, rect.height()));
            self.ui.ctx().request_discard("Editor toolbar height changed");
        }
        rect
    }
}

const TOOLBAR_GROUP_MARGIN: egui::Margin = egui::Margin {
    left: 5,
    right: 5,
    top: 0,
    bottom: 4,
};
#[derive(Clone, Copy)]
enum ToolbarGroup {
    Text,
    Paragraph,
    Contents,
    Review,
}

impl ToolbarGroup {
    const ORDER: [Self; 4] = [Self::Text, Self::Paragraph, Self::Contents, Self::Review];

    fn spec(self) -> (&'static str, ToolbarIcon, usize) {
        match self {
            Self::Text => ("Text", ToolbarIcon::CaseSensitive, 4),
            Self::Paragraph => ("Paragraph", ToolbarIcon::Pilcrow, 4),
            Self::Contents => ("Contents", ToolbarIcon::SquareArrowUpRightExit, 2),
            Self::Review => ("Review", ToolbarIcon::SquarePen, 4),
        }
    }

    fn caption(self, ui: &Ui) -> std::sync::Arc<egui::Galley> {
        ui.painter().layout_no_wrap(
            tr(self.spec().0).to_owned(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().weak_text_color(),
        )
    }

    fn expanded_width(self, control_spacing: f32) -> f32 {
        let (_, _, columns) = self.spec();
        columns as f32 * 28.0
            + (columns - 1) as f32 * control_spacing
            + TOOLBAR_GROUP_MARGIN.sum().x
    }
}

const MIN_COLLAPSED_GROUP_WIDTH: f32 = 50.0;

struct ToolbarLayout {
    expanded_count: usize,
    widths: [f32; ToolbarGroup::ORDER.len()],
    control_spacing: egui::Vec2,
    group_height: f32,
    pane_width: f32,
}

impl ToolbarLayout {
    fn new(ui: &Ui) -> Self {
        let control_spacing = ui.spacing().item_spacing;
        let pane_width = ui.available_width();
        let mut expanded_count = ToolbarGroup::ORDER.len();
        let mut widths = ToolbarGroup::ORDER.map(|group| group.expanded_width(control_spacing.x));
        let mut total_width: f32 = widths.iter().sum();
        while total_width > pane_width && expanded_count > 0 {
            expanded_count -= 1;
            let caption_width = ToolbarGroup::ORDER[expanded_count].caption(ui).size().x;
            let collapsed_width = (caption_width.ceil() + TOOLBAR_GROUP_MARGIN.sum().x)
                .max(MIN_COLLAPSED_GROUP_WIDTH);
            total_width += collapsed_width - widths[expanded_count];
            widths[expanded_count] = collapsed_width;
        }
        let group_height = toolbar_group_rows_height(ui)
            + ui.text_style_height(&egui::TextStyle::Body)
            + TOOLBAR_GROUP_MARGIN.sum().y;
        Self {
            expanded_count,
            widths,
            control_spacing,
            group_height,
            pane_width,
        }
    }

    fn height(&self) -> f32 {
        let mut rows = 1;
        let mut occupied = 0.0;
        for width in self.widths.map(|width| width.min(self.pane_width)) {
            if occupied + width > self.pane_width {
                rows += 1;
                occupied = width;
            } else {
                occupied += width;
            }
        }
        rows as f32 * self.group_height
    }

    fn show_group(&self, ui: &mut Ui, group: ToolbarGroup, draw: impl FnOnce(&mut Ui)) {
        let (label, icon, _) = group.spec();
        let expanded_width = group.expanded_width(self.control_spacing.x);
        let expanded = (group as usize) < self.expanded_count;
        let width = self.widths[group as usize].min(self.pane_width);
        let controls = |ui: &mut Ui, width| {
            ui.spacing_mut().item_spacing = self.control_spacing;
            egui::Frame::new().inner_margin(TOOLBAR_GROUP_MARGIN).show(ui, |ui| {
                ui.set_width(width - TOOLBAR_GROUP_MARGIN.sum().x);
                let start = ui.cursor().top();
                let min_height = toolbar_group_rows_height(ui);
                draw(ui);
                ui.add_space((start + min_height - ui.cursor().top()).max(0.0));
                ui.weak(tr(label));
            });
        };
        let open_id = ui.make_persistent_id(("collapsed toolbar group", group as usize));
        let response = ui.allocate_ui_with_layout(
            egui::vec2(width, self.group_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                if expanded {
                    ui.data_mut(|data| data.remove::<bool>(open_id));
                    controls(ui, expanded_width);
                    return;
                }
                let button = ui.add_sized([width, self.group_height], egui::Button::new(""));
                let caption = group.caption(ui);
                let caption_top = button.rect.bottom()
                    - f32::from(TOOLBAR_GROUP_MARGIN.bottom)
                    - caption.size().y;
                let center_x = button.rect.center().x;
                let icon_center = egui::pos2(center_x, (button.rect.top() + caption_top) * 0.5);
                let tint = ui.style().interact(&button).fg_stroke.color;
                let image = icon.image(ui, tint);
                let painter = ui.painter().with_clip_rect(button.rect);
                image.paint_at(ui, egui::Rect::from_center_size(icon_center, egui::Vec2::splat(26.0)));
                painter.galley(
                    egui::pos2(center_x - caption.size().x * 0.5, caption_top),
                    caption,
                    tint,
                );
                button.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), tr(label))
                });
                // The panel has its own open state so its controls can open standard menus.
                let mut open = ui.data(|data| data.get_temp::<bool>(open_id)).unwrap_or(false);
                if button.clicked() {
                    open = !open;
                }
                let close_behavior = if egui::Popup::is_any_open(ui.ctx()) {
                    egui::PopupCloseBehavior::IgnoreClicks
                } else {
                    egui::PopupCloseBehavior::CloseOnClickOutside
                };
                egui::Popup::from_response(&button.on_hover_text(tr(label)))
                    .open_bool(&mut open)
                    .close_behavior(close_behavior)
                    .show(|ui| controls(ui, expanded_width));
                ui.data_mut(|data| data.insert_temp(open_id, open));
            },
        ).response;
        let rect = response.rect;
        if rect.left() > ui.max_rect().left() {
            ui.painter().vline(
                rect.left(),
                rect.y_range(),
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
        }
    }
}

fn toolbar_group_rows_height(ui: &Ui) -> f32 {
    2.0 * (ui.spacing().interact_size.y.max(24.0) + ui.spacing().item_spacing.y)
}

fn prose_toolbar_height(ui: &Ui) -> f32 {
    ToolbarLayout::new(ui).height()
}

#[derive(Clone, Copy)]
pub(super) enum BodyView<'a> {
    Pane {
        secondary: bool,
        scroll: crate::typewriter::Scroll,
        line_numbers: LineNumberSettings,
    },
    Continuous(
        LineNumberSettings,
        Option<(crate::typewriter::Scroll, crate::typewriter::Viewport)>,
    ),
    Pages(crate::page_view::View<'a>),
}

fn style_kind_label(kind: StyleKind) -> &'static str {
    match kind {
        StyleKind::Character => "Character",
        StyleKind::Paragraph => "Paragraph",
        StyleKind::ParagraphAndCharacter => "Paragraph and Character",
    }
}

impl RichEditor {
    pub(super) fn clear_document_history(&mut self, document: Uuid) {
        self.equation_undo.clear_document(document);
        self.spelling.clear_document_history(document);
    }

    pub(super) fn styles(
        &mut self,
        ui: &mut egui::Ui,
        item: &mut Item,
        body: Id,
        library: &mut FormattingLibrary,
    ) -> (bool, Option<(Uuid, CharacterFormat)>) {
        let cursor = cursor_bytes(ui.ctx(), body, &item.text);
        let selection = cursor.as_ref().filter(|range| !range.is_empty());
        let typing = cursor
            .as_ref()
            .filter(|range| range.is_empty())
            .and_then(|range| next_style::blank_typing(item, library, range.start));
        let sample = selection.and_then(|range| {
            item.rich_text
                .as_ref()
                .and_then(|rich| next_style::font_at(rich, range.start))
        });
        let current = selection.map(|range| {
            item.rich_text
                .as_ref()
                .map_or_else(CharacterFormat::default, |rich| rich.format_at(range.start))
        });
        let mut command = None;
        let mut rename = None;
        let mut settings = None;
        let mut remove = None;
        let mut changed = false;
        crate::editor_icon_menu(ui, ToolbarIcon::Paintbrush, "Styles", |ui| {
            ui.add_enabled_ui(cursor.is_some(), |ui| {
                for style in &library.styles {
                    ui.push_id(style.id, |ui| {
                        ui.horizontal(|ui| {
                            let label = match style.kind {
                                StyleKind::Character => &style.name,
                                StyleKind::Paragraph => {
                                    &tr("{name} (paragraph)").replace("{name}", &style.name)
                                }
                                StyleKind::ParagraphAndCharacter => {
                                    &tr("{name} (paragraph + character)").replace("{name}", &style.name)
                                }
                            };
                            let range = cursor
                                .as_ref()
                                .filter(|range| !range.is_empty() || style.kind.is_paragraph());
                            let active = typing
                                .as_ref()
                                .map(|attributes| attributes.character)
                                .or_else(|| {
                                    range.and_then(|range| {
                                        item.rich_text
                                            .as_ref()
                                            .map(|rich| rich.format_at(range.start))
                                    })
                                })
                                .is_some_and(|format| {
                                    format.named_style == Some(style.id)
                                        || format.paragraph_named_style == Some(style.id)
                                });
                            if ui
                                .add_enabled(
                                    range.is_some(),
                                    egui::Button::selectable(active, label),
                                )
                                .clicked()
                                && let Some(range) = range.cloned()
                            {
                                changed |= !crate::style_selection::queue(
                                    ui.ctx(),
                                    body,
                                    crate::style_selection::Change::Named(style.id),
                                ) && library.apply_style(
                                    style.id,
                                    item.rich_text.get_or_insert_with(Default::default),
                                    &item.text,
                                    range,
                                );
                                ui.memory_mut(|memory| memory.request_focus(body));
                                ui.close();
                            }
                            if ui.button(tr("Select All Style")).clicked() {
                                crate::style_selection::lookup(ui.ctx(), item.id, body, style.id);
                                ui.memory_mut(|memory| memory.request_focus(body));
                                ui.close();
                            }
                            ui.menu_button(tr("Rename"), |ui| {
                                let id = ui.make_persistent_id("style rename");
                                let mut name = ui
                                    .data(|data| data.get_temp::<String>(id))
                                    .unwrap_or_else(|| style.name.clone());
                                if ui
                                    .add(TextEdit::singleline(&mut name).hint_text(tr("Style name")))
                                    .changed()
                                {
                                    ui.data_mut(|data| data.insert_temp(id, name.clone()));
                                }
                                let name = name.trim();
                                if ui
                                    .add_enabled(!name.is_empty(), egui::Button::new(tr("Save")))
                                    .clicked()
                                {
                                    rename = Some((style.id, name.to_owned()));
                                    ui.data_mut(|data| data.remove_temp::<String>(id));
                                    ui.close();
                                }
                            });
                            ui.menu_button(tr("Redefine"), |ui| {
                                let id = ui.make_persistent_id("style settings");
                                let mut draft = ui
                                    .data(|data| data.get_temp::<next_style::Settings>(id))
                                    .unwrap_or_else(|| {
                                        next_style::Settings::existing(style, library)
                                    });
                                if style.kind.is_paragraph() {
                                    draft.draw(ui, library, false);
                                    ui.data_mut(|data| data.insert_temp(id, draft.clone()));
                                }
                                if ui
                                    .add_enabled(current.is_some(), egui::Button::new(tr("Save")))
                                    .clicked()
                                    && let Some(format) = current
                                {
                                    settings = Some((style.id, draft));
                                    command = Some((style.id, format));
                                    ui.data_mut(|data| data.remove::<next_style::Settings>(id));
                                    ui.memory_mut(|memory| memory.request_focus(body));
                                    ui.close();
                                }
                                if ui.button(tr("Delete Style")).clicked() {
                                    remove = Some(style.id);
                                    ui.data_mut(|data| data.remove::<next_style::Settings>(id));
                                    ui.close();
                                }
                            });
                        });
                    });
                }
                if !library.styles.is_empty() {
                    ui.separator();
                }
                ui.add(TextEdit::singleline(&mut self.style_name).hint_text(tr("Style name")));
                let kind = self.style_kind.get_or_insert(StyleKind::Character);
                crate::localized_labeled_combo(
                    ui,
                    "Style Type",
                    tr(style_kind_label(*kind)),
                    |ui| {
                        for option in [
                            StyleKind::Character,
                            StyleKind::Paragraph,
                            StyleKind::ParagraphAndCharacter,
                        ] {
                            ui.selectable_value(kind, option, tr(style_kind_label(option)));
                        }
                    },
                );
                if kind.is_paragraph() {
                    self.new_style.draw(ui, library, true);
                }
                let name = self.style_name.trim();
                let available = current.is_some()
                    && !name.is_empty()
                    && !library
                        .styles
                        .iter()
                        .any(|style| style.name.to_lowercase() == name.to_lowercase());
                if ui
                    .add_enabled(available, egui::Button::new(tr("Create from Selection")))
                    .clicked()
                    && let (Some(format), Some(range)) = (current, selection.cloned())
                {
                    let id = library.save_style(name, *kind, format);
                    if kind.is_paragraph() {
                        let paragraph = item
                            .rich_text
                            .as_ref()
                            .and_then(|rich| {
                                rich.paragraph_style_at(next_style::paragraph_start(
                                    item,
                                    range.start,
                                ))
                            })
                            .unwrap_or_default();
                        let style = library.styles.last_mut().expect("style just saved");
                        style.paragraph = Some(paragraph);
                        self.new_style.apply(style, sample.clone());
                    }
                    library.apply_style(
                        id,
                        item.rich_text.get_or_insert_with(Default::default),
                        &item.text,
                        range,
                    );
                    self.style_name.clear();
                    self.new_style = next_style::Settings::default();
                    changed = true;
                    ui.memory_mut(|memory| memory.request_focus(body));
                    ui.close();
                }
            });
        });
        if let Some((id, name)) = rename
            && let Some(style) = library.styles.iter_mut().find(|style| style.id == id)
            && style.name != name
        {
            style.name = name;
            changed = true;
        }
        if let Some((id, settings)) = settings
            && let Some(style) = library.styles.iter_mut().find(|style| style.id == id)
        {
            let before = style.clone();
            settings.apply(style, sample);
            changed |= *style != before;
        }
        if let Some(id) = remove {
            changed |= library.remove_style(id);
        }
        (changed, command)
    }

    pub(super) fn prepare_binder_images(
        &mut self,
        ctx: &egui::Context,
        project: &scribbler::project::Project,
        document: Uuid,
    ) {
        self.binder_image_action = None;
        self.binder_image_documents
            .get_or_insert_with(|| project.binder_image_documents());
        let Some(rich) = project
            .get(document)
            .and_then(|item| item.rich_text.as_ref())
        else {
            return;
        };
        for image in rich.images() {
            if matches!(image.source, ImageSource::Binder(_))
                && self
                    .images
                    .get(&image.id)
                    .and_then(|preview| preview.source.as_ref())
                    != Some(&image.source)
            {
                let preview =
                    ImagePreview::load_bytes(ctx, image, project.inline_image_bytes(image));
                self.images.insert(image.id, preview);
            }
        }
    }

    pub(super) fn clear_image_previews(&mut self) {
        self.images.clear();
        self.invalidate_binder_image_documents();
    }

    pub(super) fn invalidate_binder_image_preview(&mut self, item_id: Uuid) {
        self.images.retain(|_, preview| {
            !matches!(&preview.source, Some(ImageSource::Binder(source)) if source.item_id == item_id)
        });
    }

    pub(super) fn invalidate_binder_image_documents(&mut self) {
        self.binder_image_documents = None;
    }

    pub(super) fn reload_image(&mut self, ctx: &egui::Context, image: Uuid) {
        self.images.remove(&image);
        ctx.request_repaint();
    }

    #[cfg(test)]
    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        item: &mut Item,
        id: Id,
        view: BodyView<'_>,
        baseline: &mut String,
        controls: (
            &mut TextPalette,
            &mut FormattingLibrary,
            &RegexUndoHistory,
            Option<&mut AutomaticEdits>,
            bool,
            Option<&mut bool>,
            Option<crate::text_links::Toolbar<'_>>,
        ),
    ) -> (
        bool,
        bool,
        Option<scribbler::rich_text::TextLink>,
        Option<&'static str>,
        Option<(Uuid, CharacterFormat)>,
    ) {
        self.draw_with_toolbar(ui, item, id, view, EditorToolbar::Inline, baseline, controls)
    }

    pub(super) fn draw_with_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        item: &mut Item,
        id: Id,
        view: BodyView<'_>,
        mut toolbar: EditorToolbar<'_>,
        baseline: &mut String,
        (palette, formatting, regex_undo, mut automatic_edits, show_completion, list_edited, links): (
            &mut TextPalette,
            &mut FormattingLibrary,
            &RegexUndoHistory,
            Option<&mut AutomaticEdits>,
            bool,
            Option<&mut bool>,
            Option<crate::text_links::Toolbar<'_>>,
        ),
    ) -> (
        bool,
        bool,
        Option<scribbler::rich_text::TextLink>,
        Option<&'static str>,
        Option<(Uuid, CharacterFormat)>,
    ) {
        table_structure::observe_body(ui, id);
        let mut table_edit = item
            .rich_text
            .as_ref()
            .and_then(|rich| table_structure::shortcut(ui, id, rich, crate::beep));
        let (moved_paragraph, row_edit, action) = paragraph_movement::apply(ui, id, item, baseline);
        if moved_paragraph {
            baseline.clone_from(&item.text);
        }
        table_edit = row_edit.or(table_edit);
        let timestamp_edit = take_timestamp_edit(ui.ctx(), id);
        let mut changed = moved_paragraph;
        let mut palette_changed = false;
        let mut color_action = false;
        let mut opened_link = None;
        let reference_notes = crate::reference_panels::linked_comments::enabled(ui.ctx(), id);
        let cursor = if *baseline == item.text {
            cursor_bytes(ui.ctx(), id, &item.text)
        } else {
            None
        };
        let selection = cursor.clone().filter(|range| !range.is_empty());
        let single_range = !crate::style_selection::active(ui.ctx(), id);
        let can_insert = single_range && *baseline == item.text;
        let format = selection
            .as_ref()
            .and_then(|range| {
                item.rich_text
                    .as_ref()
                    .map(|rich| rich.format_at(range.start))
            })
            .unwrap_or_default();
        let settings = self.revision_settings;
        let mut list_command = (list_edited.is_some()
            && ui.memory(|memory| memory.has_focus(id))
            && ui.input_mut(|input| {
                input.modifiers == egui::Modifiers::SHIFT
                    && input.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter)
            }))
        .then_some(crate::list_edit::Command::SoftBreak);
        let (select_inline, style_update) = toolbar
            .show_wrapped(ui, |ui, layout| {
                let mut style_update = None;
                layout.show_group(ui, ToolbarGroup::Text, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_enabled_ui(selection.is_some(), |ui| {
                            let options = [
                                (
                                    tr("Bold"),
                                    ToolbarIcon::Bold,
                                    format.bold,
                                    FormatChange::Bold(!format.bold),
                                ),
                                (
                                    tr("Italic"),
                                    ToolbarIcon::Italic,
                                    format.italic,
                                    FormatChange::Italic(!format.italic),
                                ),
                                (
                                    tr("Underline"),
                                    ToolbarIcon::Underline,
                                    format.underline,
                                    FormatChange::Underline(!format.underline),
                                ),
                                (
                                    tr("Strike"),
                                    ToolbarIcon::Strikethrough,
                                    format.strikethrough,
                                    FormatChange::Strikethrough(!format.strikethrough),
                                ),
                            ];
                            for (label, icon, active, change) in options {
                                if icon.toggle(ui, label, single_range, active, label).clicked()
                                    && let Some(range) = selection.clone()
                                {
                                    changed |= item.rich_text.get_or_insert_with(Default::default).apply(
                                        &item.text,
                                        range.clone(),
                                        change,
                                    );
                                    if let Some(color) = revision_decoration_color(
                                        change,
                                        self.revision,
                                        self.revision_settings,
                                    ) {
                                        changed |= item
                                            .rich_text
                                            .as_mut()
                                            .unwrap()
                                            .apply(&item.text, range, color);
                                    }
                                    ui.ctx().memory_mut(|memory| memory.request_focus(id));
                                }
                            }
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.add_enabled_ui(selection.is_some(), |ui| {
                            let groups = [
                                (
                                    "Text Color",
                                    ToolbarIcon::Baseline,
                                    &mut palette.foreground,
                                    TextColor::rgb(157, 49, 54),
                                    FormatChange::Foreground as fn(Option<TextColor>) -> FormatChange,
                                ),
                                (
                                    "Highlight",
                                    ToolbarIcon::Highlighter,
                                    &mut palette.highlight,
                                    TextColor::rgb(255, 228, 125),
                                    FormatChange::Highlight,
                                ),
                            ];
                            for (name, icon, last, fallback, change) in groups {
                                let picked = crate::editor_icon_menu(ui, icon, name, |ui| {
                                    if ui.button(tr("Apply Last Color")).clicked() {
                                        ui.close();
                                        return Some(Some(last.unwrap_or(fallback)));
                                    }
                                    if ui.button(tr("Clear Color")).clicked() {
                                        ui.close();
                                        return Some(None);
                                    }
                                    for (label, color) in &palette.swatches {
                                        if ui
                                            .button(egui::RichText::new(label).background_color(
                                                convert_color(*color).gamma_multiply(0.30),
                                            ))
                                            .clicked()
                                        {
                                            ui.close();
                                            return Some(Some(*color));
                                        }
                                    }
                                    None
                                })
                                .inner
                                .flatten();
                                if let Some(color) = picked
                                    && let Some(range) = selection.clone()
                                {
                                    if color.is_some() && color != *last {
                                        *last = color;
                                        palette_changed = true;
                                    }
                                    let change = change(color);
                                    changed |= !crate::style_selection::queue(
                                        ui.ctx(),
                                        id,
                                        crate::style_selection::Change::Format(change),
                                    ) && item
                                        .rich_text
                                        .get_or_insert_with(Default::default)
                                        .apply(&item.text, range, change);
                                    color_action = true;
                                }
                            }
                        });
                        crate::editor_icon_menu(ui, ToolbarIcon::Palette, "Swatches", |ui| {
                            let mut remove = None;
                            for (name, color) in &palette.swatches {
                                ui.horizontal(|ui| {
                                    if ui.button(name).clicked() {
                                        self.swatch_name.clone_from(name);
                                        self.swatch_color =
                                            Some([color.red, color.green, color.blue, color.alpha]);
                                    }
                                    if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                                        remove = Some(name.clone());
                                    }
                                });
                            }
                            if let Some(name) = remove {
                                palette.swatches.retain(|(key, _)| key != &name);
                                palette_changed = true;
                            }
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.swatch_name)
                                        .hint_text(tr("Swatch name")),
                                );
                                ui.color_edit_button_srgba_unmultiplied(
                                    self.swatch_color.get_or_insert([157, 49, 54, 255]),
                                );
                            });
                            let name = self.swatch_name.trim();
                            let caption = if palette.swatches.iter().any(|(key, _)| key == name) {
                                tr("Update Swatch")
                            } else {
                                tr("Save Swatch")
                            };
                            if ui
                                .add_enabled(!name.is_empty(), egui::Button::new(caption))
                                .clicked()
                                && let Some([red, green, blue, alpha]) = self.swatch_color
                            {
                                palette.set_swatch(
                                    name,
                                    TextColor {
                                        red,
                                        green,
                                        blue,
                                        alpha,
                                    },
                                );
                                palette_changed = true;
                            }
                            #[cfg(target_os = "macos")]
                            {
                                ui.separator();
                                if ui.button(tr("Import Palette…")).clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter(tr("macOS Color List"), &["clr"])
                                        .pick_file()
                                {
                                    match palette.import_file(&path) {
                                        Ok(()) => {
                                            self.swatch_error = None;
                                            self.swatch_name.clear();
                                            self.swatch_color = None;
                                            palette_changed = true;
                                        }
                                        Err(error) => {
                                            self.swatch_error =
                                                Some(format!("Palette import failed: {error}"));
                                        }
                                    }
                                }
                                if ui.button(tr("Export Palette…")).clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter(tr("macOS Color List"), &["clr"])
                                        .set_file_name("Palette.clr")
                                        .save_file()
                                {
                                    self.swatch_error = palette
                                        .export_file(&path)
                                        .err()
                                        .map(|error| format!("Palette export failed: {error}"));
                                }
                            }
                        });
                    });
                });
                layout.show_group(ui, ToolbarGroup::Paragraph, |ui| {
                    use crate::list_edit::Command::*;

                    ui.horizontal_wrapped(|ui| {
                        if *baseline == item.text {
                            let (styled, command) = self.styles(ui, item, id, formatting);
                            changed |= styled;
                            style_update = command;
                        }
                        if let Some(command) = preservation_menu(ui, id, item) {
                            changed |= command.apply(ui, id, item);
                        }
                        if list_edited.is_some() {
                            if ToolbarIcon::List.action(ui, "Bullets", true).clicked() {
                                list_command = Some(Bullets);
                            }
                            crate::editor_menu(ui, "1.", "Numbering", |ui| {
                                for (label, action) in [
                                    ("Numbered", Numbered),
                                    ("Alphabetical", Alphabetic),
                                    ("Renumber Selection", Renumber),
                                ] {
                                    if ui.button(tr(label)).clicked() {
                                        list_command = Some(action);
                                        ui.close();
                                    }
                                }
                            });
                        }
                    });
                    if list_edited.is_some() {
                        ui.horizontal_wrapped(|ui| {
                            for (icon, label, action) in [
                                (ToolbarIcon::ListIndentIncrease, "Indent", Indent),
                                (ToolbarIcon::ListIndentDecrease, "Outdent", Outdent),
                                (ToolbarIcon::GapVertical, "Insert Soft Break", SoftBreak),
                                (ToolbarIcon::BookmarkOff, "Remove Markers", Remove),
                            ] {
                                if icon.action(ui, label, true).clicked() {
                                    list_command = Some(action);
                                }
                            }
                        });
                    }
                });
                layout.show_group(ui, ToolbarGroup::Contents, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        insert_menu(ui, |ui, activate| {
                            ui.add_enabled_ui(can_insert, |ui| {
                                ui.menu_button(tr("Insert LaTeX Source…"), |ui| {
                                    if self.equation_document != Some(item.id) {
                                        self.equation_document = Some(item.id);
                                        self.equation_source.clear();
                                    }
                                    ui.add(
                                        TextEdit::multiline(&mut self.equation_source)
                                            .font(egui::TextStyle::Monospace)
                                            .hint_text(tr("Equation source")),
                                    );
                                    if ui
                                        .add_enabled(
                                            !self.equation_source.trim().is_empty(),
                                            egui::Button::new(tr("Insert Editable Source")),
                                        )
                                        .clicked()
                                    {
                                        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id)
                                            .unwrap_or_default();
                                        let anchor =
                                            state.cursor.char_range().map_or(item.text.len(), |range| {
                                                item.text
                                                    .char_indices()
                                                    .nth(range.primary.index)
                                                    .map_or(item.text.len(), |(byte, _)| byte)
                                            });
                                        if let Some(cursor) =
                                            insert_equation(item, anchor, &self.equation_source)
                                        {
                                            self.equation_source.clear();
                                            baseline.clone_from(&item.text);
                                            changed = true;
                                            state.cursor.set_char_range(Some(
                                                egui::text::CCursorRange::one(egui::text::CCursor::new(
                                                    cursor,
                                                )),
                                            ));
                                            state.store(ui.ctx(), id);
                                            ui.ctx().memory_mut(|memory| memory.request_focus(id));
                                            ui.close();
                                        }
                                    }
                                });
                                if activate(ui.button(tr("Insert Equation Attachment…"))) {
                                    let anchor =
                                        cursor.as_ref().map_or(item.text.len(), |range| range.start);
                                    self.equation_edit = Some(EquationEdit::new(item, id, anchor));
                                    ui.close();
                                }
                            });
                            if activate(
                                ui.add_enabled(can_insert, egui::Button::new(tr("Insert Table")))
                                    .on_hover_text(tr("Insert before the cursor paragraph, or at the document end")),
                            ) {
                                let cursor = cursor_bytes(ui.ctx(), id, &item.text)
                                    .map_or(item.text.len(), |range| range.start);
                                let rich = item.rich_text.get_or_insert_with(Default::default);
                                let anchor = rich.table_paragraph_anchor(&item.text, cursor);
                                changed |= rich.insert_table_at(&item.text, anchor, 2, 2).is_some();
                                ui.close();
                            }
                            ui.add_enabled_ui(can_insert, |ui| {
                                ui.menu_button(tr("Insert Image"), |ui| {
                                    for (label, embed) in
                                        [(tr("Embed PNG or JPEG…"), true), (tr("Link PNG or JPEG…"), false)]
                                    {
                                        if activate(ui.button(label)) {
                                            ui.close();
                                            match self.insert_image(ui.ctx(), item, id, embed) {
                                                Ok(true) => {
                                                    changed = true;
                                                    baseline.clone_from(&item.text);
                                                    self.image_error = None;
                                                }
                                                Ok(false) => {}
                                                Err(error) => self.image_error = Some(error.to_string()),
                                            }
                                        }
                                    }
                                });
                            });
                            ui.menu_button(tr("Image Linked to Document"), |ui| {
                                let documents = self.binder_image_documents.as_deref().unwrap_or_default();
                                if documents.is_empty() {
                                    ui.add_enabled(false, egui::Button::new(tr("No Image Documents")));
                                }
                                for document in documents {
                                    if activate(ui.button(&document.title)) {
                                        ui.close();
                                        if *baseline != item.text || !ui.is_enabled() {
                                            crate::beep();
                                            break;
                                        }
                                        self.binder_image_action = Some(BinderImageAction::Insert {
                                            source: document.item_id,
                                            range: cursor
                                                .clone()
                                                .unwrap_or(item.text.len()..item.text.len()),
                                            dropped: false,
                                        });
                                        break;
                                    }
                                }
                            });
                            if let Some(rich) = &item.rich_text
                                && !rich.images().is_empty()
                                && activate(ui.button(tr("Reload Images")))
                            {
                                for image in rich.images() {
                                    self.images.remove(&image.id);
                                }
                                ui.ctx().request_repaint();
                            }
                        });
                        if let Some(links) = links {
                            *links.command = crate::text_links::menu(ui, id, item, links.targets);
                        }
                    });
                    let tables = item.rich_text.as_ref().filter(|rich| !rich.tables().is_empty());
                    if show_completion || tables.is_some() {
                        ui.horizontal_wrapped(|ui| {
                            if show_completion
                                && crate::project_completion::completion_button(ui).clicked()
                            {
                                crate::project_completion::CompletionUi::request_for(ui.ctx(), id);
                            }
                            if let Some(rich) = tables
                                && let Some(edit) = table_structure::editor_menu(ui, id, rich)
                            {
                                table_edit = Some(edit);
                            }
                        });
                    }
                });
                let mut select_inline = None;
                layout.show_group(ui, ToolbarGroup::Review, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if single_range && selection.is_some() && !reference_notes {
                            let selection = selection.clone();
                            crate::editor_icon_menu(ui, ToolbarIcon::PencilLine, "Add Annotation…", |ui| {
                                if self.annotation_document != Some(item.id) {
                                    self.annotation_document = Some(item.id);
                                    self.annotation_body.clear();
                                }
                                ui.checkbox(&mut self.annotation_footnote, tr("Footnote"));
                                let focus = id.with("annotation text");
                                let scale = crate::editor_zoom::temporary(
                                    ui,
                                    focus,
                                    focus,
                                    crate::editor_zoom::default_text(ui),
                                );
                                ui.add(
                                    TextEdit::multiline(&mut self.annotation_body)
                                        .id(focus)
                                        .font(crate::editor_zoom::body_font(ui, scale))
                                        .hint_text(tr("Annotation text")),
                                );
                                if ui
                                    .add_enabled(
                                        !self.annotation_body.trim().is_empty(),
                                        egui::Button::new(tr("Add")),
                                    )
                                    .clicked()
                                    && let Some(range) = selection
                                {
                                    let kind = if self.annotation_footnote {
                                        AnnotationKind::Footnote
                                    } else {
                                        AnnotationKind::Comment
                                    };
                                    changed |= item
                                        .rich_text
                                        .get_or_insert_with(Default::default)
                                        .add_annotation(
                                            &item.text,
                                            range,
                                            kind,
                                            std::mem::take(&mut self.annotation_body),
                                        )
                                        .is_some();
                                    ui.close();
                                }
                            });
                        }
                        for (kind, icon, label, select_label, modifiers, key, shortcut_label) in [
                            (
                                AnnotationKind::InlineFootnote,
                                ToolbarIcon::Captions,
                                tr("Inline Footnote"),
                                tr("Select Footnote"),
                                egui::Modifiers::CTRL | egui::Modifiers::ALT,
                                egui::Key::F,
                                "Control–Option–F",
                            ),
                            (
                                AnnotationKind::InlineAnnotation,
                                ToolbarIcon::PencilLine,
                                tr("Inline Annotation"),
                                tr("Select Annotation"),
                                egui::Modifiers::SHIFT | egui::Modifiers::COMMAND,
                                egui::Key::A,
                                "Shift–Command–A",
                            ),
                        ] {
                            let note_at_cursor = cursor.as_ref().and_then(|range| {
                                let rich = item.rich_text.as_ref()?;
                                let mut notes = rich.annotations().iter().filter(|note| note.kind == kind);
                                notes
                                    .clone()
                                    .find(|note| {
                                        note.range.contains(&range.start) && range.end <= note.range.end
                                    })
                                    .or_else(|| {
                                        notes.find(|note| range.is_empty() && note.range.end == range.start)
                                    })
                                    .map(|note| note.range.clone())
                            });
                            let mode = (item.id, id, kind);
                            let selected = if selection.is_some() {
                                note_at_cursor.is_some()
                            } else {
                                self.inline_typing == Some(mode)
                            };
                            let shortcut = ui.memory(|memory| memory.has_focus(id))
                                && ui.input_mut(|input| input.consume_key(modifiers, key));
                            let tooltip = format!("{label} ({shortcut_label})");
                            if icon.toggle(ui, label, single_range, selected, &tooltip).clicked()
                                || (shortcut && single_range)
                            {
                                if let Some(range) = selection.clone() {
                                    let rich = item.rich_text.get_or_insert_with(Default::default);
                                    let toggled =
                                        rich.toggle_inline_annotation(&item.text, range.clone(), kind);
                                    changed |= toggled;
                                    if toggled
                                        && kind == AnnotationKind::InlineAnnotation
                                        && formatting.last_inline_annotation_color.is_some()
                                    {
                                        rich.recolor_inline_annotations(
                                            &item.text,
                                            range,
                                            formatting.last_inline_annotation_color,
                                        );
                                    }
                                } else {
                                    self.inline_typing = (self.inline_typing != Some(mode)).then_some(mode);
                                }
                                ui.memory_mut(|memory| memory.request_focus(id));
                            }
                            if note_at_cursor.is_some() && ui.button(select_label).clicked() {
                                select_inline = note_at_cursor;
                            }
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        crate::editor_icon_menu(ui, ToolbarIcon::Palette, "Annotation Color", |ui| {
                            let current = formatting
                                .last_inline_annotation_color
                                .unwrap_or(DEFAULT_INLINE_ANNOTATION_COLOR);
                            let mut selected = None;
                            for (name, color) in [
                                (tr("Orange"), TextColor::rgb(190, 85, 15)),
                                (tr("Gold"), TextColor::rgb(155, 115, 10)),
                                (tr("Green"), TextColor::rgb(32, 125, 75)),
                                (tr("Teal"), TextColor::rgb(17, 113, 120)),
                                (tr("Blue"), TextColor::rgb(45, 99, 185)),
                                (tr("Purple"), TextColor::rgb(125, 70, 170)),
                                (tr("Pink"), TextColor::rgb(180, 59, 113)),
                            ] {
                                let label =
                                    egui::RichText::new(format!("●  {name}")).color(convert_color(color));
                                if ui.selectable_label(current == color, label).clicked() {
                                    selected = Some(Some(color));
                                    ui.close();
                                }
                            }
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label(tr("Custom"));
                                let mut rgba = [current.red, current.green, current.blue, current.alpha];
                                if ui.color_edit_button_srgba_unmultiplied(&mut rgba).changed() {
                                    let [red, green, blue, alpha] = rgba;
                                    selected = Some(Some(TextColor {
                                        red,
                                        green,
                                        blue,
                                        alpha,
                                    }));
                                }
                            });
                            if ui.button(tr("Use Default Red")).clicked() {
                                selected = Some(None);
                                ui.close();
                            }
                            if let Some(color) = selected {
                                formatting.last_inline_annotation_color = color;
                                if let (Some(range), Some(rich)) = (cursor.clone(), item.rich_text.as_mut())
                                {
                                    changed |= rich.recolor_inline_annotations(&item.text, range, color);
                                }
                            }
                        });
                        let current_selection_color = settings.can_remove_current(
                            self.revision,
                            selection.as_ref(),
                            item.rich_text.as_ref().map_or(&[], RichText::spans),
                        );
                        if let Some(change) = revision_menu(
                            ui,
                            id,
                            &mut self.revision,
                            settings,
                            selection.is_some(),
                            current_selection_color,
                        ) {
                            if selection.is_none() && matches!(view, BodyView::Continuous(..)) {
                                self.session_revision_removal = Some(change);
                            } else if let Some(range) = selection {
                                changed |= !crate::style_selection::queue(
                                    ui.ctx(),
                                    id,
                                    crate::style_selection::Change::Format(change),
                                ) && item
                                    .rich_text
                                    .get_or_insert_with(Default::default)
                                    .apply(&item.text, range, change);
                            } else {
                                changed |= apply_session_revision(item, change);
                            }
                        }
                    });
                });
                (select_inline, style_update)
            })
            .unwrap_or_default();
        if let Some(error) = &self.swatch_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(error) = &self.image_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }

        let linguistic = linguistic_focus::emphasis(ui.ctx(), id);
        let revision = self.revision;
        let inline_typing = self.inline_typing.and_then(|(document, editor, kind)| {
            (document == item.id && editor == id).then_some(kind)
        });
        let hide_markup = self.hide_markup;
        let preserve_typing = caret_preservation(ui.ctx(), id);
        if *baseline != item.text {
            if let Some(rich) = &mut item.rich_text {
                rich.reconcile(baseline, &item.text);
            }
            baseline.clone_from(&item.text);
        }
        if let (Some(command), Some(list_edited)) = (list_command, list_edited)
            && apply_list_command(ui, id, item, command)
        {
            baseline.clone_from(&item.text);
            *list_edited = true;
            changed = true;
        }

        let (line_numbers, scroll) = match view {
            BodyView::Pane {
                line_numbers,
                scroll,
                ..
            } => (line_numbers, scroll),
            BodyView::Continuous(line_numbers, tracking) => (
                line_numbers,
                tracking.map_or_else(Default::default, |(scroll, _)| scroll),
            ),
            BodyView::Pages(_) => Default::default(),
        };
        let scale = crate::editor_zoom::configured(ui, id).map_or(1.0, |(scale, _)| scale);
        let mut draw_body = |ui: &mut egui::Ui, canvas: Option<&Canvas<'_>>, viewport| {
            let page_state = canvas.map(|canvas| {
                let background = ui.painter().add(egui::Shape::Noop);
                (background, canvas.prepare(ui, id, &item.text))
            });
            self.spelling.prepare_undo(ui, id, item);
            let style_edit =
                (ui.is_enabled() && !reference_notes && ui.memory(|memory| memory.has_focus(id)))
                    .then(|| next_style::Edit::prepare(ui, item, formatting, cursor.as_ref()))
                    .flatten();
            let clipboard_edit = smart_clipboard::prepare(
                ui,
                id,
                &item.text,
                item.rich_text.as_ref(),
                false,
                &formatting.styles,
            );
            let restored = self
                .equation_undo
                .restore(ui, id, item)
                .or_else(|| regex_undo.restore(ui, id, item))
                .or_else(|| self.spelling.restore(ui, id, item))
                .map(|(target, snapshot)| (target.to_owned(), snapshot.clone()));
            let restored = restored
                .as_ref()
                .map(|(target, snapshot)| (target.as_str(), snapshot));
            let rich = &item.rich_text;
            let mut previews = HashMap::new();
            if let Some(rich) = rich {
                if self.images.len() > 64 {
                    self.images
                        .retain(|id, _| rich.images().iter().any(|image| image.id == *id));
                }
                for image in rich.images() {
                    if matches!(image.source, ImageSource::Binder(_))
                        && !self.images.contains_key(&image.id)
                    {
                        let fallback = ImagePreview::load(ui.ctx(), image);
                        previews.insert(image.id, fallback);
                        continue;
                    }
                    let preview = self.images.entry(image.id).or_default();
                    if preview.source.as_ref() != Some(&image.source) {
                        *preview = ImagePreview::load(ui.ctx(), image);
                    }
                    previews.insert(image.id, preview.clone());
                }
            }
            let display = |text: &str| {
                let clipboard = clipboard_edit
                    .as_ref()
                    .filter(|edit| edit.matches(baseline, text));
                if let Some((_, snapshot)) = restored.filter(|(target, _)| *target == text) {
                    return snapshot.clone();
                }
                if text == baseline && clipboard.is_none() {
                    return None;
                }
                let mut adjusted = rich.clone();
                if adjusted.is_some()
                    || revision.is_some()
                    || inline_typing.is_some()
                    || preserve_typing == Some(true)
                    || clipboard.is_some()
                {
                    let adjusted = adjusted.get_or_insert_with(Default::default);
                    let edit_cursor = clipboard
                        .and_then(|edit| edit.deletion.clone())
                        .or_else(|| cursor.clone());
                    let inserted =
                        adjusted.reconcile_typing(baseline, text, revision, settings, edit_cursor);
                    if let (Some(range), Some(preserve)) = (&inserted, preserve_typing) {
                        adjusted.set_preserved_typing(text, range.clone(), preserve);
                    }
                    if clipboard.is_none()
                        && let (Some(edit), Some(inserted)) = (&style_edit, &inserted)
                        && let Some(styled) = edit.apply(adjusted, text, inserted)
                        && let Some(level) = revision
                    {
                        adjusted.apply(
                            text,
                            styled,
                            FormatChange::Foreground(Some(settings.color(level))),
                        );
                    }
                    if let Some(edit) = clipboard {
                        if let Some(paste) = &edit.paste {
                            if edit.padded
                                || (!edit.match_style
                                    && paste.rich.as_ref().is_some_and(|fragment| {
                                        !fragment.list_prefixes().is_empty()
                                    }))
                            {
                                *adjusted = edit.apply_rich(baseline, rich.as_ref());
                            } else if edit.match_style {
                                let inserted =
                                    edit.selection.start..edit.selection.start + paste.text.len();
                                *adjusted = edit.apply_rich(baseline, rich.as_ref());
                                adjusted.apply_pasted_inline_marks(text, inserted, &[]);
                            } else if let Some(fragment) = &paste.rich {
                                let inserted =
                                    edit.selection.start..edit.selection.start + paste.text.len();
                                adjusted.apply_pasted_inline_marks(
                                    text,
                                    inserted,
                                    &fragment.inline_marks(0..paste.text.len()),
                                );
                            }
                        }
                    } else if let (Some(inserted), Some(kind)) = (inserted, inline_typing) {
                        let color = if kind == AnnotationKind::InlineAnnotation {
                            formatting.last_inline_annotation_color
                        } else {
                            None
                        };
                        adjusted.extend_inline_annotation(text, inserted, kind, color);
                    }
                }
                adjusted
            };
            let mut inline_tables = inline_tables::InlineTables::default();
            let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, width| {
                let text = buffer.as_str();
                let adjusted = display(text);
                let focus = linguistic
                    .as_ref()
                    .map(|(emphasis, fade)| (emphasis.ranges(text), *fade));
                let mut layout = job(
                    ui,
                    text,
                    adjusted.as_ref().or(rich.as_ref()),
                    &previews,
                    canvas.map_or(width / scale, |canvas| canvas.text_width() / canvas.scale()),
                    ReviewDisplay {
                        hide_markup,
                        revision_settings: settings,
                        focus: focus
                            .as_ref()
                            .map(|(ranges, fade)| (ranges.as_ref(), *fade)),
                    },
                );
                if let Some(rich) = adjusted.as_ref().or(rich.as_ref()) {
                    if rich
                        .spans()
                        .iter()
                        .any(|span| bidi_direction(span.format.writing_direction).is_some())
                        || rich
                            .paragraph_styles()
                            .iter()
                            .any(|style| bidi_direction(style.format.writing_direction).is_some())
                    {
                        layout_bidi(ui, &mut layout, Some(rich));
                    }
                    layout_paragraphs(
                        ui,
                        &mut layout,
                        rich.paragraph_styles()
                            .iter()
                            .map(|style| (style.start, style.format.clone(), false)),
                    );
                }
                self.spelling.underline(ui.ctx(), id, text, &mut layout);
                crate::search_highlights::paint(ui, id, &mut layout);
                let rich = adjusted.as_ref().or(rich.as_ref());
                let galley = if let Some(canvas) = canvas {
                    canvas.layout_job(ui, layout)
                } else {
                    crate::editor_zoom::scale_job(&mut layout, scale);
                    layout.wrap.max_width = width;
                    ui.fonts_mut(|fonts| fonts.layout_job(layout))
                };
                inline_tables.layout(ui, galley, text, rich, canvas, true)
            };
            let gutter = line_numbers
                .enabled
                .then(|| crate::line_numbering::Gutter::new(ui, &item.text, line_numbers));
            let input = scroll.before(ui, id);
            let context_selection = crate::selection_as_title::secondary_click_selection(ui, id);
            let cursor_before_click = ui
                .input(|input| input.pointer.primary_pressed())
                .then(|| TextEdit::load_state(ui.ctx(), id)?.cursor.char_range())
                .flatten();
            let mut ordinal_insertions = ordinal::Insertions::default();
            let mut sentence_insertions = sentence_capitalization::Insertions::default();
            let track_automatic = automatic_edits.is_some() && restored.is_none();
            let allow_capitalization = self.capitalize_sentences && !item.script_mode();
            let committed_input = ui.input(|input| {
                input
                    .events
                    .iter()
                    .rev()
                    .find_map(|event| match event {
                        egui::Event::Ime(egui::ImeEvent::Preedit(_)) => Some(false),
                        egui::Event::Ime(egui::ImeEvent::Commit(_)) => Some(true),
                        _ => None,
                    })
                    .unwrap_or(true)
            });
            let mut output = crate::smart_typography::edit_with_insertions(
                ui,
                id,
                &mut item.text,
                self.substitutions,
                timestamp_edit,
                crate::smart_typography::Insertions {
                    ordinals: (self.superscript_ordinals && track_automatic)
                        .then_some(&mut ordinal_insertions),
                    sentences: (allow_capitalization && track_automatic && committed_input)
                        .then_some(&mut sentence_insertions),
                },
                |ui, text| {
                    let mut editor = TextEdit::multiline(text)
                        .desired_width(f32::INFINITY)
                        .desired_rows(if matches!(view, BodyView::Continuous(..)) {
                            1
                        } else {
                            16
                        })
                        .frame(egui::Frame::NONE)
                        .id(id)
                        .clipboard_cut(clipboard_edit.as_ref().and_then(|edit| edit.cut.clone()))
                        .clipboard_undo(true)
                        .layouter(&mut layouter);
                    if canvas.is_some() {
                        editor = editor.margin(egui::Margin::ZERO);
                    } else if let Some(gutter) = &gutter {
                        editor = editor.frame(egui::Frame::NONE.inner_margin(gutter.margin()));
                    }
                    with_revision_caret(ui, revision.map(|level| settings.color(level)), |ui| {
                        editor.show(ui)
                    })
                },
            );
            crate::selection_as_title::restore_secondary_click_selection(
                ui.ctx(),
                id,
                &mut output,
                context_selection,
            );
            if let (Some(canvas), Some((background, selection))) = (canvas, page_state) {
                canvas.finish(ui, id, &mut output, background, selection);
            }
            if matches!(view, BodyView::Continuous(..)) {
                crate::scrivenings::remember_body_layout(ui, id, &output);
            }
            scroll.after(ui, viewport, input, &output);
            crate::find_view::scroll_to_match(ui, &output);
            if let Some((_, snapshot)) = restored.filter(|(target, _)| *target == item.text) {
                changed |= item.rich_text != *snapshot;
                item.rich_text.clone_from(snapshot);
            } else if let Some(adjusted) = display(&item.text) {
                changed |= item.rich_text.as_ref() != Some(&adjusted);
                item.rich_text = Some(adjusted);
            }
            paint_preserved_formatting(
                ui,
                &item.text,
                item.rich_text.as_ref(),
                &output,
                hide_markup,
            );
            if let Some(edits) = automatic_edits.as_deref_mut()
                && output.response.changed()
            {
                for suffix in ordinal_insertions.ranges() {
                    let before = edits
                        .before_ordinal
                        .is_none()
                        .then(|| TextSnapshot::capture(ui.ctx(), id, item));
                    if ordinal::apply(item, suffix, |_| ui.is_enabled()) {
                        if let Some(before) = before {
                            edits.before_ordinal = Some(before);
                        }
                        ui.ctx().request_repaint();
                        changed = true;
                    }
                }
            }
            let spelling_changed = self.spelling.after_edit(
                ui,
                id,
                item,
                (!timestamp_edit).then_some(baseline.as_str()),
                &output,
                automatic_edits
                    .as_deref_mut()
                    .map(|edits| &mut edits.before_spelling),
            );
            if spelling_changed && let Some(state) = TextEdit::load_state(ui.ctx(), id) {
                output.cursor_range = state.cursor.char_range();
                output.state = state;
            }
            let capitalized = if let Some(edits) = automatic_edits.as_deref_mut()
                && output.response.changed()
                && (!spelling_changed || edits.before_spelling.is_some())
            {
                sentence_insertions.apply(ui, id, item, &mut output, edits)
            } else {
                false
            };
            changed |= spelling_changed || capitalized;
            linguistic_focus::observe_editor(ui, id, &item.text);
            if output.response.changed() || spelling_changed {
                baseline.clone_from(&item.text);
            }
            if let Some(gutter) = &gutter {
                let soft_breaks = item
                    .rich_text
                    .as_ref()
                    .map_or(&[][..], RichText::soft_breaks);
                gutter.paint(ui, &item.text, soft_breaks, &output);
            }
            if ui.is_enabled()
                && let Some(payload) = output.response.dnd_release_payload::<crate::BinderDrag>()
                && payload.source == ui.ctx().viewport_id()
            {
                if let ([source], Some(pointer)) = (
                    payload.ids.as_slice(),
                    ui.input(|input| input.pointer.hover_pos()),
                ) {
                    let index = output
                        .galley
                        .cursor_from_pos(pointer - output.galley_pos)
                        .index;
                    let anchor = crate::char_byte(&item.text, index).unwrap_or(item.text.len());
                    self.binder_image_action = Some(BinderImageAction::Insert {
                        source: *source,
                        range: anchor..anchor,
                        dropped: true,
                    });
                } else {
                    crate::beep();
                }
            }
            if let Some(rich) = item.rich_text.as_mut() {
                if output
                    .response
                    .drag_started_by(egui::PointerButton::Primary)
                    && let Some(origin) = ui.input(|input| input.pointer.press_origin())
                    && let Some(byte) = byte_at_position(&item.text, &output, origin)
                    && let Some(link) = rich.links().iter().find(|link| link.range.contains(&byte))
                    && let ReferenceTarget::Item(target) = &link.target
                {
                    crate::copyholders::external::DocumentLinkDrag::start(ui.ctx(), *target);
                }
                if let Some(link) = proof_link_at_pointer(&item.text, rich, &output) {
                    if output.response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if output.response.clicked() {
                        opened_link = Some(link.clone());
                    }
                }
                if !hide_markup {
                    paint_linked_note_anchors(ui, &item.text, rich, &output);
                }
                if !hide_markup
                    && output.response.hovered()
                    && let Some(byte) = byte_at_pointer(&item.text, &output)
                    && (reference_notes
                        || rich.links().iter().all(|link| !link.range.contains(&byte)))
                    && let Some(note) = rich
                        .annotations()
                        .iter()
                        .find(|note| !note.kind.is_inline() && note.range.contains(&byte))
                {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if output.response.clicked() {
                        crate::reference_panels::linked_comments::anchor_clicked(
                            ui,
                            id,
                            note.id,
                            output.response.interact_pointer_pos(),
                        );
                    }
                }
                let scale = canvas.map_or(scale, crate::page_view::Canvas::scale);
                if let Some(image) = paint_images(
                    ui,
                    &item.text,
                    rich,
                    &previews,
                    &output,
                    scale,
                    &mut self.binder_image_action,
                ) {
                    self.equation_edit = EquationEdit::reopen(item.id, id, image);
                }
                let cursor = output
                    .cursor_range
                    .and_then(|range| {
                        crate::char_byte(&item.text, range.as_sorted_char_range().start)
                    })
                    .or_else(|| cursor_bytes(ui.ctx(), id, &item.text).map(|range| range.start))
                    .unwrap_or(item.text.len());
                changed |= inline_tables.show(
                    ui,
                    rich,
                    &item.text,
                    (cursor, cursor_before_click),
                    &output,
                    (&mut table_edit, &formatting.styles, !hide_markup),
                );
                changed |= tables_with_filter(
                    ui,
                    rich,
                    &item.text,
                    cursor,
                    id,
                    (&mut table_edit, &formatting.styles, !hide_markup),
                    |table| !inline_tables.contains(table),
                );
                let target = if hide_markup || reference_notes {
                    None
                } else {
                    let (removed, target) = annotation_list(ui, rich, &item.text, true, false);
                    changed |= removed;
                    target
                };
                if let Some(range) = target.or_else(|| select_inline.clone())
                    && let Some(prefix) = item.text.get(..range.start)
                    && let Some(anchor) = item.text.get(range)
                {
                    let start = prefix.chars().count();
                    let end = start + anchor.chars().count();
                    let mut state = output.state;
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(start),
                            egui::text::CCursor::new(end),
                        )));
                    state.store(ui.ctx(), id);
                    ui.memory_mut(|memory| memory.request_focus(id));
                    let caret = output
                        .galley
                        .pos_from_cursor(egui::text::CCursor::new(start))
                        .translate(output.galley_pos.to_vec2());
                    ui.scroll_to_rect(caret, Some(egui::Align::Center));
                }
            }
            if editor_context_menu(ui, &output.response, id, item) {
                baseline.clone_from(&item.text);
                changed = true;
            }
        };
        match view {
            BodyView::Continuous(_, tracking) => {
                draw_body(ui, None, tracking.map(|(_, viewport)| viewport))
            }
            BodyView::Pages(view) => crate::page_view::draw(ui, id, view, |ui, canvas| {
                draw_body(ui, Some(canvas), None);
            }),
            BodyView::Pane { secondary, .. } => {
                crate::typewriter::show(ui, ("document", secondary), |ui, viewport| {
                    draw_body(ui, None, Some(viewport));
                });
            }
        }
        if let Some(edit) = self.equation_edit.as_mut().filter(|edit| edit.editor == id) {
            if item.id != edit.document {
                self.equation_edit = None;
            } else {
                match edit.show(ui.ctx()) {
                    EquationAction::Pending => {}
                    EquationAction::Cancel => self.equation_edit = None,
                    EquationAction::Save => match edit.commit(item) {
                        Some((before, after)) => {
                            self.equation_undo
                                .record_edit(ui.ctx(), id, item, before, after);
                            baseline.clone_from(&item.text);
                            changed = true;
                            self.equation_edit = None;
                        }
                        None => {
                            edit.error =
                                Some("The original editing position is unavailable.".into())
                        }
                    },
                }
            }
        }
        if moved_paragraph || color_action {
            // The popup click may have surrendered text focus during widget interaction.
            ui.memory_mut(|memory| memory.request_focus(id));
            ui.ctx().request_repaint();
        }
        paragraph_movement::observe(ui, id, item.id);
        (
            changed,
            palette_changed,
            table_structure::take_open_link(ui, id).or(opened_link),
            action,
            style_update,
        )
    }

    fn insert_image(
        &mut self,
        ctx: &egui::Context,
        item: &mut Item,
        editor: Id,
        embed: bool,
    ) -> io::Result<bool> {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg"])
            .pick_file()
        else {
            return Ok(false);
        };
        let bytes = read_image_file(&path)?;
        let preview = decode_image(&bytes)?;
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let source = if embed {
            ImageSource::Embedded(STANDARD.encode(bytes).into())
        } else {
            ImageSource::Linked(path)
        };
        let mut state = egui::text_edit::TextEditState::load(ctx, editor).unwrap_or_default();
        let anchor = state
            .cursor
            .char_range()
            .and_then(|range| {
                item.text
                    .char_indices()
                    .nth(range.primary.index)
                    .map(|(byte, _)| byte)
            })
            .unwrap_or(item.text.len());
        let old_len = item.text.len();
        let Some(id) = item
            .rich_text
            .get_or_insert_with(Default::default)
            .insert_image(&mut item.text, anchor, name, source)
        else {
            return Ok(false);
        };
        if let Some(image) = item
            .rich_text
            .as_ref()
            .and_then(|rich| rich.images().iter().find(|image| image.id == id))
        {
            let mut preview = ImagePreview::texture(ctx, id, preview);
            preview.source = Some(image.source.clone());
            self.images.insert(id, preview);
        }
        let cursor = item.text[..anchor + item.text.len() - old_len]
            .chars()
            .count();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(cursor),
            )));
        state.store(ctx, editor);
        ctx.memory_mut(|memory| memory.request_focus(editor));
        Ok(true)
    }
}

// Keep source inline so native projects and text exports preserve the equation.
fn insert_equation(item: &mut Item, anchor: usize, source: &str) -> Option<usize> {
    if !item.text.is_char_boundary(anchor) || source.trim().is_empty() {
        return None;
    }
    let insertion = format!(r"\({source}\)");
    if let Some(rich) = &mut item.rich_text {
        rich.reconcile_edit(&item.text, anchor..anchor, &insertion);
    }
    item.text.insert_str(anchor, &insertion);
    Some(item.text[..anchor + insertion.len()].chars().count())
}

enum EquationTarget {
    Insert { anchor: usize, manuscript: String },
    Revise(Uuid),
}

struct EquationEdit {
    document: Uuid,
    editor: Id,
    target: EquationTarget,
    source: String,
    mathml: String,
    display: bool,
    raster: Option<ImageSource>,
    error: Option<String>,
}

enum EquationAction {
    Pending,
    Cancel,
    Save,
}

impl EquationEdit {
    fn new(item: &Item, editor: Id, anchor: usize) -> Self {
        let before = item.text[..anchor].rsplit('\n').next().unwrap_or_default();
        let after = item.text[anchor..].split('\n').next().unwrap_or_default();
        Self {
            document: item.id,
            editor,
            target: EquationTarget::Insert {
                anchor,
                manuscript: item.text.clone(),
            },
            source: String::new(),
            mathml: String::new(),
            display: before.is_empty() && after.is_empty(),
            raster: None,
            error: None,
        }
    }

    fn reopen(document: Uuid, editor: Id, image: &InlineImage) -> Option<Self> {
        let equation = image
            .equation
            .as_ref()
            .filter(|equation| equation.has_editable_source())?;
        Some(Self {
            document,
            editor,
            target: EquationTarget::Revise(image.id),
            source: equation.source.to_string(),
            mathml: equation.mathml.as_deref().unwrap_or_default().to_owned(),
            display: equation.display,
            raster: Some(image.source.clone()),
            error: None,
        })
    }

    fn show(&mut self, ctx: &egui::Context) -> EquationAction {
        let response = egui::Modal::new(self.editor.with("equation")).show(ctx, |ui| {
            let inserting = matches!(self.target, EquationTarget::Insert { .. });
            ui.heading(if inserting {
                "Insert Equation Attachment"
            } else {
                "Edit Equation Attachment"
            });
            ui.label("Editable source");
            ui.add(
                TextEdit::multiline(&mut self.source)
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(3),
            );
            ui.label("MathML for EPUB (optional)");
            ui.add(
                TextEdit::multiline(&mut self.mathml)
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(3),
            );
            ui.add_enabled_ui(inserting, |ui| {
                ui.checkbox(&mut self.display, "Standalone equation");
            });
            ui.horizontal(|ui| {
                if ui.button("Choose PNG or JPEG…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Images", &["png", "jpg", "jpeg"])
                        .pick_file()
                {
                    match read_image_file(&path)
                        .and_then(|bytes| decode_image(&bytes).map(|_| bytes))
                    {
                        Ok(bytes) => {
                            self.raster =
                                Some(ImageSource::Embedded(STANDARD.encode(bytes).into()));
                            self.error = None;
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                if self.raster.is_some() {
                    ui.label("Raster preview ready");
                }
            });
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.horizontal(|ui| {
                if ui.button(tr("Cancel")).clicked() {
                    EquationAction::Cancel
                } else if ui
                    .add_enabled(
                        self.raster.is_some() && !self.source.trim().is_empty(),
                        egui::Button::new(if inserting { "Insert" } else { "Save" }),
                    )
                    .clicked()
                {
                    EquationAction::Save
                } else {
                    EquationAction::Pending
                }
            })
            .inner
        });
        if response.should_close() {
            EquationAction::Cancel
        } else {
            response.inner
        }
    }

    fn commit(&self, item: &mut Item) -> Option<(RichUndoState, egui::text::CCursorRange)> {
        use egui::text::{CCursor, CCursorRange};

        if item.id != self.document {
            return None;
        }
        let raster = self.raster.clone()?;
        let equation = Equation {
            source: self.source.as_str().into(),
            mathml: (!self.mathml.trim().is_empty()).then(|| self.mathml.as_str().into()),
            display: self.display,
        };
        let original_text = item.text.clone();
        let original_rich = item.rich_text.clone();
        let (before, after) = match &self.target {
            EquationTarget::Insert { anchor, manuscript } => {
                if &item.text != manuscript || equation.source.trim().is_empty() {
                    return None;
                }
                let before = item.text.get(..*anchor)?.chars().count();
                item.rich_text
                    .get_or_insert_with(Default::default)
                    .insert_equation(&mut item.text, *anchor, raster, equation)?;
                let inserted_end = anchor + item.text.len() - original_text.len();
                (before, item.text[..inserted_end].chars().count())
            }
            EquationTarget::Revise(id) => {
                let rich = item.rich_text.as_mut()?;
                let image = rich
                    .images()
                    .iter()
                    .find(|image| image.id == *id && image.is_anchored_in(&item.text))?;
                let before = item.text[..image.anchor].chars().count();
                rich.revise_equation(&item.text, *id, raster, equation)
                    .then_some(())?;
                (before, before + 1)
            }
        };
        Some((
            (
                CCursorRange::one(CCursor::new(before)),
                original_text,
                original_rich,
            ),
            CCursorRange::one(CCursor::new(after)),
        ))
    }
}

pub(super) fn selected_bytes(ctx: &egui::Context, id: Id, text: &str) -> Option<Range<usize>> {
    cursor_bytes(ctx, id, text).filter(|range| !range.is_empty())
}

pub(super) fn queue_timestamp(ui: &mut egui::Ui, body: Id, text: &str, timestamp: String) {
    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), body).unwrap_or_default();
    let cursor = state.cursor.char_range().unwrap_or_else(|| {
        egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count()))
    });
    let mut undoer = state.undoer();
    undoer.add_undo(&(cursor, text.to_owned()));
    state.set_undoer(undoer);
    state.cursor.set_char_range(Some(cursor));
    state.store(ui.ctx(), body);
    ui.memory_mut(|memory| memory.request_focus(body));
    ui.ctx()
        .data_mut(|data| data.insert_temp(body.with("media timestamp"), true));
    ui.input_mut(|input| input.events.push(egui::Event::Text(timestamp)));
}

pub(super) fn take_timestamp_edit(ctx: &egui::Context, body: Id) -> bool {
    ctx.data_mut(|data| data.remove_temp::<bool>(body.with("media timestamp")))
        .is_some()
}

fn apply_list_command(ui: &Ui, id: Id, item: &mut Item, command: crate::list_edit::Command) -> bool {
    let selected = TextEdit::load_state(ui.ctx(), id)
        .and_then(|state| state.cursor.char_range())
        .map(|cursor| cursor.as_sorted_char_range())
        .unwrap_or(0..0);
    let (Some(start), Some(end)) = (
        crate::char_byte(&item.text, selected.start),
        crate::char_byte(&item.text, selected.end),
    ) else {
        return false;
    };
    let changed = crate::list_edit::apply(&mut item.text, &mut item.rich_text, start..end, command);
    if changed && matches!(command, crate::list_edit::Command::SoftBreak) {
        place_caret(ui.ctx(), id, selected.start + 1);
    }
    changed
}

pub(super) fn place_caret(ctx: &egui::Context, editor: Id, index: usize) {
    let mut state = egui::text_edit::TextEditState::load(ctx, editor).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(index),
        )));
    state.store(ctx, editor);
    ctx.memory_mut(|memory| memory.request_focus(editor));
}

pub(super) fn cursor_bytes(ctx: &egui::Context, id: Id, text: &str) -> Option<Range<usize>> {
    let state = egui::text_edit::TextEditState::load(ctx, id)?;
    let indices = state.cursor.char_range()?.as_sorted_char_range();
    Some(crate::char_byte(text, indices.start)?..crate::char_byte(text, indices.end)?)
}

pub(super) fn document_layout(
    ui: &Ui,
    text: &str,
    rich: Option<&RichText>,
    width: f32,
) -> LayoutJob {
    job(
        ui,
        text,
        rich,
        &HashMap::new(),
        width,
        ReviewDisplay {
            ..ReviewDisplay::default()
        },
    )
}

const USER_FONT: &str = "system-ui";
const DEFAULT_BODY_SIZE: f32 = 16.0;

pub(super) fn screenplay_paste_font() -> String {
    #[cfg(target_os = "macos")]
    {
        static FONT: std::sync::LazyLock<&'static str> = std::sync::LazyLock::new(|| {
            ["Courier", "Courier New"]
                .into_iter()
                .find(|name| macos_font_data(name, false, false).is_some())
                .unwrap_or(USER_FONT)
        });
        (*FONT).into()
    }
    #[cfg(not(target_os = "macos"))]
    USER_FONT.into()
}

pub(super) fn layout_authored_fonts(ui: &Ui, layout: &mut LayoutJob, rich: &RichText) {
    layout_fonts(ui, layout, rich, false);
}

fn layout_fonts(ui: &Ui, layout: &mut LayoutJob, rich: &RichText, raised_only: bool) {
    if rich.fonts().is_empty() {
        return;
    }
    let mut fonts = rich.fonts().iter().peekable();
    for section in std::mem::take(&mut layout.sections) {
        if raised_only && section.format.valign != egui::Align::TOP {
            layout.sections.push(section);
            continue;
        }
        let mut at = section.byte_range.start;
        while at < section.byte_range.end {
            while fonts.peek().is_some_and(|font| font.range.end <= at) {
                fonts.next();
            }
            let mut part = section.clone();
            if let Some(font) = fonts.peek() {
                if font.range.contains(&at) {
                    part.byte_range.end = part.byte_range.end.min(font.range.end);
                    part.format.font_id.size = f32::from(font.format.half_points) * (2.0 / 3.0);
                    let bold = rich.format_at(at).bold;
                    if font.format.family == USER_FONT {
                        if !raised_only {
                            part.format.font_id.family = FontFamily::Proportional;
                        }
                    } else if let Some((family, has_italic_face)) =
                        system_font_family(ui, &font.format.family, bold, part.format.italics)
                    {
                        part.format.font_id.family = family;
                        part.format.italics &= !has_italic_face;
                    }
                } else {
                    part.byte_range.end = part.byte_range.end.min(font.range.start);
                }
            }
            part.byte_range.start = at;
            if at != section.byte_range.start {
                part.leading_space = 0.0;
            }
            at = part.byte_range.end;
            layout.sections.push(part);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn system_font_family(_: &Ui, _: &str, _: bool, _: bool) -> Option<(FontFamily, bool)> {
    None
}

#[cfg(target_os = "macos")]
fn system_font_family(
    ui: &Ui,
    requested: &str,
    bold: bool,
    italic: bool,
) -> Option<(FontFamily, bool)> {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};

    let key = format!("authored-font:{requested}:{bold}:{italic}");
    let family = FontFamily::Name(key.clone().into());
    let cached = Id::new(&key);
    let cached_face = ui.ctx().data_mut(|data| data.get_temp::<bool>(cached));
    if ui.fonts(|fonts| fonts.families().contains(&family)) {
        return Some((family, cached_face.unwrap_or(false)));
    }
    if cached_face.is_none() {
        let mut has_italic_face = false;
        if let Some((data, native_italic)) = macos_font_data(requested, bold, italic) {
            has_italic_face = native_italic;
            ui.ctx().add_font(FontInsert::new(
                &key,
                data,
                vec![InsertFontFamily {
                    family,
                    priority: FontPriority::Highest,
                }],
            ));
            ui.ctx().request_repaint();
        }
        ui.ctx()
            .data_mut(|data| data.insert_temp(cached, has_italic_face));
    }
    None
}

#[cfg(target_os = "macos")]
fn macos_font_data(requested: &str, bold: bool, italic: bool) -> Option<(egui::FontData, bool)> {
    use objc2::{msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSString;
    use std::{ffi::c_void, ptr};

    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        static kCTFontURLAttribute: *const AnyObject;
        static kCTFontNameAttribute: *const AnyObject;
        fn CTFontCreateWithName(
            name: &NSString,
            size: f64,
            transform: *const c_void,
        ) -> *mut AnyObject;
        fn CTFontCreateCopyWithSymbolicTraits(
            font: &AnyObject,
            size: f64,
            transform: *const c_void,
            value: u32,
            mask: u32,
        ) -> *mut AnyObject;
        fn CTFontGetSymbolicTraits(font: &AnyObject) -> u32;
        fn CTFontCopyFamilyName(font: &AnyObject) -> *mut NSString;
        fn CTFontCopyPostScriptName(font: &AnyObject) -> *mut NSString;
        fn CTFontCopyAttribute(font: &AnyObject, attribute: *const AnyObject) -> *mut AnyObject;
        fn CTFontManagerCreateFontDescriptorsFromURL(url: &AnyObject) -> *mut AnyObject;
        fn CTFontDescriptorCopyAttribute(
            descriptor: &AnyObject,
            attribute: *const AnyObject,
        ) -> *mut NSString;
    }

    unsafe {
        let name = NSString::from_str(requested);
        let base = Retained::from_raw(CTFontCreateWithName(&name, 12.0, ptr::null()))?;
        let family = Retained::from_raw(CTFontCopyFamilyName(&base))?;
        let face = Retained::from_raw(CTFontCopyPostScriptName(&base))?;
        if !family.to_string().eq_ignore_ascii_case(requested)
            && !face.to_string().eq_ignore_ascii_case(requested)
        {
            return None;
        }
        let italic_trait = 1;
        let bold_trait = 1 << 1;
        let traits = (u32::from(italic) * italic_trait) | (u32::from(bold) * bold_trait);
        let mask = italic_trait | bold_trait;
        let matching_font = |traits| {
            Retained::from_raw(CTFontCreateCopyWithSymbolicTraits(
                &base,
                0.0,
                ptr::null(),
                traits,
                mask,
            ))
        };
        let font = matching_font(traits)
            .or_else(|| {
                (bold && italic)
                    .then(|| matching_font(bold_trait))
                    .flatten()
            })
            .unwrap_or(base);
        let has_italic_face = CTFontGetSymbolicTraits(&font) & italic_trait != 0;
        let url = Retained::from_raw(CTFontCopyAttribute(&font, kCTFontURLAttribute))?;
        let path: Retained<NSString> = msg_send![&*url, path];
        let bytes = std::fs::read(path.to_string()).ok()?;
        let mut data = egui::FontData::from_owned(bytes);
        if data.font.starts_with(b"ttcf") {
            let face = Retained::from_raw(CTFontCopyPostScriptName(&font))?.to_string();
            let descriptors = Retained::from_raw(CTFontManagerCreateFontDescriptorsFromURL(&url))?;
            let count: usize = msg_send![&*descriptors, count];
            data.index = (0..count)
                .find(|&index| {
                    let descriptor: Retained<AnyObject> =
                        msg_send![&*descriptors, objectAtIndex: index];
                    Retained::from_raw(CTFontDescriptorCopyAttribute(
                        &descriptor,
                        kCTFontNameAttribute,
                    ))
                    .is_some_and(|name| name.to_string() == face)
                })?
                .try_into()
                .ok()?;
        }
        Some((data, has_italic_face))
    }
}

fn bidi_direction(
    direction: scribbler::rich_text::WritingDirection,
) -> Option<egui::epaint::text::BidiDirection> {
    use egui::epaint::text::BidiDirection;
    use scribbler::rich_text::WritingDirection;
    match direction {
        WritingDirection::Natural => None,
        WritingDirection::LeftToRight => Some(BidiDirection::LeftToRight),
        WritingDirection::RightToLeft => Some(BidiDirection::RightToLeft),
    }
}

pub(super) fn layout_bidi(ui: &Ui, layout: &mut LayoutJob, rich: Option<&RichText>) {
    let inline: Vec<_> = rich
        .into_iter()
        .flat_map(RichText::spans)
        .filter_map(|span| {
            bidi_direction(span.format.writing_direction)
                .map(|direction| (span.range.clone(), direction))
        })
        .collect();
    if layout.text.is_ascii() && inline.is_empty() {
        return;
    }
    layout.bidi.get_or_insert_with(Default::default).inline = inline;
    if layout.text.is_ascii() {
        return;
    }

    // A named authored face can lack characters present in the system fallback.
    // Split its section only where the fallback is needed.
    let mut fonts_sections = Vec::with_capacity(layout.sections.len());
    ui.fonts_mut(|fonts| {
        for section in layout.sections.drain(..) {
            if !matches!(section.format.font_id.family, FontFamily::Name(_)) {
                fonts_sections.push(section);
                continue;
            }
            let source = &layout.text[section.byte_range.clone()];
            let fallback = FontId::new(section.format.font_id.size, FontFamily::Proportional);
            let mut begin = section.byte_range.start;
            let mut using_fallback = None;
            let mut append = |begin, end, use_fallback| {
                let mut part = section.clone();
                part.byte_range = begin..end;
                if begin != section.byte_range.start {
                    part.leading_space = 0.0;
                }
                if use_fallback {
                    part.format.font_id = fallback.clone();
                }
                fonts_sections.push(part);
            };
            for (offset, chr) in source.char_indices() {
                let use_fallback = !chr.is_ascii()
                    && !fonts.has_glyph(&section.format.font_id, chr)
                    && fonts.has_glyph(&fallback, chr);
                if let Some(previous) = using_fallback.replace(use_fallback)
                    && previous != use_fallback
                {
                    let end = section.byte_range.start + offset;
                    append(begin, end, previous);
                    begin = end;
                }
            }
            append(
                begin,
                section.byte_range.end,
                using_fallback.unwrap_or(false),
            );
        }
    });
    layout.sections = fonts_sections;
}

pub(super) fn layout_paragraphs(
    ui: &Ui,
    layout: &mut LayoutJob,
    styles: impl IntoIterator<Item = (usize, ParagraphFormat, bool)>,
) {
    let width = layout.wrap.max_width.min(ui.available_width());
    layout_paragraphs_at_width(ui, layout, styles, width, true);
}

fn layout_paragraphs_at_width(
    ui: &Ui,
    layout: &mut LayoutJob,
    styles: impl IntoIterator<Item = (usize, ParagraphFormat, bool)>,
    width: f32,
    align_unwrapped_lines: bool,
) {
    let mut styles = styles.into_iter().peekable();
    if styles.peek().is_none() {
        return;
    }
    let source = std::mem::take(&mut layout.sections);
    let mut section_index = 0;
    let mut start = 0;
    for line in layout.text.split_inclusive('\n') {
        let end = start + line.len();
        while styles.peek().is_some_and(|(offset, _, _)| *offset < start) {
            styles.next();
        }
        let style = styles.next_if(|(offset, _, _)| *offset == start);
        if let Some((_, style, _)) = style.as_ref()
            && let Some(direction) = bidi_direction(style.writing_direction)
        {
            layout
                .bidi
                .get_or_insert_with(Default::default)
                .paragraphs
                .push((start, direction));
        }
        let first_section = layout.sections.len();
        while let Some(section) = source
            .get(section_index)
            .filter(|section| section.byte_range.start < end)
        {
            let mut part = section.clone();
            if part.byte_range.start < start {
                part.byte_range.start = start;
                part.leading_space = 0.0;
            }
            if part.byte_range.end <= end {
                section_index += 1;
            }
            part.byte_range.end = part.byte_range.end.min(end);
            if !part.byte_range.is_empty() {
                if style.as_ref().is_some_and(|(_, _, italic)| *italic) {
                    part.format.italics = true;
                }
                layout.sections.push(part);
            }
            if section.byte_range.end > end {
                break;
            }
        }
        if let Some((_, style, _)) = style.as_ref()
            && layout.sections.get(first_section).is_some()
        {
            let spacing = (style.space_before_twips as f32 + style.space_after_twips as f32) / 15.0;
            let offset =
                (style.left_inset_twips as f32 + style.first_line_offset_twips as f32) / 15.0;
            let tabs = line.contains('\t')
                && record_paragraph_tabs(&mut layout.paragraph_tabs, start, style);
            let first = &layout.sections[first_section];
            let indent = match style.alignment {
                ParagraphAlignment::Center | ParagraphAlignment::Right
                    if align_unwrapped_lines && !tabs && width.is_finite() =>
                {
                    let text_width = ui.fonts_mut(|fonts| {
                        fonts
                            .layout_no_wrap(
                                line.trim_end_matches('\n').to_owned(),
                                first.format.font_id.clone(),
                                first.format.color,
                            )
                            .size()
                            .x
                    });
                    let tail = style.tail_indent_twips as f32 / 15.0;
                    let right = if tail > 0.0 {
                        tail.min(width)
                    } else {
                        width + tail
                    };
                    let free = (right - offset - text_width).max(0.0);
                    offset
                        + free
                            * if style.alignment == ParagraphAlignment::Center {
                                0.5
                            } else {
                                1.0
                            }
                }
                _ => offset.clamp(0.0, width.max(0.0) * 0.9),
            };
            let first = &mut layout.sections[first_section];
            first.leading_space += indent;
            let line_spacing = style.line_spacing_twips as f32 / 15.0;
            if spacing > 0.0
                || line_spacing != 0.0
                || style.fixed_line_height_twips.is_some()
                || style.minimum_line_height_twips.is_some()
                || style.maximum_line_height_twips.is_some()
            {
                let height = style.fixed_line_height_twips.map_or_else(
                    || {
                        first
                            .format
                            .line_height
                            .unwrap_or(first.format.font_id.size * 1.2)
                    },
                    |height| height as f32 / 15.0,
                );
                let height = style
                    .maximum_line_height_twips
                    .map_or(height, |max| height.min(max as f32 / 15.0));
                let height = style
                    .minimum_line_height_twips
                    .map_or(height, |min| height.max(min as f32 / 15.0));
                first.format.line_height = Some((height + spacing + line_spacing).max(1.0));
            }
        }
        start = end;
    }
}

fn record_paragraph_tabs(
    paragraph_tabs: &mut Vec<egui::epaint::text::ParagraphTabs>,
    start: usize,
    style: &ParagraphFormat,
) -> bool {
    use egui::epaint::text::{ParagraphTabs, TabAlignment, TabStop};
    use scribbler::rich_text::TabAlignment as AuthoredAlignment;

    let mut stops: Vec<_> = style
        .tab_stops
        .iter()
        .filter(|stop| stop.position_twips > 0)
        .map(|stop| TabStop {
            position: stop.position_twips as f32 / 15.0,
            alignment: match stop.alignment {
                AuthoredAlignment::Left => TabAlignment::Left,
                AuthoredAlignment::Right => TabAlignment::Right,
                AuthoredAlignment::Center => TabAlignment::Center,
                AuthoredAlignment::Decimal => TabAlignment::Decimal,
            },
            column_terminators: stop.column_terminators.clone(),
        })
        .collect();
    if style.tab_stops.is_empty()
        && let Some(position) = style.left_tab_stop_twips.filter(|&position| position > 0)
    {
        stops.push(TabStop {
            position: position as f32 / 15.0,
            alignment: TabAlignment::Left,
            column_terminators: String::new(),
        });
    }
    let interval = style
        .repeated_tab_stop_twips
        .filter(|&interval| interval > 0)
        .map(|interval| interval as f32 / 15.0);
    if stops.is_empty() && interval.is_none() {
        return false;
    }

    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    paragraph_tabs.push(ParagraphTabs {
        start,
        stops,
        interval,
        alignment: match style.alignment {
            ParagraphAlignment::Center => egui::Align::Center,
            ParagraphAlignment::Right => egui::Align::Max,
            _ => egui::Align::Min,
        },
        tail: style.tail_indent_twips as f32 / 15.0,
    });
    true
}

fn job(
    ui: &egui::Ui,
    text: &str,
    rich: Option<&RichText>,
    previews: &HashMap<Uuid, ImagePreview>,
    width: f32,
    review: ReviewDisplay<'_>,
) -> LayoutJob {
    let mut layout = LayoutJob::default();
    layout.wrap.max_width = width;
    let mut cursor = 0;
    let images = rich
        .into_iter()
        .flat_map(RichText::images)
        .filter(|image| image.is_anchored_in(text))
        .filter_map(|image| {
            previews
                .get(&image.id)
                .map(|preview| (image.anchor, preview.size(width)))
        });
    let mut images = images.peekable();
    let mut matches = review
        .focus
        .into_iter()
        .flat_map(|(ranges, _)| ranges.iter())
        .peekable();
    let mut append_reviewed =
        |layout: &mut LayoutJob, mut range: Range<usize>, format, inline: Option<&Annotation>| {
            let mut original = appearance(ui, format);
            match inline.map(|note| note.kind) {
                Some(AnnotationKind::InlineFootnote) => {
                    original.underline = Stroke::new(1.0_f32, ui.visuals().hyperlink_color);
                }
                Some(AnnotationKind::InlineAnnotation) => {
                    original.color = convert_color(
                        inline
                            .and_then(|note| note.color)
                            .unwrap_or(DEFAULT_INLINE_ANNOTATION_COLOR),
                    );
                }
                _ => {}
            }
            let Some((_, fade)) = review.focus else {
                layout.append(&text[range], 0.0, original);
                return;
            };
            let mut dimmed = original.clone();
            dimmed.color = dimmed
                .color
                .lerp_to_gamma(ui.visuals().extreme_bg_color, fade);
            while range.start < range.end
                && let Some(matched) = matches.peek()
            {
                if matched.start >= range.end {
                    break;
                }
                if matched.end <= range.start {
                    matches.next();
                    continue;
                }
                if matched.start > range.start {
                    layout.append(&text[range.start..matched.start], 0.0, dimmed.clone());
                    range.start = matched.start;
                }
                let end = matched.end.min(range.end);
                layout.append(&text[range.start..end], 0.0, original.clone());
                range.start = end;
            }
            layout.append(&text[range], 0.0, dimmed);
        };
    let mut inline_notes = rich
        .into_iter()
        .flat_map(RichText::annotations)
        .filter(|note| {
            !review.hide_markup && note.kind.is_inline() && text.get(note.range.clone()).is_some()
        })
        .collect::<Vec<_>>();
    inline_notes.sort_by_key(|note| note.range.start);
    let mut notes = inline_notes.into_iter().peekable();
    let mut append_annotated = |layout: &mut LayoutJob, mut range: Range<usize>, format| {
        while range.start < range.end
            && let Some(note) = notes.peek()
        {
            if note.range.start >= range.end {
                break;
            }
            if note.range.end <= range.start {
                notes.next();
                continue;
            }
            if note.range.start > range.start {
                append_reviewed(layout, range.start..note.range.start, format, None);
                range.start = note.range.start;
            }
            let end = range.end.min(note.range.end);
            append_reviewed(layout, range.start..end, format, Some(note));
            range.start = end;
        }
        append_reviewed(layout, range, format, None);
    };
    let mut links = rich
        .into_iter()
        .flat_map(RichText::links)
        .filter(|link| text.get(link.range.clone()).is_some())
        .peekable();
    let mut append_text =
        |layout: &mut LayoutJob, mut range: Range<usize>, format: CharacterFormat| {
            while range.start < range.end
                && let Some(link) = links.peek()
            {
                if link.range.start >= range.end {
                    break;
                }
                if link.range.end <= range.start {
                    links.next();
                    continue;
                }
                if link.range.start > range.start {
                    append_annotated(layout, range.start..link.range.start, format);
                    range.start = link.range.start;
                }
                let end = range.end.min(link.range.end);
                append_annotated(
                    layout,
                    range.start..end,
                    CharacterFormat {
                        underline: true,
                        ..format
                    },
                );
                range.start = end;
            }
            append_annotated(layout, range, format);
        };
    let mut append = |layout: &mut LayoutJob, range: Range<usize>, mut format: CharacterFormat| {
        if review.hide_markup {
            format.highlight = None;
            if format
                .foreground
                .is_some_and(|color| review.revision_settings.colors.contains(&color))
            {
                format.foreground = None;
            }
        }
        let mut start = range.start;
        while let Some(&(anchor, size)) = images.peek() {
            if anchor >= range.end {
                break;
            }
            images.next();
            if anchor < start {
                continue;
            }
            append_text(layout, start..anchor, format);
            layout.append(
                &text[anchor..anchor + IMAGE_MARKER.len_utf8()],
                size.x,
                egui::TextFormat {
                    font_id: FontId::proportional(1.0),
                    color: Color32::TRANSPARENT,
                    line_height: Some(size.y + 8.0),
                    ..Default::default()
                },
            );
            start = anchor + IMAGE_MARKER.len_utf8();
        }
        append_text(layout, start.min(range.end)..range.end, format);
    };
    if let Some(rich) = rich {
        for span in rich.spans() {
            if span.range.start < cursor
                || span.range.is_empty()
                || text.get(span.range.clone()).is_none()
                || text.get(cursor..span.range.start).is_none()
            {
                continue;
            }
            append(
                &mut layout,
                cursor..span.range.start,
                CharacterFormat::default(),
            );
            append(&mut layout, span.range.clone(), span.format);
            cursor = span.range.end;
        }
    }
    append(&mut layout, cursor..text.len(), CharacterFormat::default());
    if let Some(rich) = rich
        && rich.spans().iter().any(|span| span.format.superscript > 0)
    {
        layout_fonts(ui, &mut layout, rich, true);
    }
    layout
}

fn paint_linked_note_anchors(
    ui: &egui::Ui,
    text: &str,
    rich: &RichText,
    output: &egui::text_edit::TextEditOutput,
) {
    let painter = ui.painter().with_clip_rect(output.text_clip_rect);
    let stroke = egui::Stroke::new(1.0_f32, ui.visuals().hyperlink_color);
    for note in rich
        .annotations()
        .iter()
        .filter(|note| !note.kind.is_inline())
    {
        let Some((prefix, anchor)) = text
            .get(..note.range.start)
            .zip(text.get(note.range.clone()))
        else {
            continue;
        };
        let start = prefix.chars().count();
        let end = start + anchor.chars().count();
        let mut offset = 0;
        for row in &output.galley.rows {
            let from = start.max(offset);
            let to = end.min(offset + row.char_count_excluding_newline());
            if from < to {
                let from = from - offset;
                let to = to - offset;
                let spans = if row.is_bidirectional() {
                    row.bidi_selection_spans(from..to)
                } else {
                    vec![row.x_offset(from)..row.x_offset(to)]
                };
                for span in spans {
                    let point =
                        |x| egui::pos2(row.pos.x + x, row.max_y()) + output.galley_pos.to_vec2();
                    painter.line_segment([point(span.start), point(span.end)], stroke);
                }
            }
            offset += row.char_count_including_newline();
            if offset >= end {
                break;
            }
        }
    }
}

fn editor_context_menu(ui: &egui::Ui, response: &egui::Response, id: Id, item: &mut Item) -> bool {
    use egui::text::CCursor;

    if !ui.is_enabled() || !response.enabled() || crate::style_selection::active(ui.ctx(), id) {
        return false;
    }
    let can_repair_list = cursor_bytes(ui.ctx(), id, &item.text).is_some_and(|selection| {
        crate::list_edit::can_repair(&item.text, item.rich_text.as_ref(), selection.start)
    });
    let can_update_links = crate::text_tidying::can_update_link_context(ui, id, item);
    let title = (!item.kind.is_root())
        .then(|| crate::selection_as_title::manuscript_title(ui, id, item))
        .flatten();
    if !can_repair_list && !can_update_links && title.is_none() {
        return false;
    }
    let mut repair = false;
    response.context_menu(|ui| {
        if can_repair_list && ui.button("Re-number List").clicked() {
            repair = true;
            ui.close();
        }
        if can_update_links && ui.button("Update Document Link Titles").clicked() {
            crate::text_tidying::request_link_context_update(ui, id, item);
            ui.close();
        }
        if let Some((document, title)) = &title {
            crate::selection_as_title::title_command(ui, id, *document, title);
        }
    });
    if !repair {
        return false;
    }

    let Some(mut state) = TextEdit::load_state(ui.ctx(), id) else {
        return false;
    };
    let Some(mut cursor) = state.cursor.char_range() else {
        return false;
    };
    let Some(selection) = cursor_bytes(ui.ctx(), id, &item.text) else {
        return false;
    };
    let Some(adjusted) = crate::list_edit::repair(&mut item.text, &mut item.rich_text, selection)
    else {
        return false;
    };
    let start = CCursor::new(item.text[..adjusted.start].chars().count());
    let end = CCursor::new(item.text[..adjusted.end].chars().count());
    (cursor.primary, cursor.secondary) = if cursor.primary.index < cursor.secondary.index {
        (start, end)
    } else {
        (end, start)
    };
    state.cursor.set_char_range(Some(cursor));
    state.store(ui.ctx(), id);
    response.request_focus();
    true
}

fn proof_link_at_pointer<'a>(
    text: &str,
    rich: &'a RichText,
    output: &egui::text_edit::TextEditOutput,
) -> Option<&'a scribbler::rich_text::TextLink> {
    if !rich.links().iter().any(|link| link.proof_reference) {
        return None;
    }
    let byte = byte_at_pointer(text, output)?;
    rich.links()
        .iter()
        .find(|link| link.proof_reference && link.range.contains(&byte))
}

fn byte_at_pointer(text: &str, output: &egui::text_edit::TextEditOutput) -> Option<usize> {
    let pointer = output
        .response
        .interact_pointer_pos()
        .or_else(|| output.response.hover_pos())?;
    byte_at_position(text, output, pointer)
}

fn byte_at_position(
    text: &str,
    output: &egui::text_edit::TextEditOutput,
    pointer: egui::Pos2,
) -> Option<usize> {
    if !output.text_clip_rect.contains(pointer) {
        return None;
    }
    let relative = egui::Pos2::ZERO + (pointer - output.galley_pos);
    let mut offset = 0;
    for row in &output.galley.rows {
        if row.rect().contains(relative) {
            let column = row.glyphs.iter().position(|glyph| {
                (glyph.pos.x..glyph.max_x()).contains(&(relative.x - row.pos.x))
            })?;
            return crate::char_byte(text, offset + column);
        }
        offset += row.char_count_including_newline();
    }
    None
}

fn paint_images<'a>(
    ui: &egui::Ui,
    text: &str,
    rich: &'a RichText,
    previews: &HashMap<Uuid, ImagePreview>,
    output: &egui::text_edit::TextEditOutput,
    scale: f32,
    action: &mut Option<BinderImageAction>,
) -> Option<&'a InlineImage> {
    let painter = ui.painter().with_clip_rect(output.text_clip_rect);
    let mut edited = None;
    for image in rich
        .images()
        .iter()
        .filter(|image| image.is_anchored_in(text))
    {
        let Some(preview) = previews.get(&image.id) else {
            continue;
        };
        let index = text[..image.anchor].chars().count();
        let cursor = egui::text::CCursor {
            index,
            prefer_next_row: true,
        };
        let glyph = output.galley.pos_from_cursor(cursor);
        let size = preview.size(output.galley.job.wrap.max_width / scale) * scale;
        let rect = egui::Rect::from_min_size(
            output.galley_pos + egui::vec2(glyph.left() - size.x, glyph.center().y - size.y / 2.0),
            size,
        );
        if image
            .equation
            .as_ref()
            .is_some_and(|equation| equation.has_editable_source())
            && output.response.double_clicked()
            && output
                .response
                .interact_pointer_pos()
                .is_some_and(|pointer| rect.intersect(output.text_clip_rect).contains(pointer))
        {
            edited = Some(image);
        }
        if let ImageSource::Binder(source) = &image.source {
            let hit = rect.intersect(output.text_clip_rect);
            if hit.is_positive() && ui.is_rect_visible(hit) {
                ui.interact(hit, output.response.id.with(image.id), egui::Sense::click())
                    .context_menu(|ui| {
                        ui.label("Binder Image");
                        if ui.button("Reveal in Binder").clicked() {
                            *action = Some(BinderImageAction::Reveal(source.item_id));
                            ui.close();
                        }
                        if ui.button("Reload from Original Image").clicked() {
                            *action = Some(BinderImageAction::Reload(image.id));
                            ui.close();
                        }
                    });
            }
        }
        if let Some(texture) = &preview.texture {
            painter.image(
                texture.id(),
                rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            painter.rect_filled(rect, 3.0, ui.visuals().faint_bg_color);
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Image unavailable",
                FontId::proportional(13.0),
                ui.visuals().weak_text_color(),
            );
        }
        if matches!(
            image.source,
            ImageSource::Binder(_) | ImageSource::BinderUnavailable(_)
        ) && output
            .cursor_range
            .is_some_and(|selection| selection.as_sorted_char_range().contains(&index))
        {
            painter.rect_stroke(
                rect,
                3.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
    }
    edited
}

#[derive(Clone, Default)]
struct ImagePreview {
    texture: Option<egui::TextureHandle>,
    source: Option<ImageSource>,
    display_size: Option<egui::Vec2>,
}

impl ImagePreview {
    fn texture(ctx: &egui::Context, id: Uuid, image: egui::ColorImage) -> Self {
        Self {
            texture: Some(ctx.load_texture(
                format!("Inline image {id}"),
                image,
                egui::TextureOptions::LINEAR,
            )),
            source: None,
            display_size: None,
        }
    }

    fn load(ctx: &egui::Context, image: &InlineImage) -> Self {
        Self::load_bytes(ctx, image, image.read_display_bytes())
    }

    fn load_bytes(ctx: &egui::Context, image: &InlineImage, bytes: io::Result<Vec<u8>>) -> Self {
        let mut preview = bytes
            .and_then(|bytes| decode_image(&bytes))
            .map(|preview| Self::texture(ctx, image.id, preview))
            .unwrap_or_default();
        preview.source = Some(image.source.clone());
        if let ImageSource::Binder(source) | ImageSource::BinderUnavailable(source) = &image.source
        {
            preview.display_size = Some(egui::vec2(
                source.width.max(1) as f32,
                source.height.max(1) as f32,
            ));
        }
        preview
    }

    fn size(&self, width: f32) -> egui::Vec2 {
        let base = self.display_size.unwrap_or_else(|| {
            self.texture
                .as_ref()
                .map_or(egui::vec2(160.0, 32.0), |texture| texture.size_vec2())
        });
        let max_width = (width - 12.0).clamp(1.0, 360.0);
        let scale = (max_width / base.x).min(240.0 / base.y).min(1.0);
        base * scale
    }
}

pub(super) fn decode_image(bytes: &[u8]) -> io::Result<egui::ColorImage> {
    decode_image_with_size(bytes).map(|(pixels, _)| pixels)
}

pub(super) fn decode_image_with_size(bytes: &[u8]) -> io::Result<(egui::ColorImage, egui::Vec2)> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(io::Error::other("Image exceeds the 25 MB limit."));
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return Err(io::Error::other("Choose a PNG or JPEG image."));
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().map_err(io::Error::other)?;
    let native_size = egui::vec2(decoded.width() as f32, decoded.height() as f32);
    let image = if decoded.width() > 720 || decoded.height() > 480 {
        decoded.thumbnail(720, 480)
    } else {
        decoded
    }
    .into_rgba8();
    Ok((
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        native_size,
    ))
}

pub(super) fn appearance(ui: &egui::Ui, format: CharacterFormat) -> egui::TextFormat {
    let color = format
        .foreground
        .map_or_else(|| ui.visuals().text_color(), convert_color);
    let stroke = Stroke::new(1.0_f32, color);
    let mut font = FontId::proportional(DEFAULT_BODY_SIZE);
    if format.bold {
        let family = FontFamily::Name(BOLD_FAMILY.into());
        if ui.fonts(|fonts| fonts.definitions().families.contains_key(&family)) {
            font.family = family;
        }
    }
    egui::TextFormat {
        font_id: font,
        color,
        background: format.highlight.map_or(Color32::TRANSPARENT, convert_color),
        italics: format.italic,
        valign: if format.superscript > 0 {
            egui::Align::TOP
        } else {
            egui::Align::BOTTOM
        },
        underline: if format.underline {
            stroke
        } else {
            Stroke::NONE
        },
        strikethrough: if format.strikethrough {
            stroke
        } else {
            Stroke::NONE
        },
        ..Default::default()
    }
}

pub(super) fn revision_decoration_color(
    change: FormatChange,
    active: Option<RevisionLevel>,
    settings: RevisionSettings,
) -> Option<FormatChange> {
    if matches!(
        change,
        FormatChange::Underline(true) | FormatChange::Strikethrough(true)
    ) {
        return active.map(|level| FormatChange::Foreground(Some(settings.color(level))));
    }
    None
}

pub(super) fn revision_menu(
    ui: &mut Ui,
    editor: Id,
    active: &mut Option<RevisionLevel>,
    settings: RevisionSettings,
    selection: bool,
    current_selection_color: bool,
) -> Option<FormatChange> {
    ui.menu_button(active.map_or("Revisions", RevisionLevel::title), |ui| {
        for level in RevisionLevel::ALL {
            if ui
                .selectable_label(
                    *active == Some(level),
                    egui::RichText::new(level.title()).color(convert_color(settings.color(level))),
                )
                .clicked()
            {
                RevisionLevel::toggle(active, level);
                ui.memory_mut(|memory| memory.request_focus(editor));
                ui.close();
                return None;
            }
        }
        let mark = ui
            .add_enabled(
                active.is_some() && selection,
                egui::Button::new("Mark Revised"),
            )
            .clicked();
        let remove = ui
            .add_enabled(
                active.is_some() && current_selection_color,
                egui::Button::new("Remove Current Revision Color"),
            )
            .clicked();
        let remove_all = ui
            .button(if selection {
                "Remove Revisions"
            } else {
                "Remove All Revisions"
            })
            .clicked();
        let change = if mark {
            active.map(|level| FormatChange::Foreground(Some(settings.color(level))))
        } else if remove {
            Some(settings.removal(*active))
        } else if remove_all {
            Some(settings.removal(None))
        } else {
            None
        };
        if change.is_some() {
            ui.memory_mut(|memory| memory.request_focus(editor));
            ui.close();
        }
        change
    })
    .inner
    .flatten()
}

pub(super) fn apply_session_revision(item: &mut Item, change: FormatChange) -> bool {
    item.rich_text
        .as_mut()
        .is_some_and(|rich| rich.apply(&item.text, 0..item.text.len(), change))
}

pub(super) fn with_revision_caret<T>(
    ui: &mut Ui,
    color: Option<TextColor>,
    draw: impl FnOnce(&mut Ui) -> T,
) -> T {
    let previous = ui.visuals().text_cursor.stroke.color;
    if let Some(color) = color {
        ui.visuals_mut().text_cursor.stroke.color = convert_color(color);
    }
    let output = draw(ui);
    if color.is_some() {
        ui.visuals_mut().text_cursor.stroke.color = previous;
    }
    output
}

fn convert_color(color: TextColor) -> Color32 {
    Color32::from_rgba_unmultiplied(color.red, color.green, color.blue, color.alpha)
}

#[derive(Clone, Copy)]
struct FoundTable {
    table: Uuid,
    anchor: usize,
    reveal: bool,
}

pub(super) fn select_found_table(ctx: &egui::Context, editor: Id, table: Uuid, anchor: usize) {
    ctx.data_mut(|data| {
        data.insert_temp(
            editor.with("formatting finder table"),
            FoundTable {
                table,
                anchor,
                reveal: true,
            },
        );
    });
}

pub(super) fn clear_found_table(ctx: &egui::Context, editor: Id) {
    ctx.data_mut(|data| data.remove::<FoundTable>(editor.with("formatting finder table")));
}

pub(super) fn has_found_table(ctx: &egui::Context, editor: Id, table: Uuid) -> bool {
    ctx.data(|data| data.get_temp::<FoundTable>(editor.with("formatting finder table")))
        .is_some_and(|selected| selected.table == table)
}

fn found_table(ui: &egui::Ui, rich: &RichText, text: &str, editor: Id) -> Option<FoundTable> {
    let selected =
        ui.data(|data| data.get_temp::<FoundTable>(editor.with("formatting finder table")));
    let selected = selected.filter(|selection| {
        rich.tables()
            .iter()
            .any(|table| table.id == selection.table)
            && cursor_bytes(ui.ctx(), editor, text) == Some(selection.anchor..selection.anchor)
    });
    if selected.is_none() {
        clear_found_table(ui.ctx(), editor);
    }
    selected
}

fn table_header(
    index: usize,
    id: Uuid,
    location: Option<usize>,
    text: &str,
    selected: Option<FoundTable>,
) -> egui::CollapsingHeader {
    let position = match location {
        Some(anchor) if anchor == text.len() => "End of Document".to_owned(),
        Some(anchor) if let Some(prefix) = text.get(..anchor) => {
            let line = 1 + prefix.bytes().filter(|&byte| byte == b'\n').count();
            if prefix.is_empty() || prefix.ends_with('\n') {
                format!("Before Line {line}")
            } else {
                format!("After Line {line}")
            }
        }
        _ => "Unpositioned".to_owned(),
    };
    egui::CollapsingHeader::new(format!("Table {} · {position}", index + 1))
        .id_salt(id)
        .default_open(true)
        .open(selected.filter(|selection| selection.reveal).map(|_| true))
}

fn paint_found_table(
    ui: &mut egui::Ui,
    editor: Id,
    selected: Option<FoundTable>,
    header: egui::collapsing_header::CollapsingResponse<()>,
    removed: bool,
) {
    let fully_open = header.fully_open();
    let rect = header
        .body_response
        .map_or(header.header_response.rect, |body| {
            header.header_response.rect.union(body.rect)
        });
    paint_found_table_rect(ui, editor, selected, rect, fully_open, removed);
}

fn paint_found_table_rect(
    ui: &mut Ui,
    editor: Id,
    selected: Option<FoundTable>,
    rect: egui::Rect,
    fully_open: bool,
    removed: bool,
) {
    if let Some(mut selected) = selected {
        if removed
            || ui.input(|input| {
                input.pointer.any_pressed()
                    && input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| !rect.contains(pos))
            })
        {
            clear_found_table(ui.ctx(), editor);
        } else {
            ui.painter().rect_stroke(
                rect,
                2.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
            if selected.reveal && fully_open {
                ui.scroll_to_rect(rect, Some(egui::Align::Min));
                selected.reveal = false;
                ui.data_mut(|data| {
                    data.insert_temp(editor.with("formatting finder table"), selected)
                });
            }
        }
    }
}

#[cfg(test)]
pub(super) fn read_only_tables(ui: &mut egui::Ui, rich: &RichText, text: &str, editor: Id) {
    read_only_tables_with_filter(ui, rich, text, editor, |_| true);
}

pub(super) fn read_only_tables_with_filter(
    ui: &mut egui::Ui,
    rich: &RichText,
    text: &str,
    editor: Id,
    include: impl Fn(Uuid) -> bool,
) {
    let selected = found_table(ui, rich, text, editor);
    for (index, table) in rich.tables().iter().enumerate() {
        let id = table.id;
        if !include(id) {
            continue;
        }
        let selected = selected.filter(|selection| selection.table == id);
        let header = table_header(index, id, table.anchor(), text, selected).show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt((id, "columns"))
                .show(ui, |ui| {
                    let grid = table_structure::Grid::allocate(ui, table, false);
                    for (row, cells) in table.rows().iter().enumerate() {
                        for column in 0..cells.len() {
                            if let Some(region) = grid.cell(table, row, column) {
                                table_structure::read_only_cell(ui, table, row, column, region);
                            }
                        }
                    }
                    table_structure::paint_read_only_grid(ui, table, &grid);
                });
        });
        paint_found_table(ui, editor, selected, header, false);
    }
}

#[cfg(test)]
fn tables(
    ui: &mut egui::Ui,
    rich: &mut RichText,
    text: &str,
    cursor: usize,
    editor: Id,
    edit: &mut Option<table_structure::Edit>,
) -> bool {
    tables_with_filter(ui, rich, text, cursor, editor, (edit, &[], true), |_| true)
}

fn tables_with_filter(
    ui: &mut egui::Ui,
    rich: &mut RichText,
    text: &str,
    cursor: usize,
    editor: Id,
    (edit, styles, show_notes): (
        &mut Option<table_structure::Edit>,
        &[scribbler::rich_text::NamedStyle],
        bool,
    ),
    include: impl Fn(Uuid) -> bool,
) -> bool {
    let selected = found_table(ui, rich, text, editor);
    let ids: Vec<_> = rich.tables().iter().map(|table| table.id).collect();
    let cursor_anchor = rich.table_paragraph_anchor(text, cursor);
    let mut changed = false;
    for (index, id) in ids.into_iter().enumerate() {
        if !include(id) {
            continue;
        }
        let Some(table) = rich.table_mut(id) else {
            continue;
        };
        let mut remove = false;
        let mut move_to_cursor = false;
        let selected = selected.filter(|selection| selection.table == id);
        let mut header = table_header(index, id, table.anchor(), text, selected);
        if table_structure::reveal_match(ui, editor, id) {
            header = header.open(Some(true));
        }
        let header = header.show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                changed |=
                    table_actions(ui, table, cursor_anchor, &mut move_to_cursor, &mut remove);
            });
            egui::ScrollArea::horizontal()
                .id_salt((id, "columns"))
                .show(ui, |ui| {
                    changed |= column_alignment(ui, table);
                    let grid = table_structure::Grid::allocate(ui, table, true);
                    changed |= editable_grid(ui, editor, table, &grid, (edit, styles, show_notes));
                });
        });
        table_structure::scroll_to_found_cell(ui, editor);
        paint_found_table(ui, editor, selected, header, remove);
        if remove {
            changed |= rich.remove_table(id);
        } else if move_to_cursor {
            changed |= rich.set_table_anchor(id, text, cursor_anchor);
        }
    }
    if let Some(edit) = edit.take() {
        changed |= edit.apply(ui, editor, rich);
    }
    changed
}

fn table_actions(
    ui: &mut Ui,
    table: &mut scribbler::rich_text::Table,
    cursor_anchor: usize,
    move_to_cursor: &mut bool,
    remove: &mut bool,
) -> bool {
    let mut changed = false;
    *move_to_cursor |= ui
        .add_enabled(
            table.anchor() != Some(cursor_anchor),
            egui::Button::new("Move to Cursor Paragraph"),
        )
        .clicked();
    if ui.button("Add Row").clicked() {
        changed |= table.insert_row(table.row_count());
    }
    if ui.button("Add Column").clicked() {
        changed |= table.insert_column(table.column_count());
    }
    if ui
        .add_enabled(table.row_count() > 1, egui::Button::new("Remove Last Row"))
        .clicked()
        && table
            .rows()
            .last()
            .is_some_and(|row| row.iter().all(String::is_empty))
    {
        changed |= table.remove_row(table.row_count() - 1);
    }
    if ui
        .add_enabled(
            table.column_count() > 1,
            egui::Button::new("Remove Last Column"),
        )
        .clicked()
        && table
            .rows()
            .iter()
            .all(|row| row.last().is_none_or(String::is_empty))
    {
        changed |= table.remove_column(table.column_count() - 1);
    }
    if ui
        .add_enabled(
            table.rows().iter().flatten().all(String::is_empty),
            egui::Button::new("Remove Empty Table"),
        )
        .clicked()
    {
        *remove = true;
    }
    changed
}

fn column_alignment(ui: &mut Ui, table: &mut scribbler::rich_text::Table) -> bool {
    if !table.is_valid() {
        return false;
    }
    let in_menu = egui::containers::menu::is_in_menu(ui);
    let mut changed = false;
    let controls = |ui: &mut Ui| {
        for column in 0..table.column_count() {
            let mut alignment = table.column_alignment(column);
            let selected = match alignment {
                TableAlignment::Left => "Align Left",
                TableAlignment::Center => "Align Center",
                TableAlignment::Right => "Align Right",
            };
            let options = |ui: &mut Ui| {
                ui.selectable_value(&mut alignment, TableAlignment::Left, "Align Left");
                ui.selectable_value(&mut alignment, TableAlignment::Center, "Align Center");
                ui.selectable_value(&mut alignment, TableAlignment::Right, "Align Right");
            };
            if in_menu {
                // A combo box would replace the open Table popup.
                ui.menu_button(format!("Column {}: {selected}", column + 1), options);
            } else {
                egui::ComboBox::from_id_salt((table.id, "alignment", column))
                    .width(table_structure::COLUMN_WIDTH)
                    .selected_text(selected)
                    .show_ui(ui, options);
            }
            changed |= table.set_column_alignment(column, alignment);
        }
    };
    if in_menu {
        egui::ScrollArea::vertical()
            .max_height(ui.spacing().combo_height)
            .show(ui, controls);
    } else {
        ui.horizontal(controls);
    }
    changed
}

fn editable_grid(
    ui: &mut Ui,
    editor: Id,
    table: &mut scribbler::rich_text::Table,
    grid: &table_structure::Grid,
    (edit, styles, show_notes): (
        &mut Option<table_structure::Edit>,
        &[scribbler::rich_text::NamedStyle],
        bool,
    ),
) -> bool {
    let table_valid = table.is_valid();
    let mut changed = false;
    let mut responses = Vec::new();
    for (row, cells) in table.rows().to_vec().into_iter().enumerate() {
        let mut row_responses = Vec::new();
        for (column, cell) in cells.into_iter().enumerate() {
            let response = grid.cell(table, row, column).map(|region| {
                let (response, cell_changed) = table_structure::cell(
                    ui,
                    editor,
                    table,
                    (row, column),
                    cell,
                    (region, table_valid),
                    (edit, styles, show_notes),
                );
                changed |= cell_changed;
                response
            });
            row_responses.push(response);
        }
        responses.push(row_responses);
    }
    table_structure::finish_grid(ui, editor, table, grid, &responses);
    changed
}

pub(super) fn comment_body_layout(
    ui: &egui::Ui,
    note: &Annotation,
    highlighted: Option<&Range<usize>>,
) -> LayoutJob {
    let mut layout = LayoutJob::default();
    let spans = note
        .comment_details
        .as_ref()
        .map_or(&[][..], |details| &details.emphasis);
    let mut boundaries = vec![0, note.body.len()];
    let links = note.body_links();
    for range in spans
        .iter()
        .map(|span| &span.range)
        .chain(links.iter().map(|link| &link.range))
        .chain(highlighted)
    {
        if note.body.get(range.clone()).is_some() {
            boundaries.extend([range.start, range.end]);
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    for pair in boundaries.windows(2) {
        let start = pair[0];
        let format = spans
            .iter()
            .find(|span| span.range.contains(&start))
            .map_or_else(CharacterFormat::default, |span| span.format);
        let mut appearance = appearance(ui, format);
        appearance.font_id.size = egui::TextStyle::Body.resolve(ui.style()).size;
        if links.iter().any(|link| link.range.contains(&start)) {
            appearance.underline = Stroke::new(1.0_f32, appearance.color);
        }
        if highlighted.is_some_and(|range| range.contains(&start)) {
            appearance.background = ui.visuals().selection.bg_fill;
        }
        layout.append(&note.body[start..pair[1]], 0.0, appearance);
    }
    layout
}

pub(super) fn inline_annotations(ui: &mut egui::Ui, rich: &mut RichText, text: &str) -> bool {
    annotation_list(ui, rich, text, false, true).0
}

fn annotation_list(
    ui: &mut egui::Ui,
    rich: &mut RichText,
    text: &str,
    can_navigate: bool,
    inline_only: bool,
) -> (bool, Option<Range<usize>>) {
    let mut removed = None;
    let mut target = None;
    if !rich.annotations().is_empty() {
        ui.collapsing("Annotations", |ui| {
            for annotation in rich
                .annotations()
                .iter()
                .filter(|note| !inline_only || note.kind.is_inline())
            {
                ui.push_id(annotation.id, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(match annotation.kind {
                            AnnotationKind::Comment => "Comment",
                            AnnotationKind::Footnote => "Footnote",
                            AnnotationKind::InlineFootnote => "Inline Footnote",
                            AnnotationKind::InlineAnnotation => "Inline Annotation",
                        });
                        let content = if annotation.kind.is_inline() {
                            text.get(annotation.range.clone()).unwrap_or_default()
                        } else {
                            &annotation.body
                        };
                        if let Some(details) = &annotation.comment_details {
                            if !details.author.is_empty() {
                                ui.label(&details.author);
                            }
                            if let Some(color) = annotation.color {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(10.0, 10.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(rect, 2.0, convert_color(color));
                            }
                            ui.add(
                                egui::Label::new(comment_body_layout(ui, annotation, None))
                                    .selectable(true),
                            );
                        } else {
                            crate::editor_zoom::selectable_text(
                                ui,
                                ui.make_persistent_id("annotation magnification"),
                                content,
                            );
                        }
                        if can_navigate && ui.button("Go to Text").clicked() {
                            target = Some(annotation.range.clone());
                        }
                        if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                            removed = Some(annotation.id);
                        }
                    });
                });
            }
        });
    }
    (removed.is_some_and(|id| rich.remove_annotation(id)), target)
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn autocorrection_undo_keeps_typed_delimiter_across_editors() {
        let ctx = egui::Context::default();
        let primary = Id::new("primary");
        let secondary = Id::new("secondary");
        let mut item = Item::new("Fixture", scribbler::project::Kind::Text);
        let mut history = TextHistory::default();
        place_caret(&ctx, primary, 0);

        for (index, (typed, corrected)) in [("adress", None), (" ", Some("address "))]
            .into_iter()
            .enumerate()
        {
            let input = egui::RawInput {
                events: vec![egui::Event::Text(typed.into())],
                time: Some(index as f64 * 0.1),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let before = TextSnapshot::capture(ui.ctx(), primary, &item);
                item.text.push_str(typed);
                place_caret(ui.ctx(), primary, item.text.len());
                let before_autocorrection = corrected.map(|text| {
                    let typed = TextSnapshot::capture(ui.ctx(), primary, &item);
                    item.text = text.into();
                    place_caret(ui.ctx(), primary, item.text.len());
                    typed
                });
                history.record_frame(
                    ui,
                    primary,
                    &item,
                    before,
                    None,
                    AutomaticEdits {
                        before_spelling: before_autocorrection,
                        ..Default::default()
                    },
                );
            });
        }

        let _ = ctx.run_ui(Default::default(), |ui| {
            for (redo, expected) in [
                (false, "adress "),
                (false, ""),
                (true, "adress "),
                (true, "address "),
            ] {
                assert!(history.replay(ui, secondary, &mut item, redo));
                assert_eq!(item.text, expected);
                let end = expected.len();
                assert_eq!(
                    cursor_bytes(ui.ctx(), secondary, &item.text),
                    Some(end..end)
                );
            }
            assert!(!history.can_replay(&item, true));
        });
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn binder_inline_images_cache_reloads_pixels_and_keeps_missing_dimensions() {
        use scribbler::{
            project::{Attachment, Kind, Project},
            rich_text::BinderImageSource,
        };

        let mut project = Project::new("Preview");
        let document = project.items[0].children[0].id;
        let research = project.items[1].id;
        let encoded_png = |rgb| {
            let mut output = Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(3, 2, image::Rgb(rgb)))
                .write_to(&mut output, image::ImageFormat::Png)
                .unwrap();
            STANDARD.encode(output.into_inner())
        };
        let mut item = Item::new("Map", Kind::Text);
        item.attachments.push(Attachment {
            name: "map.png".into(),
            data_base64: encoded_png([200, 10, 30]),
        });
        let source = project.add_relative(item, Some(research)).unwrap();
        let item = project.get_mut(document).unwrap();
        let id = item
            .rich_text
            .get_or_insert_with(Default::default)
            .insert_inline_image(
                &mut item.text,
                0..0,
                "Map.png".into(),
                ImageSource::Binder(BinderImageSource {
                    item_id: source,
                    original_filename: "map.png".into(),
                    width: 168,
                    height: 78,
                }),
            )
            .unwrap();
        let mut editor = RichEditor::default();
        let ctx = egui::Context::default();
        let prepare = |editor: &mut RichEditor, project: &Project| {
            ctx.run_ui(Default::default(), |ui| {
                editor.prepare_binder_images(ui.ctx(), project, document)
            })
        };
        let pixels = |output: egui::FullOutput, id| {
            let delta = output
                .textures_delta
                .set
                .into_iter()
                .find(|(texture, _)| *texture == id)
                .unwrap()
                .1;
            let egui::ImageData::Color(image) = delta.image;
            image.pixels[0]
        };
        let output = prepare(&mut editor, &project);
        let texture = editor.images[&id].texture.as_ref().unwrap().id();
        assert_eq!(pixels(output, texture), Color32::from_rgb(200, 10, 30));
        assert_eq!(editor.images[&id].size(400.0), egui::vec2(168.0, 78.0));

        project.get_mut(source).unwrap().attachments[0].data_base64 = encoded_png([20, 160, 30]);
        let _ = prepare(&mut editor, &project);
        assert_eq!(editor.images[&id].texture.as_ref().unwrap().id(), texture);
        editor.reload_image(&ctx, id);
        let output = prepare(&mut editor, &project);
        let texture = editor.images[&id].texture.as_ref().unwrap().id();
        assert_eq!(pixels(output, texture), Color32::from_rgb(20, 160, 30));

        project.get_mut(source).unwrap().attachments.clear();
        editor.clear_image_previews();
        let _ = prepare(&mut editor, &project);
        assert!(editor.images[&id].texture.is_none());
        assert_eq!(editor.images[&id].size(400.0), egui::vec2(168.0, 78.0));
    }

    #[test]
    fn paste_and_match_style_clears_inline_marks_even_when_text_is_identical() {
        let ctx = egui::Context::default();
        let id = Id::new("paste-match-style");
        let mut item = Item::new("Fixture", scribbler::project::Kind::Text);
        item.text = "αnoteβ".into();
        let mut baseline = item.text.clone();
        item.rich_text
            .get_or_insert_with(Default::default)
            .add_annotation(
                &item.text,
                0..item.text.len(),
                AnnotationKind::InlineFootnote,
                "",
            )
            .unwrap();
        let cursor = egui::text::CCursor::new;
        let mut state = egui::text_edit::TextEditState::default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(cursor(1), cursor(5))));
        state.store(&ctx, id);
        let mut editor = RichEditor::default();
        let mut palette = TextPalette::default();
        let mut formatting = FormattingLibrary::default();
        let input = egui::RawInput {
            modifiers: egui::Modifiers::MAC_CMD | egui::Modifiers::ALT | egui::Modifiers::SHIFT,
            events: vec![egui::Event::Paste("note".into())],
            ..Default::default()
        };
        let mut changed = false;
        let _ = ctx.run_ui(input, |ui| {
            ui.memory_mut(|memory| memory.request_focus(id));
            changed |= editor
                .draw(
                    ui,
                    &mut item,
                    id,
                    BodyView::Continuous(Default::default(), None),
                    &mut baseline,
                    (
                        &mut palette,
                        &mut formatting,
                        &RegexUndoHistory::default(),
                        None,
                        false,
                        None,
                        None,
                    ),
                )
                .0;
        });
        assert!(changed);
        assert_eq!(item.text, "αnoteβ");
        assert_eq!(
            item.rich_text
                .unwrap()
                .inline_marks(0..8)
                .into_iter()
                .map(|mark| mark.range)
                .collect::<Vec<_>>(),
            [0..2, 6..8]
        );
    }

    #[test]
    fn editable_equation_round_trips_with_multibyte_text_and_annotation() {
        let mut project = scribbler::project::Project::new("Equations");
        let item = &mut project.items[0].children[0];
        item.text = "π suffix".into();
        item.rich_text
            .get_or_insert_with(Default::default)
            .add_annotation(&item.text, 3..9, AnnotationKind::Comment, "Keep anchor")
            .unwrap();
        assert!(insert_equation(item, 1, "x").is_none());
        assert!(insert_equation(item, 2, " ").is_none());
        let source = r"\frac{α}{β}";
        let cursor = insert_equation(item, 2, source).unwrap();
        assert_eq!(cursor, 1 + 4 + source.chars().count());
        let expected = format!(r"π\({source}\) suffix");
        assert_eq!(item.text, expected);
        let path = std::env::temp_dir().join(format!("equation-{}.scbr", Uuid::new_v4()));
        project.write(&path).unwrap();
        let reopened = scribbler::project::Project::read_with_format(&path)
            .unwrap()
            .0;
        std::fs::remove_file(path).unwrap();
        let item = &reopened.items[0].children[0];
        assert_eq!(item.text, expected);
        let annotation = &item.rich_text.as_ref().unwrap().annotations()[0];
        assert_eq!(&item.text[annotation.range.clone()], "suffix");
    }

    #[test]
    fn equation_attachment_reopens_and_revision_undo_restores_source() {
        let mut project = scribbler::project::Project::new("Equation attachment");
        let item = &mut project.items[0].children[0];
        item.text = "π suffix".into();
        let editor = Id::new("equation test");
        let mut edit = EquationEdit::new(item, editor, "π".len());
        edit.source = "x".into();
        edit.raster = Some(ImageSource::Embedded("".into()));
        edit.commit(item).unwrap();
        assert_eq!(item.text, format!("π{IMAGE_MARKER} suffix"));
        let path = std::env::temp_dir().join(format!("equation-{}.scbr", Uuid::new_v4()));
        project.write(&path).unwrap();
        let mut reopened = scribbler::project::Project::read_with_format(&path)
            .unwrap()
            .0;
        std::fs::remove_file(path).unwrap();
        let item = &mut reopened.items[0].children[0];
        let attachment = &item.rich_text.as_ref().unwrap().images()[0];
        let id = attachment.id;
        let mut draft = EquationEdit::reopen(item.id, editor, attachment).unwrap();
        assert_eq!(draft.source, "x");
        draft.source = "cancelled".into();
        drop(draft);
        let attachment = &item.rich_text.as_ref().unwrap().images()[0];
        let mut edit = EquationEdit::reopen(item.id, editor, attachment).unwrap();
        assert_eq!(edit.source, "x");
        edit.source = "y".into();
        let (before, after) = edit.commit(item).unwrap();
        assert_eq!(item.text, format!("π{IMAGE_MARKER} suffix"));
        let attachment = &item.rich_text.as_ref().unwrap().images()[0];
        assert_eq!(attachment.id, id);
        assert_eq!(attachment.equation.as_ref().unwrap().source.as_ref(), "y");

        let ctx = egui::Context::default();
        let mut view = RichEditor::default();
        let mut baseline = item.text.clone();
        let mut palette = TextPalette::default();
        let mut formatting = FormattingLibrary::default();
        view.equation_undo
            .record_edit(&ctx, editor, item, before, after);
        for (modifiers, expected) in [
            (egui::Modifiers::COMMAND, "x"),
            (egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, "y"),
        ] {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Z,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                assert!(
                    view.draw(
                        ui,
                        item,
                        editor,
                        BodyView::Continuous(Default::default(), None),
                        &mut baseline,
                        (
                            &mut palette,
                            &mut formatting,
                            &RegexUndoHistory::default(),
                            None,
                            false,
                            None,
                            None,
                        ),
                    )
                    .0
                );
            });
            let attachment = &item.rich_text.as_ref().unwrap().images()[0];
            assert_eq!(
                attachment.equation.as_ref().unwrap().source.as_ref(),
                expected
            );
            assert_eq!(item.text, format!("π{IMAGE_MARKER} suffix"));
        }
    }

    #[test]
    fn hiding_markup_changes_rendering_without_mutating_the_document() {
        let ctx = egui::Context::default();
        let mut rich = RichText::default();
        let text = "Proofread this";
        rich.apply(
            text,
            0..9,
            FormatChange::Foreground(Some(RevisionLevel::First.color())),
        );
        rich.apply(
            text,
            0..9,
            FormatChange::Highlight(Some(TextColor::rgb(255, 225, 96))),
        );
        rich.add_annotation(text, 0..9, AnnotationKind::Comment, "Comment body")
            .unwrap();
        rich.add_annotation(text, 9..14, AnnotationKind::InlineAnnotation, "")
            .unwrap();
        let original = rich.clone();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let previews = HashMap::new();
            let marked = job(
                ui,
                text,
                Some(&rich),
                &previews,
                320.0,
                ReviewDisplay::default(),
            );
            let clean = job(
                ui,
                text,
                Some(&rich),
                &previews,
                320.0,
                ReviewDisplay {
                    hide_markup: true,
                    ..ReviewDisplay::default()
                },
            );
            let appearance_at = |layout: &LayoutJob, byte| {
                layout
                    .sections
                    .iter()
                    .find(|section| section.byte_range.contains(&byte))
                    .unwrap()
                    .format
                    .clone()
            };
            assert_ne!(
                appearance_at(&marked, 0).color,
                appearance_at(&clean, 0).color
            );
            assert_ne!(
                appearance_at(&marked, 0).background,
                appearance_at(&clean, 0).background
            );
            assert_eq!(
                appearance_at(&marked, 9).color,
                convert_color(DEFAULT_INLINE_ANNOTATION_COLOR)
            );
            assert_ne!(
                appearance_at(&marked, 9).color,
                appearance_at(&clean, 9).color
            );
            let restored = job(
                ui,
                text,
                Some(&rich),
                &previews,
                320.0,
                ReviewDisplay::default(),
            );
            assert_eq!(marked, restored);
        });
        assert_eq!(rich, original);
    }

    #[test]
    fn linguistic_emphasis_crosses_format_boundaries() {
        let ctx = egui::Context::default();
        let text = "Tiny kitten runs.";
        let mut rich = RichText::default();
        rich.apply(text, 2..8, FormatChange::Bold(true));
        let original = rich.clone();
        let visible = std::iter::once(5..11).collect::<Vec<_>>();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let layout = job(
                ui,
                text,
                Some(&rich),
                &HashMap::new(),
                320.0,
                ReviewDisplay {
                    focus: Some((&visible, 0.7)),
                    ..ReviewDisplay::default()
                },
            );
            let ordinary = job(
                ui,
                text,
                Some(&rich),
                &HashMap::new(),
                320.0,
                ReviewDisplay::default(),
            );
            let light_fade = job(
                ui,
                text,
                Some(&rich),
                &HashMap::new(),
                320.0,
                ReviewDisplay {
                    focus: Some((&visible, 0.25)),
                    ..ReviewDisplay::default()
                },
            );
            assert_eq!(layout.text, text);
            assert_eq!(light_fade.text, ordinary.text);
            assert_ne!(
                light_fade.sections[0].format.color,
                ordinary.sections[0].format.color
            );
            assert_ne!(
                layout.sections[0].format.color,
                light_fade.sections[0].format.color
            );
            assert_eq!(
                layout.sections[0].format.font_id,
                ordinary.sections[0].format.font_id
            );
            let has_color = |byte, color| {
                layout.sections.iter().any(|section| {
                    section.byte_range.contains(&byte) && section.format.color == color
                })
            };
            let color = ui.visuals().text_color();
            assert!(!has_color(1, color));
            assert!(has_color(6, color));
            assert!(has_color(9, color));
            assert!(!has_color(12, color));
        });
        assert_eq!(rich, original);
    }

    #[test]
    fn image_previews_reserve_a_rows_width_and_height() {
        let ctx = egui::Context::default();
        let mut rich = RichText::default();
        let mut text = "BeforeAfter".to_owned();
        let id = rich
            .insert_image(
                &mut text,
                "Before".len(),
                "Linked photo".into(),
                ImageSource::Linked("/path/to/photo.png".into()),
            )
            .unwrap();
        let previews = HashMap::from([(id, ImagePreview::default())]);
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let layout = job(
                ui,
                &text,
                Some(&rich),
                &previews,
                320.0,
                ReviewDisplay::default(),
            );
            assert_eq!(layout.text, "Before\n\u{fffc}\nAfter");
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(layout));
            let index = "Before\n".chars().count();
            let cursor = galley.pos_from_cursor(egui::text::CCursor {
                index,
                prefer_next_row: true,
            });
            assert!(cursor.left() >= 159.0, "{cursor:?}");
            assert!(cursor.height() >= 32.0, "{cursor:?}");
        });
    }

    #[test]
    fn valid_png_preview_decodes_and_malformed_payload_is_rejected() {
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            12,
            6,
            image::Rgba([120, 60, 20, 255]),
        ));
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png = png.into_inner();
        let preview = decode_image(&png).unwrap();
        assert_eq!(preview.size, [12, 6]);
        assert_eq!(preview.pixels[0], Color32::from_rgb(120, 60, 20));
        assert!(decode_image(&png[..12]).is_err());
    }
}

#[cfg(test)]
mod colors_swatches_tests;
