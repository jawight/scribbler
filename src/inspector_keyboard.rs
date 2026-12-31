use eframe::egui::{self, Id, Key, Modifiers, Response};
use scribbler::preferences::InspectorTab;
use uuid::Uuid;

use crate::{Workspace, enclosing_group::focused_widget_in};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Section {
    Notes,
    Bookmarks,
    Metadata,
    Snapshots,
    Comments,
    Synopsis,
    Keywords,
}

const COMMANDS: [(Section, Key, &str, &str); 7] = [
    (Section::Notes, Key::H, "Notes", "⌃⌥⌘H"),
    (Section::Bookmarks, Key::N, "Bookmarks", "⌃⌥⌘N"),
    (Section::Metadata, Key::J, "Custom Metadata", "⌃⌥⌘J"),
    (Section::Snapshots, Key::M, "Snapshots", "⌃⌥⌘M"),
    (Section::Comments, Key::K, "Comments and Footnotes", "⌃⌥⌘K"),
    (Section::Synopsis, Key::I, "Synopsis", "⌃⌥⌘I"),
    (Section::Keywords, Key::L, "Keywords", "⌃⌥⌘L"),
];

impl Section {
    fn tab(self) -> InspectorTab {
        match self {
            Self::Notes | Self::Synopsis => InspectorTab::Notes,
            Self::Bookmarks => InspectorTab::Bookmarks,
            Self::Metadata | Self::Keywords => InspectorTab::Metadata,
            Self::Snapshots => InspectorTab::Snapshots,
            Self::Comments => InspectorTab::Annotations,
        }
    }

    fn eligible(self, workspace: &mut Workspace) -> Option<Uuid> {
        let target = workspace.inspector_target()?;
        let item = workspace.project.get(target)?;
        (!matches!(self, Self::Snapshots | Self::Comments) || item.is_compile_document())
            .then_some(item.id)
    }
}

#[derive(Default)]
pub(super) struct Navigation {
    last_inspector_focus: Option<Id>,
    restore_editor: Option<Id>,
}

#[derive(Clone, Copy, Default)]
struct Focus {
    request: Option<(Section, Uuid)>,
    widget: Option<Id>,
}

fn focus_key(ctx: &egui::Context) -> Id {
    Id::new(("inspector section focus", ctx.viewport_id()))
}

fn focus(ctx: &egui::Context) -> Focus {
    let key = focus_key(ctx);
    ctx.data(|data| data.get_temp(key).unwrap_or_default())
}

pub(super) fn requested(ui: &egui::Ui, section: Section, document: Uuid) -> bool {
    let pending = focus(ui.ctx());
    pending.request == Some((section, document)) && pending.widget.is_none()
}

fn schedule(ui: &egui::Ui, id: Id) {
    let key = focus_key(ui.ctx());
    ui.data_mut(|data| {
        data.get_temp_mut_or_default::<Focus>(key).widget = Some(id);
    });
}

pub(super) fn request_widget(ui: &egui::Ui, section: Section, document: Uuid, response: &Response) {
    if response.enabled() && requested(ui, section, document) {
        response.scroll_to_me(None);
        schedule(ui, response.id);
    }
}

#[derive(Default)]
pub(super) struct Rows {
    rows: Vec<(Response, bool)>,
}

impl Rows {
    pub(super) fn push(&mut self, response: &Response, selected: bool) {
        if response.enabled() {
            self.rows.push((response.clone(), selected));
        }
    }

    pub(super) fn finish(
        mut self,
        ui: &mut egui::Ui,
        section: Section,
        document: Uuid,
        empty: &str,
    ) {
        if self.rows.is_empty() {
            let response =
                ui.add(egui::Label::new(empty).sense(egui::Sense::focusable_noninteractive()));
            if response.has_focus() {
                ui.painter().rect_stroke(
                    response.rect,
                    2.0,
                    ui.visuals().selection.stroke,
                    egui::StrokeKind::Inside,
                );
            }
            self.push(&response, false);
        }
        if requested(ui, section, document) {
            if let Some((row, _)) = self
                .rows
                .iter()
                .find(|(_, selected)| *selected)
                .or(self.rows.first())
            {
                request_widget(ui, section, document, row);
            }
        } else if let Some(index) = self.rows.iter().position(|(row, _)| row.has_focus()) {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    self.rows[index].0.id,
                    egui::EventFilter {
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
            let next = ui.input_mut(|input| {
                if !input.modifiers.is_none() {
                    return None;
                }
                if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    Some(index.saturating_sub(1))
                } else if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    Some((index + 1).min(self.rows.len() - 1))
                } else {
                    None
                }
            });
            if let Some(index) = next {
                let row = &self.rows[index].0;
                row.scroll_to_me(None);
                schedule(ui, row.id);
            }
        }
    }
}

