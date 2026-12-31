use eframe::egui::{self, Id, PointerButton, TextEdit, text::CCursorRange};
use scribbler::project::Item;
use uuid::Uuid;

use crate::{Workspace, rich_view};

fn title_from_text(text: &str) -> Option<String> {
    let mut words = text.split_whitespace();
    let first = words.next()?;
    let mut title = String::new();
    if text.starts_with(char::is_whitespace) {
        title.push(' ');
    }
    title.push_str(first);
    for word in words {
        title.push(' ');
        title.push_str(word);
    }
    if text.ends_with(char::is_whitespace) {
        title.push(' ');
    }
    Some(title)
}

pub(super) fn selected_title(ui: &egui::Ui, body: Id, text: &str) -> Option<String> {
    if !ui.is_enabled() {
        return None;
    }
    let selected = text.get(rich_view::selected_bytes(ui.ctx(), body, text)?)?;
    title_from_text(selected)
}

type TitleSelection = (Uuid, String);

fn context_key(ctx: &egui::Context, body: Id) -> Id {
    Id::new((ctx.viewport_id(), body, "spanning title selection"))
}

pub(super) fn manuscript_title(ui: &egui::Ui, body: Id, item: &Item) -> Option<TitleSelection> {
    // A stored None suppresses the local title while the aggregate selection is active.
    ui.data(|data| data.get_temp::<Option<TitleSelection>>(context_key(ui.ctx(), body)))
        .unwrap_or_else(|| selected_title(ui, body, &item.text).map(|title| (item.id, title)))
}

pub(super) fn secondary_click_selection(ui: &egui::Ui, body: Id) -> Option<CCursorRange> {
    if !ui.input(|input| input.pointer.button_pressed(PointerButton::Secondary)) {
        return None;
    }
    TextEdit::load_state(ui.ctx(), body)?
        .cursor
        .char_range()
        .filter(|selection| !selection.is_empty())
}

pub(super) fn restore_secondary_click_selection(
    ctx: &egui::Context,
    body: Id,
    output: &mut egui::text_edit::TextEditOutput,
    selection: Option<CCursorRange>,
) {
    if let Some(selection) = selection
        && output.response.hovered()
        && output.state.cursor.char_range().is_some_and(|cursor| {
            cursor.is_empty()
                && selection
                    .as_sorted_char_range()
                    .contains(&cursor.primary.index)
        })
    {
        output.cursor_range = Some(selection);
        output.state.cursor.set_char_range(Some(selection));
        output.state.clone().store(ctx, body);
    }
}

fn request_key(ctx: &egui::Context, body: Id) -> Id {
    Id::new((ctx.viewport_id(), body, "set selection as title"))
}

pub(super) fn title_command(ui: &mut egui::Ui, body: Id, document: Uuid, title: &str) {
    if ui.button("Set Selected Text as Title").clicked() {
        let key = request_key(ui.ctx(), body);
        ui.data_mut(|data| data.insert_temp(key, (document, title.to_owned())));
        ui.close();
    }
}

impl Workspace {
    pub(super) fn prepare_title_selection(
        &self,
        ui: &egui::Ui,
        body: Id,
        continuous: Option<bool>,
    ) {
        let previous = ui.ctx().read_response(body);
        let secondary_pressed =
            ui.input(|input| input.pointer.button_pressed(PointerButton::Secondary));
        let finishing_secondary_click = !secondary_pressed
            && ui.input(|input| {
                input.pointer.button_down(PointerButton::Secondary)
                    || input.pointer.secondary_clicked()
            });
        if finishing_secondary_click
            || previous
                .as_ref()
                .is_some_and(egui::Response::context_menu_opened)
        {
            // Keep the selection from before the right mouse press moved the caret.
            return;
        }

        let key = context_key(ui.ctx(), body);
        let Some(secondary) = continuous.filter(|secondary| {
            self.scrivenings_sessions[usize::from(*secondary)].has_spanning_selection()
        }) else {
            ui.data_mut(|data| data.remove::<Option<TitleSelection>>(key));
            return;
        };

        let opening_menu = secondary_pressed
            && ui.input(|input| {
                input.pointer.interact_pos().is_some_and(|pos| {
                    previous
                        .as_ref()
                        .is_some_and(|response| response.interact_rect.contains(pos))
                })
            });
        let selection = if opening_menu {
            self.spanning_title(ui, body, secondary)
        } else {
            None
        };
        ui.data_mut(|data| data.insert_temp(key, selection));
    }

