use crate::ui_language::tr;
use crate::{Workspace, find_view, rich_view, scrivenings};
use eframe::egui::{self, Id, Key, Modifiers, ViewportId};
use scribbler::{
    formatting_search::{self as search, Criterion, Hit, Link, Scope, Settings},
    preferences::Preferences,
    rich_text::{NamedStyle, RevisionLevel, TextColor},
    writing::FindDirection,
};
use std::{collections::HashMap, ops::Range};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Editor {
    document: Uuid,
    widget: Id,
    secondary: bool,
    reference: bool,
    editable: bool,
    continuous: bool,
}

impl Editor {
    pub(super) fn new(
        document: Uuid,
        widget: Id,
        secondary: bool,
        continuous: bool,
        editable: bool,
    ) -> Self {
        Self {
            document,
            widget,
            secondary,
            reference: false,
            editable,
            continuous,
        }
    }

    pub(super) fn reference(document: Uuid, widget: Id, editable: bool) -> Self {
        Self {
            reference: true,
            ..Self::new(document, widget, false, false, editable)
        }
    }
}

#[derive(Default)]
pub(super) struct Editors {
    pub(super) continuous: [Vec<Uuid>; 2],
    pub(super) previous_continuous: [Vec<Uuid>; 2],
    panes: [Option<Editor>; 2],
    references: HashMap<ViewportId, Editor>,
    previous_table: Option<(Uuid, Id, Uuid, usize)>,
    open_in_owner: Option<(Uuid, Hit)>,
}

#[derive(Clone, Copy)]
enum Command {
    Navigate(FindDirection),
    SameStyle,
    AllStyle,
    Copy { widget: Id, disjoint_only: bool },
    CopyMarkdown,
    Remove(Id, crate::style_selection::Removal),
    UpdateTitle,
}

#[derive(Clone, Copy)]
struct Route {
    project: Option<Uuid>,
    viewport: ViewportId,
}

#[derive(Default)]
pub(super) struct Finder {
    visible: bool,
    activate: bool,
    settings: Option<Settings>,
    phrase: String,
    style: Option<Uuid>,
    styles: Vec<NamedStyle>,
    route: Option<Route>,
    current_available: bool,
    same_style_available: bool,
    all_style_available: bool,
    copy_markdown_available: bool,
    copy_target: Option<Id>,
    delete_target: Option<Id>,
    update_available: bool,
    pending: Option<(Route, Command)>,
    message: &'static str,
    working: bool,
    show_progress: bool,
}

fn focused(ctx: &egui::Context) -> bool {
    ctx.input(|input| input.viewport().focused.unwrap_or(input.focused))
}