impl Workspace {
    fn inspect_section(&mut self, ctx: &egui::Context, section: Section, from_menu: bool) {
        let Some(document) = section.eligible(self) else {
            return;
        };
        let focused = ctx.memory(|memory| memory.focused());
        let inside = self
            .inspector_navigation
            .last_inspector_focus
            .is_some_and(|id| focused == Some(id) || from_menu);
        let move_focus = self.inspector && (section.tab() == self.inspector_tab || inside);
        self.inspector_navigation.restore_editor = (from_menu && !move_focus)
            .then(|| self.navigation_focus.editor_focus_for_menu())
            .flatten();
        let request = move_focus.then_some((section, document));
        let key = focus_key(ctx);
        ctx.data_mut(|data| {
            data.insert_temp(
                key,
                Focus {
                    request,
                    widget: None,
                },
            )
        });
        self.inspector_tab = section.tab();
        self.inspector = true;
        ctx.request_repaint();
    }

    pub(super) fn inspect_navigation_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Inspect", |ui| {
            for (section, _, label, shortcut) in COMMANDS {
                let button = egui::Button::new(label);
                let button = if cfg!(target_os = "macos") {
                    button.shortcut_text(shortcut)
                } else {
                    button
                };
                if ui
                    .add_enabled(section.eligible(self).is_some(), button)
                    .clicked()
                {
                    self.inspect_section(ui.ctx(), section, true);
                    ui.close();
                }
            }
        });
    }

    pub(super) fn inspect_navigation_shortcut(&mut self, ctx: &egui::Context) {
        if self.problem.is_some() || ctx.memory(|memory| memory.top_modal_layer().is_some()) {
            return;
        }
        let mut section = None;
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    modifiers,
                    repeat,
                    ..
                } = event
                else {
                    return true;
                };
                if *modifiers
                    != (Modifiers::CTRL | Modifiers::ALT | Modifiers::MAC_CMD | Modifiers::COMMAND)
                {
                    return true;
                }
                let command = COMMANDS.iter().find(|(_, shortcut, _, _)| {
                    key == shortcut || *physical_key == Some(*shortcut)
                });
                if let Some((found, _, _, _)) = command {
                    if !repeat {
                        section = Some(*found);
                    }
                    false
                } else {
                    true
                }
            });
        });
        if let Some(section) = section {
            self.inspect_section(ctx, section, false);
        }
    }

    pub(super) fn remember_inspector_focus(&mut self, ui: &egui::Ui) {
        if let Some(widget) = focused_widget_in(ui) {
            self.inspector_navigation.last_inspector_focus = Some(widget);
        } else if self.inspector_navigation.last_inspector_focus
            != ui.memory(|memory| memory.focused())
            && !egui::Popup::is_any_open(ui.ctx())
            && !ui.input(|input| input.pointer.any_down() || input.pointer.any_released())
        {
            self.inspector_navigation.last_inspector_focus = None;
        }
    }

    pub(super) fn finish_inspector_navigation(&mut self, ctx: &egui::Context) {
        let key = focus_key(ctx);
        let pending = ctx
            .data_mut(|data| data.remove_temp::<Focus>(key))
            .unwrap_or_default();
        let restore_editor = self.inspector_navigation.restore_editor.take();
        if let Some(widget) = pending.widget {
            ctx.memory_mut(|memory| memory.request_focus(widget));
            self.inspector_navigation.last_inspector_focus = Some(widget);
            ctx.request_repaint();
        } else if let Some(widget) = restore_editor
            && ctx.read_response(widget).is_some()
        {
            ctx.memory_mut(|memory| memory.request_focus(widget));
            ctx.request_repaint();
        }
    }

    pub(super) fn edit_document_tags(
        &mut self,
        ui: &mut egui::Ui,
        document: Uuid,
        label: &str,
    ) -> bool {
        use crate::ui_language::tr;
        use egui::containers::menu::{MenuButton, MenuConfig};

        let mut changed = false;
        let menu = MenuButton::new(label).config(
            MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
        );
        menu.ui(ui, |ui| {
            let draft_id = ui.make_persistent_id(("new tag", document));
            let mut name =
                ui.data_mut(|data| data.get_temp::<String>(draft_id).unwrap_or_default());
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut name).hint_text(tr("Tag name")));
                if ui
                    .add_enabled(!name.trim().is_empty(), egui::Button::new(tr("Add Tag")))
                    .clicked()
                {
                    let organization = self
                        .project
                        .organization_state
                        .get_or_insert_with(Default::default);
                    let id = organization.find_or_create_keyword(&name);
                    changed |= organization.assign_keyword(document, id).unwrap_or(false);
                    name.clear();
                }
            });
            ui.data_mut(|data| data.insert_temp(draft_id, name));
            if let Some(organization) = &mut self.project.organization_state {
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for keyword in organization.keywords().to_vec() {
                            ui.push_id(keyword.id, |ui| {
                                let mut assigned = organization
                                    .item_keywords(document)
                                    .any(|entry| entry.id == keyword.id);
                                if ui.checkbox(&mut assigned, &keyword.name).changed() {
                                    changed |= if assigned {
                                        organization
                                            .assign_keyword(document, keyword.id)
                                            .unwrap_or(false)
                                    } else {
                                        organization.unassign_keyword(document, keyword.id)
                                    };
                                }
                            });
                        }
                    });
            }
        });
        changed
    }

    pub(super) fn inspector_keywords(&self, ui: &mut egui::Ui, document: Uuid) {
        let mut rows = Rows::default();
        if let Some(organization) = &self.project.organization_state {
            for keyword in organization.item_keywords(document) {
                let response = ui.add(
                    egui::Label::new(&keyword.name).sense(egui::Sense::focusable_noninteractive()),
                );
                if response.has_focus() {
                    ui.painter().rect_stroke(
                        response.rect,
                        2.0,
                        ui.visuals().selection.stroke,
                        egui::StrokeKind::Inside,
                    );
                }
                rows.push(&response, false);
            }
        }
        rows.finish(ui, Section::Keywords, document, "No assigned keywords.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::{
        metadata::{FieldDefinition, FieldKind, FieldValue},
        project::{Attachment, Item, Kind},
    };

    struct Harness {
        app: Workspace,
        ctx: egui::Context,
        frame: eframe::Frame,
        document: Uuid,
    }

    impl Harness {
        fn new() -> Self {
            let mut app = Workspace::blank();
            let document = app.selected.unwrap();
            app.project.get_mut(document).unwrap().text = "Manuscript".into();
            let mut harness = Self {
                app,
                ctx: Default::default(),
                frame: eframe::Frame::_new_kittest(),
                document,
            };
            harness
                .ctx
                .global_style_mut(|style| style.animation_time = 0.0);
            harness.run(Vec::new());
            harness.focus_body();
            harness
        }

        fn run(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let raw = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 1000.0),
                )),
                ..Default::default()
            };
            self.ctx.run_ui(raw, |ui| {
                eframe::App::ui(&mut self.app, ui, &mut self.frame)
            })
        }

        fn focus_body(&mut self) {
            let id = self.body();
            self.ctx.memory_mut(|memory| memory.request_focus(id));
            self.run(Vec::new());
        }

        fn body(&self) -> Id {
            crate::scrivenings::body_id(self.document, false)
        }

        fn keyboard(&mut self, key: Key) {
            let modifiers =
                Modifiers::CTRL | Modifiers::ALT | Modifiers::MAC_CMD | Modifiers::COMMAND;
            self.run(
                [true, false]
                    .into_iter()
                    .map(|pressed| egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: false,
                        modifiers,
                    })
                    .collect(),
            );
        }

        fn click(&mut self, label: &str) {
            let output = self.run(Vec::new());
            let pos = output
                .shapes
                .iter()
                .rev()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"));
            self.run(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.run(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
        }

        fn menu(&mut self, label: &str) {
            for entry in ["Navigate", "Inspect", label] {
                self.click(entry);
            }
        }

        fn focused(&self) -> Option<Id> {
            self.ctx.memory(|memory| memory.focused())
        }

        fn inspector_widget(&self) -> Id {
            let focused = self.focused().expect("Inspector widget has focus");
            assert_eq!(
                self.app.inspector_navigation.last_inspector_focus,
                Some(focused),
                "focus in {:?}",
                self.app.inspector_tab,
            );
            assert_ne!(focused, self.body());
            focused
        }
    }

    #[test]
    fn inspector_keyboard_ikn_01_and_06_reveal_then_focus_and_change_inside_inspector() {
        let mut harness = Harness::new();
        harness.app.inspector = false;
        harness.app.inspector_tab = InspectorTab::Metadata;
        harness.keyboard(Key::H);
        assert!(harness.app.inspector);
        assert_eq!(harness.app.inspector_tab, InspectorTab::Notes);
        assert_eq!(harness.focused(), Some(harness.body()));
        harness.run(vec![egui::Event::Text("!".into())]);
        assert!(
            harness
                .app
                .project
                .get(harness.document)
                .unwrap()
                .text
                .contains('!')
        );
        harness.keyboard(Key::H);
        harness.inspector_widget();
        harness.run(vec![egui::Event::Text("A note".into())]);
        assert_eq!(
            harness
                .app
                .project
                .get(harness.document)
                .unwrap()
                .notes
                .as_deref(),
            Some("A note")
        );
        harness.keyboard(Key::N);
        assert_eq!(harness.app.inspector_tab, InspectorTab::Bookmarks);
        harness.inspector_widget();
    }

    #[test]
    fn inspector_keyboard_ikn_02_and_04_metadata_expands_and_shared_tabs_focus_distinct_controls() {
        let mut harness = Harness::new();
        let field = FieldDefinition::new("Status detail", FieldKind::Text);
        let field_id = field.id;
        harness.app.project.metadata.fields.push(field);
        harness.app.inspector = true;
        harness.app.inspector_tab = InspectorTab::Metadata;
        harness.click("Custom Metadata");
        harness.app.inspector_tab = InspectorTab::Notes;
        harness.focus_body();
        harness.keyboard(Key::J);
        assert_eq!(harness.app.inspector_tab, InspectorTab::Metadata);
        assert_eq!(harness.focused(), Some(harness.body()));
        harness.keyboard(Key::J);
        let metadata = harness.inspector_widget();
        harness.run(vec![egui::Event::Text("Expanded".into())]);
        assert_eq!(
            harness
                .app
                .project
                .get(harness.document)
                .unwrap()
                .metadata
                .custom
                .get(&field_id),
            Some(&FieldValue::Text("Expanded".into())),
        );
        harness.keyboard(Key::L);
        assert_eq!(harness.app.inspector_tab, InspectorTab::Metadata);
        assert_ne!(harness.inspector_widget(), metadata);
        harness.keyboard(Key::I);
        let synopsis = harness.inspector_widget();
        harness.run(vec![egui::Event::Text("Synopsis marker".into())]);
        assert_eq!(
            harness
                .app
                .project
                .get(harness.document)
                .unwrap()
                .synopsis
                .as_deref(),
            Some("Synopsis marker"),
        );
        harness.keyboard(Key::H);
        assert_eq!(harness.app.inspector_tab, InspectorTab::Notes);
        assert_ne!(harness.inspector_widget(), synopsis);
    }

    #[test]
    fn inspector_keyboard_ikn_03_all_menu_paths_match_shortcut_and_preserve_inspected_item() {
        let mut harness = Harness::new();
        for (section, key, label, _) in COMMANDS {
            harness.app.inspector = true;
            harness.app.inspector_tab = section.tab();
            harness.focus_body();
            harness.keyboard(key);
            let keyboard = harness.inspector_widget();

            harness.focus_body();
            harness.menu(label);
            assert_eq!(harness.app.inspector_tab, section.tab());
            assert_eq!(harness.inspector_widget(), keyboard, "menu {label}");
            assert_eq!(harness.app.inspector_target(), Some(harness.document));
        }
    }

    #[test]
    fn inspector_keyboard_ikn_05_eligibility_and_pinned_inspection() {
        let mut harness = Harness::new();
        let folder = Item::new("Folder item", Kind::Folder);
        let mut media = Item::new("Media item", Kind::Text);
        media.attachments.push(Attachment {
            name: "example.pdf".into(),
            data_base64: String::new(),
        });
        let [folder_id, media_id] = [folder.id, media.id];
        harness.app.project.items[0]
            .children
            .extend([folder, media]);
        harness.app.open_in_pane(Some(folder_id), true);
        harness.app.inspector = true;
        harness.app.inspector_pinned = Some(folder_id);
        harness.app.active_secondary = false;
        harness.app.inspector_tab = InspectorTab::Snapshots;
        harness.run(Vec::new());
        harness.keyboard(Key::M);
        harness.inspector_widget();
        assert_eq!(harness.app.inspector_target(), Some(folder_id));

        harness.app.inspector_pinned = Some(media_id);
        harness.app.inspector_tab = InspectorTab::Notes;
        assert!(Section::Notes.eligible(&mut harness.app).is_some());
        assert!(Section::Snapshots.eligible(&mut harness.app).is_none());
        assert!(Section::Comments.eligible(&mut harness.app).is_none());
        harness.keyboard(Key::M);
        assert_eq!(harness.app.inspector_tab, InspectorTab::Notes);
        assert_eq!(harness.app.inspector_target(), Some(media_id));
        harness.app.inspector_pinned = None;
        harness.app.selected = None;
        assert!(
            COMMANDS
                .iter()
                .all(|(section, _, _, _)| section.eligible(&mut harness.app).is_none())
        );
    }
}