    fn spanning_title(&self, ui: &egui::Ui, body: Id, secondary: bool) -> Option<TitleSelection> {
        let members = &self.formatting_editors.continuous[usize::from(secondary)];
        let scopes = self.spanning_text_scopes(ui, members, secondary, true);
        if !scopes.iter().any(|scope| scope.body == body) {
            return None;
        }
        let owner = scopes.first()?.document;
        let mut text = String::new();
        for scope in scopes {
            if scope.document != owner {
                text.push(' ');
            }
            let item = self.project.get(scope.document)?;
            text.push_str(item.text.get(scope.range)?);
        }
        Some((owner, title_from_text(&text)?))
    }

    pub(super) fn apply_title_selection(&mut self, ctx: &egui::Context, body: Id) {
        let key = request_key(ctx, body);
        let Some((owner, title)) = ctx.data_mut(|data| data.remove_temp::<TitleSelection>(key))
        else {
            return;
        };
        let Some(item) = self
            .project
            .get_mut(owner)
            .filter(|item| !item.kind.is_root() && item.title != title)
        else {
            return;
        };
        ctx.memory_mut(|memory| memory.request_focus(body));
        item.title = title;
        item.mark_modified();
        self.edited();
        ctx.request_repaint();
        ctx.request_repaint_of(ctx.parent_viewport_id());
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use egui::{Event, Modifiers, Pos2, RawInput};
    use scribbler::project::Project;

    pub(crate) fn text_position(output: &egui::FullOutput, label: &str) -> Option<Pos2> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            _ => None,
        })
    }

    pub(crate) fn click(
        position: Pos2,
        button: PointerButton,
        mut frame: impl FnMut(Vec<Event>) -> egui::FullOutput,
    ) {
        let event = |pressed| Event::PointerButton {
            pos: position,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(position), event(true)]);
        frame(vec![event(false)]);
    }

    #[test]
    fn est_01_quick_reference_selection_changes_only_the_title_and_reopens() {
        let mut workspace = Workspace::blank();
        let document = workspace.selected.unwrap();
        let item = workspace.project.get_mut(document).unwrap();
        item.text = "Alpha beta.".into();
        let unchanged = item.clone();
        let ctx = egui::Context::default();
        let body = Id::new("quick reference manuscript for title");
        let draw = |workspace: &mut Workspace, events, modifiers| {
            ctx.run_ui(
                RawInput {
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ui| {
                    workspace.draw_reference_body(
                        ui,
                        document,
                        body,
                        false,
                        true,
                        crate::ReferenceBodyView::QuickReference(Default::default(), &mut false),
                    )
                },
            )
        };
        let output = draw(&mut workspace, vec![], Modifiers::NONE);
        let leaf = text_position(&output, "Alpha beta.").expect("manuscript text");
        let selection_point = Pos2::new(leaf.x - 17.0, leaf.y);
        crate::find_view::select_editor(&ctx, body, &unchanged.text, 0..5);
        ctx.memory_mut(|memory| memory.request_focus(body));
        draw(&mut workspace, vec![], Modifiers::NONE);
        click(selection_point, PointerButton::Secondary, |events| {
            draw(&mut workspace, events, Modifiers::NONE)
        });
        let output = draw(&mut workspace, vec![], Modifiers::NONE);
        let command =
            text_position(&output, "Set Selected Text as Title").expect("title context command");
        click(command, PointerButton::Primary, |events| {
            draw(&mut workspace, events, Modifiers::NONE)
        });

        assert_eq!(workspace.project.get(document).unwrap().title, "Alpha");
        assert_eq!(
            workspace.project.get(document).unwrap().text,
            unchanged.text
        );
        assert!(workspace.binder_history_entry(false).is_none());
        assert!(!workspace.shared_text_history.contains(document));
        assert!(ctx.memory(|memory| memory.has_focus(body)));
        draw(
            &mut workspace,
            vec![Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
            Modifiers::COMMAND,
        );
        let path =
            std::env::temp_dir().join(format!("scribbler-est-{}.scbr", Uuid::new_v4()));
        workspace.project.write_new(&path).unwrap();
        let reopened = Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let saved = reopened.get(document).unwrap();
        assert_eq!(saved.title, "Alpha");
        assert_eq!(saved.text, unchanged.text);
        assert_eq!(saved.rich_text, unchanged.rich_text);
    }

    #[test]
    fn est_02_scrivenings_title_uses_first_segment_of_spanning_selection() {
        use scribbler::project::{Item, Kind};

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        workspace.project.get_mut(first).unwrap().text = "Alpha starts".into();
        let mut second = Item::new("Before", Kind::Text);
        second.text = "Beta ends".into();
        let second_id = second.id;
        let draft = workspace.project.items[0].id;
        assert!(workspace.project.insert(second, draft, None));
        workspace.open_in_pane(Some(draft), false);
        workspace.continuous[0] = true;
        let first_editor = crate::scrivenings::body_id(first, false);
        let second_editor = crate::scrivenings::body_id(second_id, false);
        let ctx = egui::Context::default();
        let draw = |workspace: &mut Workspace, events, modifiers| {
            ctx.run_ui(
                RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(1000.0, 800.0),
                    )),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ui| {
                    workspace.begin_formatting_finder(ui.ctx(), false);
                    workspace.editor_content(ui, false);
                    workspace.finish_formatting_finder(ui, false);
                },
            )
        };
        draw(&mut workspace, vec![], Modifiers::NONE);
        let shift_arrow = |workspace: &mut Workspace, key| {
            draw(
                workspace,
                vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::SHIFT,
                }],
                Modifiers::SHIFT,
            )
        };
        let invoke_title = |workspace: &mut Workspace, label: &str| {
            let output = draw(workspace, vec![], Modifiers::NONE);
            let position = text_position(&output, label).expect("document body");
            let point = Pos2::new(position.x - 13.0, position.y);
            click(point, PointerButton::Secondary, |events| {
                draw(workspace, events, Modifiers::NONE)
            });
            let output = draw(workspace, vec![], Modifiers::NONE);
            let command = text_position(&output, "Set Selected Text as Title")
                .expect("title context command");
            click(command, PointerButton::Primary, |events| {
                draw(workspace, events, Modifiers::NONE)
            });
        };

        crate::find_view::select_editor(&ctx, first_editor, "Alpha starts", 11..12);
        ctx.memory_mut(|memory| memory.request_focus(first_editor));
        for _ in 0..3 {
            shift_arrow(&mut workspace, egui::Key::ArrowRight);
        }
        assert!(workspace.scrivenings_sessions[0].has_spanning_selection());
        invoke_title(&mut workspace, "Beta ends");
        assert_eq!(workspace.project.get(first).unwrap().title, "s Be");
        assert_eq!(workspace.project.get(second_id).unwrap().title, "Before");

        crate::find_view::select_editor(&ctx, second_editor, "Beta ends", 2..2);
        ctx.memory_mut(|memory| memory.request_focus(second_editor));
        for _ in 0..5 {
            shift_arrow(&mut workspace, egui::Key::ArrowLeft);
        }
        assert!(workspace.scrivenings_sessions[0].has_spanning_selection());
        invoke_title(&mut workspace, "Beta ends");
        assert_eq!(workspace.project.get(first).unwrap().title, "ts Be");
        assert_eq!(workspace.project.get(second_id).unwrap().title, "Before");
        assert_eq!(workspace.project.get(first).unwrap().text, "Alpha starts");
        assert_eq!(workspace.project.get(second_id).unwrap().text, "Beta ends");
        assert!(workspace.binder_history_entry(false).is_none());

        workspace.scrivenings_sessions[0].clear_spanning_selection();
        crate::find_view::select_editor(&ctx, second_editor, "Beta ends", 0..4);
        ctx.memory_mut(|memory| memory.request_focus(second_editor));
        invoke_title(&mut workspace, "Beta ends");
        assert_eq!(workspace.project.get(first).unwrap().title, "ts Be");
        assert_eq!(workspace.project.get(second_id).unwrap().title, "Beta");
    }

    #[test]
    fn est_02_normalization_preserves_punctuation_and_requires_non_whitespace() {
        assert_eq!(
            title_from_text("  \t«Alpha!»\r\n\n final  words "),
            Some(" «Alpha!» final words ".into())
        );
        assert_eq!(title_from_text("\r\n\t　 "), None);
    }
}