impl Finder {
    fn open(&mut self, ctx: &egui::Context) {
        self.visible = true;
        self.activate = true;
        self.message = "";
        if !self.route.is_some_and(|route| route.project.is_some()) {
            crate::beep();
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn queue(&mut self, ctx: &egui::Context, command: Command) {
        self.message = "";
        let Some(route) = self.route.filter(|route| route.project.is_some()) else {
            crate::beep();
            return;
        };
        self.pending = Some((route, command));
        self.working = matches!(command, Command::Navigate(_));
        self.show_progress = self.working && self.visible;
        ctx.request_repaint_of(route.viewport);
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub(super) fn menu(&mut self, ui: &mut egui::Ui) {
        if ui
            .add(egui::Button::new(tr("Find by Formatting…")).shortcut_text("⌃⌥⌘F"))
            .clicked()
        {
            self.open(ui.ctx());
            ui.close();
        }
        for (label, key, direction) in [
            ("Find Next Formatting", "⇧⌥⌘G", FindDirection::Forward),
            ("Find Previous Formatting", "⌃⌥⌘G", FindDirection::Backward),
        ] {
            if ui
                .add_enabled(
                    self.can_navigate(),
                    egui::Button::new(tr(label)).shortcut_text(key),
                )
                .clicked()
            {
                self.queue(ui.ctx(), Command::Navigate(direction));
                ui.close();
            }
        }
        if ui
            .add_enabled(
                self.same_style_available,
                egui::Button::new(tr("Select Next in Same Style")),
            )
            .clicked()
        {
            self.queue(ui.ctx(), Command::SameStyle);
            ui.close();
        }
        if ui
            .add_enabled(
                self.all_style_available,
                egui::Button::new(tr("Select All Style")),
            )
            .clicked()
        {
            self.queue(ui.ctx(), Command::AllStyle);
            ui.close();
        }
    }

    pub(super) fn selection_menu(&mut self, ui: &mut egui::Ui) {
        use crate::style_selection::Removal;

        if ui
            .add_enabled(
                self.delete_target.is_some(),
                egui::Button::new(tr("Cut")).shortcut_text("⌘X"),
            )
            .clicked()
            && let Some(widget) = self.delete_target
        {
            self.queue(ui.ctx(), Command::Remove(widget, Removal::Cut));
            ui.close();
        }
        let copy = self.copy_target;
        if ui
            .add_enabled(
                copy.is_some() && self.copy_markdown_available,
                egui::Button::new(tr("Copy")).shortcut_text("⌘C"),
            )
            .clicked()
            && let Some(widget) = copy
        {
            self.queue(
                ui.ctx(),
                Command::Copy {
                    widget,
                    disjoint_only: false,
                },
            );
            ui.close();
        }
        if ui
            .add_enabled(
                self.copy_markdown_available,
                egui::Button::new(tr("Copy as Markdown")),
            )
            .clicked()
        {
            self.queue(ui.ctx(), Command::CopyMarkdown);
            ui.close();
        }
        if ui
            .add_enabled(self.delete_target.is_some(), egui::Button::new(tr("Delete")))
            .clicked()
            && let Some(widget) = self.delete_target
        {
            self.queue(ui.ctx(), Command::Remove(widget, Removal::Delete));
            ui.close();
        }
    }

    fn can_navigate(&self) -> bool {
        self.route.is_some_and(|route| route.project.is_some())
            && (self
                .settings
                .as_ref()
                .is_none_or(|settings| settings.scope == Scope::All)
                || self.current_available)
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let base = if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD | Modifiers::ALT
        } else {
            Modifiers::COMMAND | Modifiers::ALT
        };
        let ctrl = if cfg!(target_os = "macos") {
            base | Modifiers::CTRL
        } else {
            base
        };
        if exact_shortcut(ctx, ctrl, Key::F) {
            self.open(ctx);
        } else if exact_shortcut(ctx, base | Modifiers::SHIFT, Key::G) {
            self.queue(ctx, Command::Navigate(FindDirection::Forward));
        } else if exact_shortcut(ctx, ctrl, Key::G) {
            self.queue(ctx, Command::Navigate(FindDirection::Backward));
        }
    }

    pub(super) fn draw(&mut self, ctx: &egui::Context, preferences: &mut Preferences) -> bool {
        if !self.visible {
            return false;
        }
        let viewport = ViewportId::from_hash_of("Formatting Finder");
        let mut builder = egui::ViewportBuilder::default()
            .with_title(tr("Formatting Finder"))
            .with_inner_size([500.0, 160.0])
            .with_resizable(false);
        if let Some([x, y]) = preferences.formatting_find_position {
            builder = builder.with_position(egui::pos2(x as f32, y as f32));
        }
        let old_position = preferences.formatting_find_position;
        ctx.show_viewport_immediate(viewport, builder, |ui, class| {
            let ctx = ui.ctx().clone();
            if class == egui::ViewportClass::Immediate {
                if self.activate {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                if let Some(rect) = ui.input(|input| input.viewport().outer_rect) {
                    preferences.formatting_find_position =
                        Some([rect.min.x.round() as i32, rect.min.y.round() as i32]);
                }
            }
            if ui.input(|input| input.viewport().close_requested())
                || exact_shortcut(&ctx, Modifiers::NONE, Key::Escape)
                || exact_shortcut(&ctx, Modifiers::COMMAND, Key::W)
            {
                self.visible = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                if let Some(route) = self.route {
                    ctx.send_viewport_cmd_to(route.viewport, egui::ViewportCommand::Focus);
                }
                return;
            }
            self.shortcuts(&ctx);
            egui::CentralPanel::default().show_inside(ui, |ui| {
                self.controls(ui, &preferences.formatting_find);
            });
        });
        old_position != preferences.formatting_find_position
    }

    fn controls(&mut self, ui: &mut egui::Ui, saved: &Settings) {
        let mut command = None;
        let enter = exact_shortcut(ui.ctx(), Modifiers::NONE, Key::Enter);
        let project_available = self.route.is_some_and(|route| route.project.is_some());
        let settings = self.settings.get_or_insert_with(|| saved.clone());
        ui.horizontal(|ui| {
            options(
                ui,
                "Criterion",
                &mut settings.criterion,
                Criterion::ALL,
                Criterion::label,
            );
            options(ui, "Scope", &mut settings.scope, Scope::ALL, Scope::label);
        });
        let navigation_enabled =
            project_available && (settings.scope == Scope::All || self.current_available);
        match settings.criterion {
            Criterion::Highlight | Criterion::Foreground => {
                let restriction = if settings.criterion == Criterion::Highlight {
                    &mut settings.highlight
                } else {
                    &mut settings.foreground
                };
                ui.horizontal(|ui| {
                    ui.checkbox(&mut restriction.limited, tr("Limit Search to Color"));
                    ui.add_enabled_ui(restriction.limited, |ui| color(ui, &mut restriction.color));
                });
            }
            Criterion::LinkedNote => {
                use search::Note;
                options(ui, "Note type", &mut settings.note, Note::ALL, Note::label);
            }
            Criterion::InlineAnnotation => {
                use search::ColorRule;
                ui.horizontal(|ui| {
                    options(
                        ui,
                        "Annotation color",
                        &mut settings.annotation_rule,
                        ColorRule::ALL,
                        ColorRule::label,
                    );
                    ui.add_enabled_ui(settings.annotation_rule != ColorRule::Any, |ui| {
                        color(ui, &mut settings.annotation_color)
                    });
                });
            }
            Criterion::Revision => options(
                ui,
                "Revision",
                &mut settings.revision,
                &RevisionLevel::ALL,
                RevisionLevel::title,
            ),
            Criterion::Style => {
                egui::ComboBox::from_id_salt("Formatting Finder style")
                    .selected_text(
                        self.styles
                            .iter()
                            .find(|style| Some(style.id) == self.style)
                            .map_or_else(|| tr("Choose Style").to_owned(), style_label),
                    )
                    .show_ui(ui, |ui| {
                        for style in &self.styles {
                            ui.selectable_value(
                                &mut self.style,
                                Some(style.id),
                                style_label(style),
                            );
                        }
                    });
            }
            Criterion::Character => {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut settings.traits.bold, tr("Bold"));
                    ui.checkbox(&mut settings.traits.italic, tr("Italic"));
                    ui.checkbox(&mut settings.traits.underline, tr("Underline"));
                    ui.checkbox(&mut settings.traits.strikethrough, tr("Strikethrough"));
                    ui.checkbox(&mut settings.traits.keep, tr("Keep with next"));
                });
            }
            Criterion::Link => options(ui, "Link type", &mut settings.link, Link::ALL, Link::label),
            _ => {}
        }
        ui.horizontal(|ui| {
            ui.label(if settings.criterion == Criterion::Image {
                tr("Name contains text")
            } else {
                tr("Containing text")
            });
            let phrase = ui.add(egui::TextEdit::singleline(&mut self.phrase).hint_text(tr("Any")));
            if std::mem::take(&mut self.activate) {
                phrase.request_focus();
            }
        });
        if enter {
            command = Some(Command::Navigate(FindDirection::Forward));
        }
        ui.horizontal(|ui| {
            if settings.criterion == Criterion::Link
                && settings.link == Link::Document
                && ui
                    .add_enabled(
                        self.update_available,
                        egui::Button::new(tr("Replace with Title")),
                    )
                    .clicked()
            {
                command = Some(Command::UpdateTitle);
            }
            if ui
                .add_enabled(navigation_enabled, egui::Button::new(tr("Previous")))
                .clicked()
            {
                command = Some(Command::Navigate(FindDirection::Backward));
            }
            if ui
                .add_enabled(navigation_enabled, egui::Button::new(tr("Next")))
                .clicked()
            {
                command = Some(Command::Navigate(FindDirection::Forward));
            }
        });
        if self.working {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("Searching…"));
            });
        } else if !self.message.is_empty() {
            ui.label(tr(self.message));
        }
        if let Some(command) = command {
            self.queue(ui.ctx(), command);
        }
    }
}

fn style_label(style: &NamedStyle) -> String {
    let kind = match style.kind {
        scribbler::rich_text::StyleKind::Character => "Character",
        scribbler::rich_text::StyleKind::Paragraph => "Paragraph",
        scribbler::rich_text::StyleKind::ParagraphAndCharacter => "Paragraph + Character",
    };
    format!("{} ({})", style.name, tr(kind))
}

fn exact_shortcut(ctx: &egui::Context, modifiers: Modifiers, key: Key) -> bool {
    ctx.input_mut(|input| {
        let old = input.events.len();
        input.events.retain(|event| {
            !matches!(event,
                egui::Event::Key { key: pressed_key, modifiers: pressed, pressed: true, .. }
                    if *pressed_key == key && pressed.matches_exact(modifiers)
            )
        });
        input.events.len() != old
    })
}

fn options<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    name: &str,
    selected: &mut T,
    values: &[T],
    label: impl Fn(T) -> &'static str,
) {
    egui::ComboBox::from_id_salt(("Formatting Finder", name))
        .selected_text(tr(label(*selected)))
        .show_ui(ui, |ui| {
            for &value in values {
                ui.selectable_value(selected, value, tr(label(value)));
            }
        });
}

fn color(ui: &mut egui::Ui, value: &mut TextColor) {
    let mut rgba = [value.red, value.green, value.blue, value.alpha];
    if ui.color_edit_button_srgba_unmultiplied(&mut rgba).changed() {
        *value = TextColor {
            red: rgba[0],
            green: rgba[1],
            blue: rgba[2],
            alpha: rgba[3],
        };
    }
}

impl Workspace {
    pub(super) fn begin_formatting_finder(&mut self, ctx: &egui::Context, reference: bool) {
        let manuscript_focus =
            ctx.memory(|memory| memory.focused()).is_some_and(|widget| {
                self.formatting_editors
                    .panes
                    .iter()
                    .flatten()
                    .any(|editor| editor.widget == widget)
                    || self
                        .formatting_editors
                        .references
                        .get(&ctx.viewport_id())
                        .is_some_and(|editor| editor.widget == widget)
                    || self.formatting_editors.continuous.iter().enumerate().any(
                        |(pane, documents)| {
                            documents.iter().any(|&id| {
                                widget == scrivenings::body_id(id, pane != 0)
                                    || widget == scrivenings::title_id(id, pane != 0)
                            })
                        },
                    )
                    || [self.selected, self.secondary]
                        .into_iter()
                        .enumerate()
                        .any(|(pane, id)| {
                            id.is_some_and(|id| widget == scrivenings::body_id(id, pane != 0))
                        })
            });
        if focused(ctx) {
            self.formatting_editors
                .references
                .remove(&ctx.viewport_id());
        }
        if !reference {
            self.formatting_editors.panes = [None; 2];
            self.formatting_editors.previous_continuous =
                std::mem::take(&mut self.formatting_editors.continuous);
        }
        let (copy_disjoint, remove_disjoint) =
            crate::style_selection::guard_input(ctx, &self.project, manuscript_focus);
        if focused(ctx) {
            let finder = &mut self.find.formatting;
            finder.route = Some(Route {
                project: (!self.startup && !self.approved_close).then_some(self.project.id),
                viewport: ctx.viewport_id(),
            });
            finder
                .settings
                .get_or_insert_with(|| self.preferences.formatting_find.clone());
            finder.shortcuts(ctx);
            if let Some((widget, removal)) = remove_disjoint {
                finder.queue(ctx, Command::Remove(widget, removal));
            } else if let Some(widget) = copy_disjoint {
                finder.queue(
                    ctx,
                    Command::Copy {
                        widget,
                        disjoint_only: true,
                    },
                );
            }
        }
    }

    pub(super) fn observe_formatting_editor(&mut self, ui: &egui::Ui, editor: Editor) {
        if editor.reference {
            if ui.memory(|memory| memory.has_focus(editor.widget)) {
                self.formatting_editors
                    .references
                    .insert(ui.ctx().viewport_id(), editor);
            }
        } else {
            let slot = &mut self.formatting_editors.panes[usize::from(editor.secondary)];
            if slot.is_none() || ui.memory(|memory| memory.has_focus(editor.widget)) {
                *slot = Some(editor);
            }
        }
    }

    pub(super) fn finish_formatting_finder(&mut self, ui: &egui::Ui, reference: bool) {
        let ctx = ui.ctx();
        if !reference && let Some((document, hit)) = self.formatting_editors.open_in_owner.take() {
            self.reveal_formatting_hit(ctx, None, document, hit);
        }
        let reference_editor = self
            .formatting_editors
            .references
            .get(&ctx.viewport_id())
            .copied();
        let editor = if reference {
            reference_editor
        } else {
            reference_editor.or(self.formatting_editors.panes
                [usize::from(self.active_secondary && self.focus.is_none())])
        };
        if let Some(editor) = editor {
            let pane = usize::from(editor.secondary);
            crate::style_selection::validate_view(
                ctx,
                self.project.id,
                editor.widget,
                editor
                    .continuous
                    .then_some((pane, self.formatting_editors.continuous[pane].as_slice())),
                editor.editable,
            );
        } else {
            crate::style_selection::invalidate(ctx);
        }
        self.apply_style_selection_change(ui);
        let item = editor.and_then(|editor| self.project.get(editor.document));
        let selection = item
            .zip(editor)
            .and_then(|(item, editor)| rich_view::cursor_bytes(ctx, editor.widget, &item.text));
        let copy_editor = editor.and_then(|editor| self.copy_editor(editor));
        let copy_available = copy_editor.is_some_and(|editor| {
            self.project
                .get(editor.document)
                .and_then(|item| rich_view::cursor_bytes(ctx, editor.widget, &item.text))
                .is_some_and(|range| !range.is_empty())
                || self.copy_spanning_selection(ctx, editor).is_some()
        });
        let same_style_origin = (!reference).then(|| self.same_style_origin(ctx)).flatten();
        let explicit = crate::style_selection::take_lookup(ctx);
        let all_style_origin = if reference {
            editor
                .zip(selection.as_ref())
                .filter(|_| item.is_some_and(|item| !item.text.is_empty()))
                .map(|(editor, range)| (editor, range.start))
        } else {
            same_style_origin.map(|(editor, byte, _)| (editor, byte))
        };
        let finder = &mut self.find.formatting;
        if finder.route.is_some_and(|route| {
            route.project == Some(self.project.id) && route.viewport == ctx.viewport_id()
        }) {
            finder.current_available = selection.is_some();
            finder.copy_markdown_available = copy_available;
            let focused_widget = ctx.memory(|memory| memory.focused());
            let opening_menu = focused_widget.is_none()
                && (egui::Popup::is_any_open(ctx) || ctx.input(|input| input.pointer.any_down()));
            finder.copy_target = copy_editor.and_then(|editor| {
                (focused_widget == Some(editor.widget)
                    || (opening_menu && finder.copy_target == Some(editor.widget)))
                .then_some(editor.widget)
            });
            finder.delete_target = crate::style_selection::delete_target(ctx).filter(|&widget| {
                focused_widget == Some(widget)
                    || (opening_menu && finder.delete_target == Some(widget))
            });
            finder.all_style_available = all_style_origin.is_some();
            if !reference {
                finder.same_style_available = same_style_origin.is_some();
            }
            finder.update_available = editor.is_some_and(|editor| editor.editable)
                && item.zip(selection.as_ref()).is_some_and(|(item, range)| {
                    search::document_link(item, range)
                        .and_then(|target| self.project.get(target))
                        .is_some()
                });
            finder.styles.clone_from(&self.project.formatting.styles);
        }
        if let Some((document, widget, style)) = explicit {
            let editor = editor.and_then(|editor| {
                if editor.continuous {
                    let pane = usize::from(editor.secondary);
                    if !self.formatting_editors.continuous[pane].contains(&document)
                        || scrivenings::body_id(document, editor.secondary) != widget
                    {
                        return None;
                    }
                    Some(Editor {
                        document,
                        widget,
                        ..editor
                    })
                } else {
                    (editor.document == document && editor.widget == widget).then_some(editor)
                }
            });
            if let Some(editor) = editor {
                self.select_all_style(ctx, editor, 0, Some(style));
            } else {
                crate::beep();
            }
            return;
        }
        if finder.pending.is_none_or(|(route, _)| {
            route.project != Some(self.project.id) || route.viewport != ctx.viewport_id()
        }) {
            return;
        }
        if std::mem::take(&mut finder.show_progress) {
            ctx.request_repaint();
            ctx.request_repaint_of(ViewportId::ROOT);
            return;
        }
        let Some((_, command)) = finder.pending.take() else {
            return;
        };
        if let Command::Remove(widget, removal) = command {
            let removed = copy_editor.is_some_and(|editor| {
                let pane = usize::from(editor.secondary);
                let continuous = editor.continuous.then_some(pane);
                editor.editable
                    && ctx.memory(|memory| memory.focused().is_none_or(|id| id == widget))
                    && self.remove_style_selection(ui, widget, editor.document, continuous, removal)
            });
            if !removed {
                crate::beep();
            }
            return;
        }
        if matches!(command, Command::Copy { .. } | Command::CopyMarkdown) {
            let mut disjoint_only = false;
            let target = match command {
                Command::Copy {
                    widget,
                    disjoint_only: shortcut,
                } => {
                    disjoint_only = shortcut;
                    copy_editor.filter(|editor| {
                        editor.widget == widget
                            && ctx.memory(|memory| memory.focused().is_none_or(|id| id == widget))
                    })
                }
                _ => copy_editor,
            };
            if let Some(editor) = target
                && let Some(ranges) = self.copy_ranges(ctx, editor, disjoint_only)
            {
                match command {
                    Command::Copy { .. } => {
                        if let Some(selection) = crate::rich_clipboard::assemble_selection(
                            ranges.into_iter().map(|(item, range)| {
                                (item.text.as_str(), item.rich_text.as_ref(), range)
                            }),
                            &self.project.formatting.styles,
                        ) {
                            crate::rich_clipboard::write_selection(ctx, &selection, &self.project);
                        }
                    }
                    Command::CopyMarkdown => {
                        if let Some(text) = scribbler::compile::copy_selection_markdown(ranges) {
                            ctx.copy_text(text);
                        }
                    }
                    _ => unreachable!(),
                }
                ctx.memory_mut(|memory| memory.request_focus(editor.widget));
            }
            return;
        }
        if matches!(command, Command::AllStyle) {
            if let Some((editor, byte)) = all_style_origin {
                self.select_all_style(ctx, editor, byte, None);
            } else {
                crate::beep();
            }
            return;
        }
        if matches!(command, Command::SameStyle) {
            if let Some((editor, byte, whole_paragraphs)) = same_style_origin {
                self.select_next_same_style(ctx, editor, byte, whole_paragraphs);
            }
            return;
        }
        if matches!(command, Command::UpdateTitle) {
            if let Some((editor, selection)) =
                editor.zip(selection).filter(|(editor, _)| editor.editable)
                && self.replace_formatting_link(ui, editor, selection)
            {
                return;
            }
            crate::beep();
            return;
        }
        let Command::Navigate(direction) = command else {
            return;
        };
        let settings = finder.settings.clone().unwrap_or_default();
        let all = settings.scope == Scope::All;
        let candidates = if all {
            search::binder_text(&self.project)
        } else if let Some(editor) = editor.filter(|_| selection.is_some()) {
            if editor.continuous {
                self.formatting_editors.continuous[usize::from(editor.secondary)].clone()
            } else {
                vec![editor.document]
            }
        } else {
            Vec::new()
        };
        let style = self
            .project
            .formatting
            .styles
            .iter()
            .find(|style| Some(style.id) == finder.style);
        let query = finder.phrase.as_str();
        let palette = self.preferences.revisions;
        let selection = selection.unwrap_or(0..0);
        let previous_table = self
            .formatting_editors
            .previous_table
            .filter(|(document, widget, table, at)| {
                editor
                    .is_some_and(|editor| editor.document == *document && editor.widget == *widget)
                    && selection == (*at..*at)
                    && rich_view::has_found_table(ctx, *widget, *table)
            })
            .map(|(_, _, table, _)| table);
        let hit = navigate(
            &candidates,
            editor.map(|editor| editor.document),
            &selection,
            direction,
            previous_table,
            |id| {
                self.project.get(id).map_or_else(Vec::new, |item| {
                    search::ranges_in_project(
                        Some(&self.project),
                        item,
                        &settings,
                        query,
                        style,
                        palette,
                    )
                })
            },
        );
        finder.working = false;
        self.preferences.formatting_find = settings;
        self.persist_preferences();
        if let Some((document, hit)) = hit {
            if reference && editor.is_none_or(|editor| editor.document != document) {
                self.formatting_editors.open_in_owner = Some((document, hit));
                ctx.request_repaint_of(ctx.parent_viewport_id());
            } else {
                self.reveal_formatting_hit(ctx, editor, document, hit);
            }
        } else {
            crate::beep();
            if !candidates.is_empty() {
                self.find.formatting.message = "Not found";
            }
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn copy_editor(&self, mut editor: Editor) -> Option<Editor> {
        if editor.continuous {
            let pane = usize::from(editor.secondary);
            editor.document = self.scrivenings_sessions[pane]
                .current
                .filter(|document| self.formatting_editors.continuous[pane].contains(document))?;
            editor.widget = scrivenings::body_id(editor.document, editor.secondary);
        }
        Some(editor)
    }

    fn copy_spanning_selection(
        &self,
        ctx: &egui::Context,
        editor: Editor,
    ) -> Option<scrivenings::ConversionSelection> {
        let pane = usize::from(editor.secondary);
        if !editor.continuous {
            return None;
        }
        self.scrivenings_sessions[pane].conversion_selection(
            ctx,
            &self.formatting_editors.continuous[pane],
            editor.secondary,
        )
    }

    fn copy_ranges(
        &self,
        ctx: &egui::Context,
        editor: Editor,
        disjoint_only: bool,
    ) -> Option<Vec<(&scribbler::project::Item, std::ops::Range<usize>)>> {
        let pane = usize::from(editor.secondary);
        let documents = &self.formatting_editors.continuous[pane];
        let continuous = editor.continuous.then_some((pane, documents.as_slice()));
        if let Some(parts) =
            crate::style_selection::copy_parts(ctx, self.project.id, editor.widget, continuous)
        {
            let mut ranges = Vec::with_capacity(parts.len());
            for matching in parts.chunk_by(|left, right| left.document == right.document) {
                let item = self.project.get(matching[0].document)?;
                if crate::style_selection::text_hash(&item.text) != matching[0].text_hash {
                    return None;
                }
                ranges.extend(matching.iter().map(|part| (item, part.range.clone())));
            }
            return Some(ranges);
        }
        if disjoint_only {
            return None;
        }
        if let Some(selection) = self.copy_spanning_selection(ctx, editor) {
            let start = documents.iter().position(|&id| id == selection.start.0)?;
            let end = documents.iter().position(|&id| id == selection.end.0)?;
            let ranges = documents
                .get(start..=end)?
                .iter()
                .map(|&id| {
                    let item = self.project.get(id)?;
                    let start = if id == selection.start.0 {
                        crate::char_byte(&item.text, selection.start.1)?
                    } else {
                        0
                    };
                    let end = if id == selection.end.0 {
                        crate::char_byte(&item.text, selection.end.1)?
                    } else {
                        item.text.len()
                    };
                    Some((item, start..end))
                })
                .collect::<Option<Vec<_>>>()?;
            return Some(ranges);
        }
        let item = self.project.get(editor.document)?;
        let range = rich_view::cursor_bytes(ctx, editor.widget, &item.text)?;
        Some(vec![(item, range)])
    }

    fn same_style_origin(&self, ctx: &egui::Context) -> Option<(Editor, usize, bool)> {
        let pane = usize::from(self.active_secondary && self.focus.is_none());
        let mut editor = self.formatting_editors.panes[pane].filter(|editor| editor.editable)?;
        if editor.continuous {
            let session = &self.scrivenings_sessions[pane];
            let documents = &self.formatting_editors.continuous[pane];
            if let Some(selection) = session.conversion_selection(ctx, documents, editor.secondary)
            {
                editor.document = selection.start.0;
                editor.widget = scrivenings::body_id(editor.document, editor.secondary);
                let item = self.project.get(editor.document)?;
                let last = self.project.get(selection.end.0)?;
                let start = crate::char_byte(&item.text, selection.start.1)?;
                let end = crate::char_byte(&last.text, selection.end.1)?;
                let whole_paragraphs = search::paragraph_boundary(item, start)
                    && search::paragraph_boundary(last, end);
                return Some((editor, start, whole_paragraphs));
            }
            editor.document = session
                .current
                .filter(|document| documents.contains(document))?;
            editor.widget = scrivenings::body_id(editor.document, editor.secondary);
        }
        let item = self.project.get(editor.document)?;
        let range = rich_view::cursor_bytes(ctx, editor.widget, &item.text)?;
        let whole_paragraphs = !range.is_empty()
            && search::paragraph_boundary(item, range.start)
            && search::paragraph_boundary(item, range.end);
        (!item.text.is_empty()).then_some((editor, range.start, whole_paragraphs))
    }

    fn select_next_same_style(
        &mut self,
        ctx: &egui::Context,
        editor: Editor,
        byte: usize,
        whole_paragraphs: bool,
    ) {
        let pane = usize::from(editor.secondary);
        let documents = if editor.continuous {
            &self.formatting_editors.continuous[pane]
        } else {
            std::slice::from_ref(&editor.document)
        };
        if let Some((document, range)) = search::next_same_style(
            &self.project,
            documents,
            editor.document,
            byte,
            whole_paragraphs,
        ) {
            if editor.continuous {
                self.scrivenings_sessions[pane].clear_spanning_selection();
            }
            self.reveal_formatting_hit(ctx, Some(editor), document, Hit { range, table: None });
        }
    }

    fn select_all_style(
        &mut self,
        ctx: &egui::Context,
        editor: Editor,
        byte: usize,
        style: Option<Uuid>,
    ) {
        let pane = usize::from(editor.secondary);
        let documents = if editor.continuous {
            &self.formatting_editors.continuous[pane]
        } else {
            std::slice::from_ref(&editor.document)
        };
        let matches =
            search::all_same_style(&self.project, documents, editor.document, byte, style);
        let parts = matches
            .chunk_by(|left, right| left.0 == right.0)
            .flat_map(|matches| {
                let document = matches[0].0;
                let text_hash =
                    crate::style_selection::text_hash(&self.project.get(document).unwrap().text);
                let widget = if editor.continuous {
                    scrivenings::body_id(document, editor.secondary)
                } else {
                    editor.widget
                };
                matches
                    .iter()
                    .map(move |(_, range)| crate::style_selection::Part {
                        document,
                        widget,
                        range: range.clone(),
                        editable: editor.editable,
                        text_hash,
                    })
            })
            .collect::<Vec<_>>();
        let Some(first) = parts.first() else {
            crate::beep();
            return;
        };
        let view = if editor.continuous {
            crate::style_selection::View::Continuous {
                pane,
                scope: self.scrivenings_sessions[pane].scope(),
                documents: documents.into(),
            }
        } else {
            crate::style_selection::View::Single(editor.widget)
        };
        if editor.continuous {
            let session = &mut self.scrivenings_sessions[pane];
            session.clear_spanning_selection();
            session.current = Some(first.document);
        }
        if let Some((_, previous, _, _)) = self.formatting_editors.previous_table.take() {
            rich_view::clear_found_table(ctx, previous);
        }
        let text = &self.project.get(first.document).unwrap().text;
        crate::style_selection::install(ctx, self.project.id, view, parts, text);
        ctx.request_repaint();
    }

    fn reveal_formatting_hit(
        &mut self,
        ctx: &egui::Context,
        editor: Option<Editor>,
        document: Uuid,
        hit: Hit,
    ) {
        let mut editor = editor;
        if editor.is_some_and(|editor| {
            editor.continuous
                && self.formatting_editors.continuous[usize::from(editor.secondary)]
                    .contains(&document)
        }) {
            let secondary = editor.is_some_and(|editor| editor.secondary);
            editor = Some(Editor::new(
                document,
                scrivenings::body_id(document, secondary),
                secondary,
                true,
                true,
            ));
            self.scrivenings_sessions[usize::from(secondary)].current = Some(document);
        }
        let widget = if let Some(editor) = editor.filter(|editor| editor.document == document) {
            editor.widget
        } else {
            let secondary = editor
                .map_or(self.active_secondary && self.focus.is_none(), |editor| {
                    editor.secondary
                });
            let destination = if self.focus.is_some() {
                self.open_in_pane(Some(document), false);
                false
            } else if let Some(destination) =
                self.open_automatic_editor_item(document, secondary, None)
            {
                destination
            } else {
                crate::beep();
                return;
            };
            Id::new(("body", document, destination))
        };
        if let Some(item) = self.project.get(document) {
            if let Some((_, previous, _, _)) = self.formatting_editors.previous_table.take() {
                rich_view::clear_found_table(ctx, previous);
            }
            if let Some(table) = hit.table {
                self.formatting_editors.previous_table =
                    Some((document, widget, table, hit.range.start));
                find_view::select_editor(ctx, widget, &item.text, hit.range.clone());
                rich_view::select_found_table(ctx, widget, table, hit.range.start);
            } else {
                find_view::select_and_scroll(ctx, widget, &item.text, hit.range, true);
            }
        }
        ctx.request_repaint();
    }

    fn replace_formatting_link(
        &mut self,
        ui: &egui::Ui,
        editor: Editor,
        selection: Range<usize>,
    ) -> bool {
        let Some(title) = self
            .project
            .get(editor.document)
            .and_then(|item| search::document_link(item, &selection))
            .and_then(|target| {
                self.project
                    .get(target)
                    .map(|item| (target, item.title.clone()))
            })
        else {
            return false;
        };
        let Some(item) = self.project.get_mut(editor.document) else {
            return false;
        };
        let changed = item.text.get(selection.clone()) != Some(title.1.as_str());
        let before = rich_view::TextSnapshot::capture(ui.ctx(), editor.widget, item);
        if let Some(range) = search::update_title(item, selection, title.0, &title.1) {
            find_view::select_and_scroll(ui.ctx(), editor.widget, &item.text, range, true);
            self.shared_text_history.record_action(
                ui,
                editor.widget,
                item,
                before,
                Some("Update Document Link"),
            );
            if changed {
                item.mark_body_modified();
                self.edited();
            }
            return true;
        }
        false
    }
}

fn navigate(
    candidates: &[Uuid],
    origin: Option<Uuid>,
    selection: &Range<usize>,
    direction: FindDirection,
    previous_table: Option<Uuid>,
    ranges: impl Fn(Uuid) -> Vec<Hit>,
) -> Option<(Uuid, Hit)> {
    let count = candidates.len();
    let origin = origin.and_then(|id| candidates.iter().position(|candidate| *candidate == id));
    let backwards = direction == FindDirection::Backward;
    let start = origin.unwrap_or(if backwards {
        count.saturating_sub(1)
    } else {
        0
    });
    let first = candidates.get(start).copied()?;
    let first_hits = ranges(first);
    let edge = |hits: &[Hit]| {
        if backwards {
            hits.last().cloned()
        } else {
            hits.first().cloned()
        }
    };
    let found = if origin.is_some() {
        search::nearest(&first_hits, selection, direction, previous_table)
    } else {
        edge(&first_hits)
    };
    if let Some(hit) = found {
        return Some((first, hit));
    }
    for step in 1..count {
        let index = if backwards {
            (start + count - step) % count
        } else {
            (start + step) % count
        };
        let document = candidates[index];
        if let Some(hit) = edge(&ranges(document)) {
            return Some((document, hit));
        }
    }
    edge(&first_hits).map(|hit| (first, hit))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod same_style_tests;
